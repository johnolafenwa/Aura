//! Guards a language model service: every customer has a limit on requests and one on
//! tokens, and the requests that pass wait in one line for each customer, so that no
//! customer can crowd out the others.
//!
//! The limits are token buckets, and the lines take turns by deficit round robin,
//! where customers of a higher plan get more in each turn.
use std::collections::{HashMap, VecDeque};

const LONGEST_LINE: usize = 40;
const QUANTUM: i64 = 500;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Holds up to `burst` units and gains `rate` units a second. Levels are in
/// thousandths, so that every millisecond counts.
struct Bucket {
    rate: i64,
    burst: i64,
    level: i64,
    updated: i64,
}

impl Bucket {
    fn new(rate: i64, burst: i64) -> Bucket {
        Bucket {
            rate,
            burst,
            level: burst * 1000,
            updated: 0,
        }
    }

    fn refill(&mut self, now: i64) {
        let gained = self.level + (now - self.updated) * self.rate;
        self.level = gained.min(self.burst * 1000);
        self.updated = now;
    }

    /// How many milliseconds it takes until there is enough, or 0 if there is now.
    fn wait_for(&self, amount: i64) -> i64 {
        let missing = amount * 1000 - self.level;
        if missing <= 0 {
            0
        } else {
            (missing + self.rate - 1) / self.rate
        }
    }

    fn take(&mut self, amount: i64) {
        self.level -= amount * 1000;
    }
}

struct Job {
    number: i64,
    tokens: i64,
    arrival: i64,
}

struct Customer {
    plan: usize,
    requests: Bucket,
    tokens: Bucket,
    line: VecDeque<Job>,
    /// Tokens this customer may still use in its turn.
    credit: i64,
}

impl Customer {
    /// Lets a request into the line, or says how long to wait before the next try.
    fn admit(&mut self, job: &Job) -> i64 {
        self.requests.refill(job.arrival);
        self.tokens.refill(job.arrival);
        let wait = self
            .requests
            .wait_for(1)
            .max(self.tokens.wait_for(job.tokens));
        if wait == 0 {
            self.requests.take(1);
            self.tokens.take(job.tokens);
        }
        wait
    }
}

#[derive(Default)]
struct Stats {
    limited: usize,
    delay: i64,
    full: usize,
    served: usize,
    tokens: i64,
    checksum: i64,
    /// The total wait and the number of jobs for each plan.
    waits: [i64; 3],
    jobs: [i64; 3],
}

impl Stats {
    fn note(&mut self, job: &Job, plan: usize, now: i64) {
        self.served += 1;
        self.tokens += job.tokens;
        self.checksum = (self.checksum * 31 + job.number) % 1000000007;
        self.waits[plan] += now - job.arrival;
        self.jobs[plan] += 1;
    }
}

#[derive(Default)]
struct Gate {
    keys: HashMap<String, usize>,
    customers: Vec<Customer>,
    /// Customers with a line, in the order of their turns.
    turns: VecDeque<usize>,
    stats: Stats,
}

impl Gate {
    fn add_customer(&mut self, key: String, plan: usize) {
        let speed = [10, 50, 300][plan];
        self.keys.insert(key, self.customers.len());
        self.customers.push(Customer {
            plan,
            requests: Bucket::new(speed / 5, speed),
            tokens: Bucket::new(speed * 100, speed * 400),
            line: VecDeque::new(),
            credit: 0,
        });
    }

    fn receive(&mut self, key: &str, job: Job) {
        let id = self.keys[key];
        let customer = &mut self.customers[id];
        if customer.line.len() >= LONGEST_LINE {
            self.stats.full += 1;
            return;
        }
        let wait = customer.admit(&job);
        if wait > 0 {
            self.stats.limited += 1;
            self.stats.delay += wait;
            return;
        }
        customer.line.push_back(job);
        if customer.line.len() == 1 {
            self.turns.push_back(id);
        }
    }

    /// Serves lines in turn until the tokens of this millisecond are used up. Returns
    /// what is left over, which is below zero when the last job was too long.
    fn serve(&mut self, now: i64, room: i64) -> i64 {
        let mut left = room;
        while left > 0 {
            let Some(id) = self.turns.pop_front() else {
                break;
            };
            let customer = &mut self.customers[id];
            customer.credit += QUANTUM * (1 + customer.plan as i64 * 2);
            while left > 0 {
                let credit = customer.credit;
                let Some(job) = customer.line.pop_front_if(|job| job.tokens <= credit) else {
                    break;
                };
                customer.credit -= job.tokens;
                left -= job.tokens;
                self.stats.note(&job, customer.plan, now);
            }
            if customer.line.is_empty() {
                customer.credit = 0;
            } else {
                self.turns.push_back(id);
            }
        }
        left.min(0)
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let millis: i64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 7101 };
    let mut gate = Gate::default();
    let mut keys = Vec::new();
    for i in 0..count {
        let key = format!("sk-{:010}-{i}", rng.next());
        keys.push(key.clone());
        gate.add_customer(key, (rng.next() % 6 - 3).max(0) as usize);
    }
    let mut number = 0;
    let mut room = 0;
    for now in 0..millis {
        for _ in 0..rng.next() % 9 {
            // A few customers send most requests.
            let id = rng.next() as usize;
            let id = id % (1 + rng.next() as usize % count);
            let long = rng.next() % 8 == 0;
            let tokens = 20 + rng.next() % if long { 4000 } else { 600 };
            let job = Job {
                number,
                tokens,
                arrival: now,
            };
            gate.receive(&keys[id], job);
            number += 1;
        }
        room = gate.serve(now, room + 1800);
    }
    let stats = &gate.stats;
    let means: Vec<String> = stats
        .waits
        .iter()
        .zip(stats.jobs)
        .map(|(wait, jobs)| (wait / jobs.max(1)).to_string())
        .collect();
    println!(
        "rate_limits customers={count} requests={number} limited={} delay={} full={} served={} tokens={} waits={} checksum={}",
        stats.limited,
        stats.delay,
        stats.full,
        stats.served,
        stats.tokens,
        means.join("/"),
        stats.checksum
    );
}
