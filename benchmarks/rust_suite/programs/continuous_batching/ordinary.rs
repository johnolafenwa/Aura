//! Predicts how fast a group of language model servers answers, by playing through
//! their batching schedule event by event.
//!
//! Every server runs one step at a time. A step reads part of the new prompts and
//! adds one token to every running answer. Tokens take up memory blocks, and when a
//! server runs out of them, the youngest answer gives its blocks back and starts
//! again later. New requests go to the server with the least work.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

const REPLICAS: usize = 4;
const BLOCK_TOKENS: i64 = 16;
const BLOCKS: i64 = 1200;
const MAX_RUNNING: usize = 48;
/// The most prompt tokens that one step reads.
const PROMPT_BUDGET: i64 = 512;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Default)]
struct Request {
    arrival: i64,
    prompt: i64,
    wanted: i64,
    /// Tokens written so far.
    written: i64,
    /// Tokens that the server must still read before it can write.
    unread: i64,
    blocks: i64,
    first_token: i64,
    finish: i64,
}

/// Arrivals come before the ends of steps at the same time.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Event {
    time: i64,
    replica: Option<usize>,
    request: usize,
}

struct Replica {
    waiting: VecDeque<usize>,
    running: Vec<usize>,
    free: i64,
    busy: bool,
    load: i64,
    steps: usize,
    preempted: usize,
}

impl Replica {
    fn add(&mut self, id: usize, request: &Request) {
        self.waiting.push_back(id);
        self.load += request.prompt + request.wanted;
    }

    fn has_work(&self) -> bool {
        !self.running.is_empty() || !self.waiting.is_empty()
    }

    /// Moves waiting requests into the batch while there is room.
    fn admit(&mut self, requests: &mut [Request]) {
        let mut budget = PROMPT_BUDGET;
        while let Some(&id) = self.waiting.front() {
            let request = &mut requests[id];
            let tokens = request.prompt + request.written;
            let blocks = blocks_for(tokens);
            if self.running.len() == MAX_RUNNING || budget <= 0 || blocks > self.free {
                break;
            }
            self.waiting.pop_front();
            self.free -= blocks;
            request.blocks = blocks;
            request.unread = tokens;
            self.running.push(id);
            budget -= tokens;
        }
    }

    /// Takes the youngest request out of the batch.
    fn preempt(&mut self, requests: &mut [Request]) {
        if let Some(id) = self.running.pop() {
            self.free += requests[id].blocks;
            requests[id].blocks = 0;
            self.waiting.push_front(id);
            self.preempted += 1;
        }
    }

    /// Runs one step and returns how long it takes, in microseconds.
    fn step(&mut self, requests: &mut [Request]) -> i64 {
        self.admit(requests);
        let mut budget = PROMPT_BUDGET;
        let mut read = 0;
        let mut wrote = 0;
        let mut i = 0;
        while i < self.running.len() {
            let id = self.running[i];
            let request = &mut requests[id];
            if request.unread > 0 {
                let part = request.unread.min(budget);
                request.unread -= part;
                budget -= part;
                read += part;
                if request.unread > 0 {
                    i += 1;
                    continue;
                }
            }
            if blocks_for(request.prompt + request.written + 1) > request.blocks {
                while self.free == 0 && self.running.len() > i {
                    self.preempt(requests);
                }
                if self.running.len() <= i {
                    break;
                }
                self.free -= 1;
                requests[id].blocks += 1;
            }
            requests[id].written += 1;
            wrote += 1;
            i += 1;
        }
        self.steps += 1;
        3000 + read * 25 + wrote * 60
    }

    /// Notes the tokens that the step made and lets go of finished requests.
    fn finish_step(&mut self, now: i64, requests: &mut [Request]) {
        self.running.retain(|&id| {
            let request = &mut requests[id];
            if request.written > 0 && request.first_token == 0 {
                request.first_token = now;
            }
            if request.written < request.wanted {
                return true;
            }
            request.finish = now;
            self.free += request.blocks;
            self.load -= request.prompt + request.wanted;
            false
        });
    }
}

fn blocks_for(tokens: i64) -> i64 {
    (tokens + BLOCK_TOKENS - 1) / BLOCK_TOKENS
}

/// Requests come in waves: a busy stretch, then a quiet one.
fn make_requests(count: usize) -> Vec<Request> {
    let mut rng = Rng { state: 6501 };
    let mut time = 0;
    (0..count)
        .map(|i| {
            let gap = if i / 500 % 2 == 0 { 10000 } else { 22000 };
            time += rng.next() % gap;
            let long = rng.next() % 10 == 0;
            Request {
                arrival: time,
                prompt: 20 + rng.next() % if long { 3000 } else { 400 },
                wanted: 1 + rng.next() % 300,
                ..Request::default()
            }
        })
        .collect()
}

fn least_loaded(replicas: &[Replica]) -> usize {
    (0..replicas.len())
        .min_by_key(|&i| replicas[i].load)
        .unwrap()
}

fn simulate(requests: &mut [Request]) -> Vec<Replica> {
    let mut replicas: Vec<Replica> = (0..REPLICAS)
        .map(|_| Replica {
            waiting: VecDeque::new(),
            running: Vec::new(),
            free: BLOCKS,
            busy: false,
            load: 0,
            steps: 0,
            preempted: 0,
        })
        .collect();
    let mut events = BinaryHeap::new();
    for (id, request) in requests.iter().enumerate() {
        events.push(Reverse(Event {
            time: request.arrival,
            replica: None,
            request: id,
        }));
    }
    while let Some(Reverse(event)) = events.pop() {
        let chosen = match event.replica {
            None => {
                let chosen = least_loaded(&replicas);
                replicas[chosen].add(event.request, &requests[event.request]);
                if replicas[chosen].busy {
                    continue;
                }
                chosen
            }
            Some(chosen) => {
                replicas[chosen].finish_step(event.time, requests);
                chosen
            }
        };
        let replica = &mut replicas[chosen];
        replica.busy = replica.has_work();
        if replica.busy {
            events.push(Reverse(Event {
                time: event.time + replica.step(requests),
                replica: Some(chosen),
                request: 0,
            }));
        }
    }
    replicas
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut requests = make_requests(count);
    let replicas = simulate(&mut requests);
    let steps: usize = replicas.iter().map(|replica| replica.steps).sum();
    let preempted: usize = replicas.iter().map(|replica| replica.preempted).sum();
    let mut waits: Vec<i64> = requests
        .iter()
        .map(|request| request.first_token - request.arrival)
        .collect();
    waits.sort();
    let checksum = requests
        .iter()
        .fold(0, |sum, request| (sum * 31 + request.finish) % 1000000007);
    let end = requests.iter().map(|request| request.finish).max().unwrap();
    println!(
        "continuous_batching requests={count} steps={steps} preempted={preempted} wait_p50={} wait_p99={} end={end} checksum={checksum}",
        waits[count / 2],
        waits[count * 99 / 100]
    );
}
