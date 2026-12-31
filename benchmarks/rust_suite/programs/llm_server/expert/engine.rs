//! Answers many requests at once in changing batches: fair turns, pages of
//! the cache, and one run of the model for each step.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::answer_text::AnswerText;
use crate::api::{Answer, ApiError, Usage};
use crate::fault::{Fault, Result};
use crate::metrics::{Gauges, Metrics};
use crate::model::{Model, PageStore, Room, Run, PAGE};
use crate::pool::{next_hash, Pool, FIRST_HASH};
use crate::random::Random;
use crate::sampler::{Sampler, Sampling, Seen};
use crate::tokenizer::{Special, Tokenizer};

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub pages: usize,
    /// The most running requests.
    pub batch: usize,
    /// The most tokens in a step.
    pub tokens: usize,
    pub waiting: usize,
    pub user_waiting: usize,
}

impl Settings {
    fn check(&self, context: usize) -> Result<()> {
        let sizes = [
            self.pages,
            self.batch,
            self.tokens,
            self.waiting,
            self.user_waiting,
        ];
        let good = !sizes.contains(&0) && self.tokens >= self.batch && self.pages * PAGE >= context;
        if good {
            Ok(())
        } else {
            Err(Fault::Settings)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    Stop,
    Length,
}

impl Finish {
    pub fn name(self) -> &'static str {
        match self {
            Finish::Stop => "stop",
            Finish::Length => "length",
        }
    }
}

/// What goes out for a request.
#[derive(Debug)]
pub enum Output {
    /// The events of one step. The answer ends with `done`.
    Events {
        events: String,
        done: bool,
    },
    Plain(String),
}

pub struct Request {
    pub number: u64,
    pub user: String,
    pub prompt: Vec<u32>,
    pub max_tokens: usize,
    pub sampling: Sampling,
    pub seed: u64,
    pub stops: Vec<String>,
    pub stream: bool,
    pub include_usage: bool,
    pub answer: Answer,
}

struct Job {
    number: u64,
    user: String,
    /// The prompt and what was made so far.
    tokens: Vec<u32>,
    prompt: usize,
    /// The tokens whose keys and values are in the pages.
    done: usize,
    pages: Vec<usize>,
    /// The full pages that were entered, and the hash of their tokens.
    entered: usize,
    hash: u64,
    /// Prompt tokens found in the cache, once the request was in the batch.
    cached: Option<usize>,
    max_tokens: usize,
    sampling: Sampling,
    /// Only kept for requests with a penalty.
    seen: Seen,
    random: Random,
    text: AnswerText,
    stream: bool,
    include_usage: bool,
    answer: Answer,
    arrived: u64,
}

impl Job {
    fn new(request: Request, arrived: u64) -> Self {
        let mut seen = Seen::default();
        if request.sampling.penalty != 1.0 {
            request.prompt.iter().for_each(|&token| seen.add(token));
        }
        Self {
            number: request.number,
            user: request.user,
            prompt: request.prompt.len(),
            tokens: request.prompt,
            done: 0,
            pages: Vec::new(),
            entered: 0,
            hash: FIRST_HASH,
            cached: None,
            max_tokens: request.max_tokens,
            sampling: request.sampling,
            seen,
            random: Random::for_request(request.seed),
            text: AnswerText::new(request.stops),
            stream: request.stream,
            include_usage: request.include_usage,
            answer: request.answer,
            arrived,
        }
    }

    fn left(&self) -> usize {
        self.tokens.len() - self.done
    }

    fn made(&self) -> usize {
        self.tokens.len() - self.prompt
    }

    fn usage(&self) -> Usage {
        Usage {
            prompt: self.prompt,
            completion: self.made(),
            cached: self.cached.unwrap_or(0),
        }
    }

    /// Lets other requests find the pages that are full now.
    fn enter_pages(&mut self, pool: &mut Pool) {
        while self.entered < self.done / PAGE {
            let tokens = &self.tokens[self.entered * PAGE..][..PAGE];
            self.hash = next_hash(self.hash, tokens);
            pool.enter(self.pages[self.entered], self.hash, tokens);
            self.entered += 1;
        }
    }

