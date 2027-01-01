//! Predicts how fast a group of language model servers answers, by playing through
//! their batching schedule event by event.
//!
//! Servers only meet when a request arrives, so there is no queue of events: before
//! each arrival, every server runs its own steps up to that time. The numbers a step
//! needs lie next to each other in the batch.
use std::collections::VecDeque;

const REPLICAS: usize = 4;
const BLOCK_TOKENS: u32 = 16;
const BLOCKS: u32 = 1200;
const MAX_RUNNING: usize = 48;
const PROMPT_BUDGET: u32 = 512;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u32 {
        self.state = self.state * 48271 % 2147483647;
        self.state as u32
    }
}

struct Request {
    arrival: u64,
    prompt: u32,
    wanted: u32,
    first_token: u64,
    finish: u64,
}

struct Waiting {
    id: u32,
    written: u32,
}

struct Running {
    id: u32,
    unread: u32,
    /// Tokens that still fit into the blocks this request holds.
    room: u32,
    left: u32,
    blocks: u32,
    started: bool,
}

struct Replica {
    waiting: VecDeque<Waiting>,
    running: Vec<Running>,
    free: u32,
    load: u32,
    /// When the current step ends.
    end: Option<u64>,
    /// Whether this step let any request write its first or last token.
    news: bool,
    steps: usize,
    preempted: usize,
}

impl Replica {
    fn admit(&mut self, requests: &[Request]) {
        let mut budget = PROMPT_BUDGET;
        while let Some(&Waiting { id, written }) = self.waiting.front() {
            let request = &requests[id as usize];
            let tokens = request.prompt + written;
            let blocks = tokens.div_ceil(BLOCK_TOKENS);
            if self.running.len() == MAX_RUNNING || budget == 0 || blocks > self.free {
                break;
            }
            self.waiting.pop_front();
            self.free -= blocks;
            self.running.push(Running {
                id,
                unread: tokens,
                room: blocks * BLOCK_TOKENS - tokens,
                left: request.wanted - written,
                blocks,
                started: request.first_token > 0,
            });
            budget = budget.saturating_sub(tokens);
        }
    }

    fn step(&mut self, now: u64, requests: &[Request]) {
        if !self.waiting.is_empty() {
            self.admit(requests);
        }
        let mut budget = PROMPT_BUDGET;
        let mut wrote = 0;
        let mut i = 0;
        while i < self.running.len() {
            let request = &mut self.running[i];
            if request.unread > 0 {
                let part = request.unread.min(budget);
                request.unread -= part;
                budget -= part;
                if request.unread > 0 {
                    i += 1;
                    continue;
                }
            }
            if request.room == 0 {
                while self.free == 0 && self.running.len() > i {
                    let last = self.running.pop().unwrap();
                    self.free += last.blocks;
                    self.waiting.push_front(Waiting {
                        id: last.id,
                        written: requests[last.id as usize].wanted - last.left,
                    });
                    self.preempted += 1;
                }
                if self.running.len() <= i {
                    break;
                }
                self.free -= 1;
                self.running[i].blocks += 1;
                self.running[i].room = BLOCK_TOKENS;
            }
            let request = &mut self.running[i];
            request.room -= 1;
            request.left -= 1;
            self.news |= request.left == 0 || !request.started;
            wrote += 1;
            i += 1;
        }
        self.steps += 1;
        self.end = Some(now + 3000 + (PROMPT_BUDGET - budget) as u64 * 25 + wrote * 60);
    }

    fn finish_step(&mut self, now: u64, requests: &mut [Request]) {
        if !self.news {
            return;
        }
        self.news = false;
        self.running.retain_mut(|running| {
            let request = &mut requests[running.id as usize];
            if !running.started && running.left < request.wanted {
                running.started = true;
                request.first_token = now;
            }
            if running.left > 0 {
                return true;
            }
            request.finish = now;
            self.free += running.blocks;
            self.load -= request.prompt + request.wanted;
            false
        });
    }

    /// Runs all steps that end before this time.
    fn advance(&mut self, until: u64, requests: &mut [Request]) {
        while let Some(end) = self.end {
            if end >= until {
                return;
            }
            self.finish_step(end, requests);
            self.end = None;
            if !self.running.is_empty() || !self.waiting.is_empty() {
                self.step(end, requests);
            }
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6501 };
    let mut time = 0;
    let mut requests: Vec<Request> = (0..count)
        .map(|i| {
            time += (rng.next() % if i / 500 % 2 == 0 { 10000 } else { 22000 }) as u64;
            let long = rng.next().is_multiple_of(10);
            Request {
                arrival: time,
                prompt: 20 + rng.next() % if long { 3000 } else { 400 },
                wanted: 1 + rng.next() % 300,
                first_token: 0,
                finish: 0,
            }
        })
        .collect();
    let mut replicas: [Replica; REPLICAS] = std::array::from_fn(|_| Replica {
        waiting: VecDeque::new(),
        running: Vec::with_capacity(MAX_RUNNING),
        free: BLOCKS,
        load: 0,
        end: None,
        news: false,
        steps: 0,
        preempted: 0,
    });
    for id in 0..count {
        let now = requests[id].arrival;
        for replica in &mut replicas {
            replica.advance(now, &mut requests);
        }
        let replica = replicas.iter_mut().min_by_key(|replica| replica.load);
        let replica = replica.unwrap();
        replica.load += requests[id].prompt + requests[id].wanted;
        replica.waiting.push_back(Waiting {
            id: id as u32,
            written: 0,
        });
        if replica.end.is_none() {
            replica.step(now, &requests);
        }
    }
    for replica in &mut replicas {
        replica.advance(u64::MAX, &mut requests);
    }
    let steps: usize = replicas.iter().map(|replica| replica.steps).sum();
    let preempted: usize = replicas.iter().map(|replica| replica.preempted).sum();
    let mut waits: Vec<u64> = requests
        .iter()
        .map(|request| request.first_token - request.arrival)
        .collect();
    let mut checksum = 0;
    let mut end = 0;
    for request in &requests {
        checksum = (checksum * 31 + request.finish) % 1000000007;
        end = end.max(request.finish);
    }
    let p99 = *waits.select_nth_unstable(count * 99 / 100).1;
    let p50 = *waits.select_nth_unstable(count / 2).1;
    println!(
        "continuous_batching requests={count} steps={steps} preempted={preempted} wait_p50={p50} wait_p99={p99} end={end} checksum={checksum}"
    );
}
