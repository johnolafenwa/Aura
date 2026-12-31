//! Guards a language model service: every customer has a limit on requests and one on
//! tokens, and the requests that pass wait in one line for each customer, so that no
//! customer can crowd out the others.
//!
//! A line is a ring inside the customer, both buckets are refilled in one step, and the
//! customers who wait are linked by number.
use hashbrown::HashMap;

const LONGEST_LINE: usize = 40;
const QUANTUM: i64 = 500;
const NONE: u32 = u32::MAX;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy, Default)]
struct Job {
    number: u32,
    tokens: u32,
    arrival: u32,
}

/// The part of a customer that every request touches.
struct Customer {
    /// What is left of both limits, in thousandths.
    requests: i64,
    tokens: i64,
    speed: i64,
    credit: i64,
    updated: u32,
    plan: u32,
    first: u32,
    length: u32,
    /// The customer whose turn comes next.
    after: u32,
}

#[derive(Default)]
struct Stats {
    limited: usize,
    delay: i64,
    full: usize,
    served: usize,
    tokens: i64,
    checksum: u64,
    waits: [i64; 3],
    jobs: [i64; 3],
}

struct Gate {
    customers: Vec<Customer>,
    lines: Vec<[Job; LONGEST_LINE]>,
    first: u32,
    last: u32,
    stats: Stats,
}

fn wait_for(missing: i64, rate: i64) -> i64 {
    if missing <= 0 {
        0
    } else {
        (missing + rate - 1) / rate
    }
}

impl Gate {
    fn wait_in_turn(&mut self, id: u32) {
        self.customers[id as usize].after = NONE;
        if self.last == NONE {
            self.first = id;
        } else {
            self.customers[self.last as usize].after = id;
        }
        self.last = id;
    }

    fn receive(&mut self, id: u32, job: Job) {
        let customer = &mut self.customers[id as usize];
        if customer.length as usize == LONGEST_LINE {
            self.stats.full += 1;
            return;
        }
        let speed = customer.speed;
        let passed = (job.arrival - customer.updated) as i64;
        customer.updated = job.arrival;
        customer.requests = (customer.requests + passed * (speed / 5)).min(speed * 1000);
        customer.tokens = (customer.tokens + passed * speed * 100).min(speed * 400_000);
        let cost = job.tokens as i64 * 1000;
        if customer.requests < 1000 || customer.tokens < cost {
            let requests = wait_for(1000 - customer.requests, speed / 5);
            let tokens = wait_for(cost - customer.tokens, speed * 100);
            self.stats.limited += 1;
            self.stats.delay += requests.max(tokens);
            return;
        }
        customer.requests -= 1000;
        customer.tokens -= cost;
        let place = (customer.first + customer.length) as usize % LONGEST_LINE;
        customer.length += 1;
        let alone = customer.length == 1;
        self.lines[id as usize][place] = job;
        if alone {
            self.wait_in_turn(id);
        }
    }

    fn serve(&mut self, now: u32, room: i64) -> i64 {
        let mut left = room;
        while left > 0 && self.first != NONE {
            let id = self.first;
            let customer = &mut self.customers[id as usize];
            self.first = customer.after;
            if self.first == NONE {
                self.last = NONE;
            }
            let plan = customer.plan as usize;
            let line = &self.lines[id as usize];
            customer.credit += QUANTUM * (1 + plan as i64 * 2);
            while left > 0 && customer.length > 0 {
                let job = line[customer.first as usize];
                let tokens = job.tokens as i64;
                if tokens > customer.credit {
                    break;
                }
                customer.first = (customer.first + 1) % LONGEST_LINE as u32;
                customer.length -= 1;
                customer.credit -= tokens;
                left -= tokens;
                let stats = &mut self.stats;
                stats.served += 1;
                stats.tokens += tokens;
                stats.checksum = (stats.checksum * 31 + job.number as u64) % 1000000007;
                stats.waits[plan] += (now - job.arrival) as i64;
                stats.jobs[plan] += 1;
            }
            if customer.length == 0 {
                customer.credit = 0;
            } else {
                self.wait_in_turn(id);
            }
        }
        left.min(0)
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let millis: u32 = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 7101 };
    let mut gate = Gate {
        customers: Vec::with_capacity(count),
        lines: vec![[Job::default(); LONGEST_LINE]; count],
        first: NONE,
        last: NONE,
        stats: Stats::default(),
    };
    let mut keys = Vec::with_capacity(count);
    for i in 0..count {
        keys.push(format!("sk-{:010}-{i}", rng.next()));
        let plan = (rng.next() % 6).saturating_sub(3);
        let speed = [10, 50, 300][plan as usize];
        gate.customers.push(Customer {
            requests: speed * 1000,
            tokens: speed * 400_000,
            speed,
            credit: 0,
            updated: 0,
            plan: plan as u32,
            first: 0,
            length: 0,
            after: NONE,
        });
    }
    let ids: HashMap<&str, u32> = keys.iter().map(String::as_str).zip(0..).collect();
    let mut number = 0;
    let mut room = 0;
    for now in 0..millis {
        for _ in 0..rng.next() % 9 {
            let id = rng.next() as usize;
            let id = id % (1 + rng.next() as usize % count);
            let long = rng.next().is_multiple_of(8);
            let tokens = 20 + (rng.next() % if long { 4000 } else { 600 }) as u32;
            let job = Job {
                number,
                tokens,
                arrival: now,
            };
            gate.receive(ids[keys[id].as_str()], job);
            number += 1;
        }
        room = gate.serve(now, room + 1800);
    }
    let stats = &gate.stats;
    let mean = |plan: usize| stats.waits[plan] / stats.jobs[plan].max(1);
    println!(
        "rate_limits customers={count} requests={number} limited={} delay={} full={} served={} tokens={} waits={}/{}/{} checksum={}",
        stats.limited,
        stats.delay,
        stats.full,
        stats.served,
        stats.tokens,
        mean(0),
        mean(1),
        mean(2),
        stats.checksum
    );
}