    /// Adds a token and gives what goes out, and if the answer ended.
    fn add(&mut self, token: u32, tokenizer: &Tokenizer) -> (Option<Output>, bool) {
        self.tokens.push(token);
        let found = self.text.push(tokenizer.bytes(token));
        let finish = if found || token == tokenizer.special(Special::End) {
            Some(Finish::Stop)
        } else {
            (self.made() == self.max_tokens).then_some(Finish::Length)
        };
        if !self.stream {
            return match finish {
                Some(finish) => {
                    self.text.finish(found);
                    let body = self.answer.plain(self.text.text(), finish, &self.usage());
                    (Some(Output::Plain(body)), true)
                }
                None => (None, false),
            };
        }
        let mut events = String::new();
        if self.made() == 1 {
            self.answer.first_event(&mut events);
        }
        let text = match finish {
            Some(_) => self.text.finish(found),
            None => self.text.release(),
        };
        if !text.is_empty() {
            self.answer.text_event(&mut events, text);
        }
        if let Some(finish) = finish {
            let usage = self.include_usage.then(|| self.usage());
            self.answer.last_events(&mut events, finish, usage.as_ref());
        }
        let done = finish.is_some();
        (
            (!events.is_empty()).then_some(Output::Events { events, done }),
            done,
        )
    }
}

/// What a user got so far.
#[derive(Default)]
struct User {
    /// The count of work that decides who is next.
    work: u64,
    /// Waiting and running requests.
    active: usize,
    /// Prompt and made tokens, once a request was in the batch.
    tokens: Option<u64>,
}

pub struct Engine {
    model: Arc<Model>,
    tokenizer: Arc<Tokenizer>,
    settings: Settings,
    pool: Pool,
    store: PageStore,
    room: Room,
    sampler: Sampler,
    running: Vec<Job>,
    /// By number, so that the oldest comes first.
    waiting: BTreeMap<u64, Job>,
    users: BTreeMap<String, User>,
    pub metrics: Metrics,
}

impl Engine {
    pub fn new(model: Arc<Model>, tokenizer: Arc<Tokenizer>, settings: Settings) -> Result<Self> {
        settings.check(model.config.context)?;
        Ok(Self {
            pool: Pool::new(settings.pages),
            store: PageStore::new(&model.config, settings.pages),
            room: Room::default(),
            sampler: Sampler::default(),
            model,
            tokenizer,
            settings,
            running: Vec::new(),
            waiting: BTreeMap::new(),
            users: BTreeMap::new(),
            metrics: Metrics::new(),
        })
    }

    pub fn busy(&self) -> bool {
        !self.running.is_empty() || !self.waiting.is_empty()
    }

    /// Lets a request wait for its turn.
    pub fn submit(&mut self, request: Request, now: u64) -> std::result::Result<(), ApiError> {
        if self.waiting.len() >= self.settings.waiting {
            return Err(ApiError::new(
                429,
                "queue_full",
                "the server has too many waiting requests",
            ));
        }
        let same_user = self
            .waiting
            .values()
            .filter(|job| job.user == request.user)
            .count();
        if same_user >= self.settings.user_waiting {
            return Err(ApiError::new(
                429,
                "user_queue_full",
                "this user has too many waiting requests",
            ));
        }
        let lowest = self
            .users
            .values()
            .filter(|user| user.active > 0)
            .map(|user| user.work)
            .min();
        let user = self.users.entry(request.user.clone()).or_default();
        if user.active == 0 {
            user.work = user.work.max(lowest.unwrap_or(0));
        }
        user.active += 1;
        self.waiting.insert(request.number, Job::new(request, now));
        Ok(())
    }

    /// Ends a request that nobody waits for any more.
    pub fn cancel(&mut self, number: u64) -> Result<()> {
        let job = match self.running.iter().position(|job| job.number == number) {
            Some(place) => self.running.remove(place),
            None => self.waiting.remove(&number).ok_or(Fault::Request)?,
        };
        self.leave(&job, 499);
        Ok(())
    }

    fn leave(&mut self, job: &Job, status: u16) {
        self.pool.release(&job.pages);
        self.user(&job.user).active -= 1;
        self.metrics.answered(status);
    }

    fn user(&mut self, name: &str) -> &mut User {
        self.users
            .get_mut(name)
            .expect("a user with a request is known")
    }

    /// One step. `now` is the time in milliseconds.
    pub fn step(&mut self, now: u64) -> Vec<(u64, Output)> {
        if self.grow() {
            self.admit();
        }
        let shares = self.plan();
        self.metrics.step(shares.iter().sum());
        let batch: Vec<Run> = self
            .running
            .iter()
            .zip(&shares)
            .filter(|&(_, &share)| share > 0)
            .map(|(job, &share)| Run {
                pages: &job.pages,
                start: job.done,
                tokens: &job.tokens[job.done..job.done + share],
                scored: share == job.left(),
            })
            .collect();
        self.model.forward(&batch, &mut self.store, &mut self.room);
        self.finish(&shares, now)
    }

    /// Notes what the model worked out and chooses the new tokens.
    fn finish(&mut self, shares: &[usize], now: u64) -> Vec<(u64, Output)> {
        let mut outputs = Vec::new();
        let mut row = 0;
        for (mut job, &share) in std::mem::take(&mut self.running).into_iter().zip(shares) {
            job.done += share;
            job.enter_pages(&mut self.pool);
            let mut ended = false;
            if share > 0 && job.left() == 0 {
                let output;
                (output, ended) = self.choose(&mut job, row, now);
                row += 1;
                outputs.extend(output.map(|output| (job.number, output)));
            }
            if ended {
                self.leave(&job, 200);
            } else {
                self.running.push(job);
            }
        }
        outputs
    }

    /// Gives each running request the page for its newest token. False if a
    /// request had to make room.
    fn grow(&mut self) -> bool {
        let mut calm = true;
        let mut place = 0;
        while place < self.running.len() {
            if self.running[place].tokens.len() <= self.running[place].pages.len() * PAGE {
                place += 1;
            } else if let Some(page) = self.pool.take() {
                self.running[place].pages.push(page);
                place += 1;
            } else if let Some(mut job) = self.running.pop() {
                calm = false;
                self.pool.release(&job.pages);
                job.pages.clear();
                job.done = 0;
                self.metrics.preemptions += 1;
                self.waiting.insert(job.number, job);
            }
        }
        calm
    }

    /// Takes waiting requests into the batch, while they fit.
    fn admit(&mut self) {
        while self.running.len() < self.settings.batch {
            // The first of the lowest is the one with the lowest number.
            let next = self
                .waiting
                .values()
                .min_by_key(|job| self.users[&job.user].work);
            let Some(next) = next else { break };
            let Some(start) = self.pool.admit(&next.tokens) else {
                break;
            };
            let number = next.number;
            let mut job = self.waiting.remove(&number).expect("it waits");
            job.pages = start.pages;
            job.entered = start.found;
            job.hash = start.hash;
            job.done = start.found * PAGE;
            if job.cached.is_none() {
                job.cached = Some(job.done);
                let user = self.user(&job.user);
                user.work += job.left() as u64;
                *user.tokens.get_or_insert(0) += job.prompt as u64;
                self.metrics.prompt_tokens += job.prompt as u64;
                self.metrics.cached_tokens += job.done as u64;
            }
            self.running.push(job);
        }
    }

    /// How many tokens each running request gets.
    fn plan(&self) -> Vec<usize> {
        let mut budget = self.settings.tokens;
        let mut shares = vec![0; self.running.len()];
        for (share, job) in shares.iter_mut().zip(&self.running) {
            if job.left() == 1 {
                *share = 1;
                budget -= 1;
            }
        }
        for (share, job) in shares.iter_mut().zip(&self.running) {
            if *share == 0 {
                *share = job.left().min(budget);
                budget -= *share;
            }
        }
        shares
    }

    fn choose(&mut self, job: &mut Job, row: usize, now: u64) -> (Option<Output>, bool) {
        let scores = &self.room.scores[row * self.model.score_stride()..];
        self.sampler.round(&scores[..self.model.config.vocab]);
        let token = self
            .sampler
            .choose(&job.seen, &job.sampling, &mut job.random);
        if job.sampling.penalty != 1.0 {
            job.seen.add(token);
        }
        let result = job.add(token, &self.tokenizer);
        if job.made() == 1 {
            self.metrics.first_token(now - job.arrived);
        }
        self.metrics.generated_tokens += 1;
        let user = self.user(&job.user);
        user.work += 2;
        *user.tokens.get_or_insert(0) += 1;
        result
    }

    pub fn gauges(&self) -> Gauges<'_> {
        Gauges {
            user_tokens: self
                .users
                .iter()
                .filter_map(|(name, user)| Some((name.as_str(), user.tokens?)))
                .collect(),
            running: self.running.len(),
            waiting: self.waiting.len(),
            used: self.pool.used(),
            cached: self.pool.cached(),
            free: self.pool.free(),
        }
    }

    pub fn running(&self) -> Vec<u64> {
        self.running.iter().map(|job| job.number).collect()
    }

    pub fn waiting(&self) -> Vec<u64> {
        self.waiting.keys().copied().collect()
    }

    /// The count of work of each user.
    pub fn work(&self) -> impl Iterator<Item = (&str, u64)> {
        self.users
            .iter()
            .map(|(name, user)| (name.as_str(), user.work))
    }
}
