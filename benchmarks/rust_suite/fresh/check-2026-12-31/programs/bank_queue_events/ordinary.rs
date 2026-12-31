// Simulate a day at a bank branch with an event heap. See ../../SPEC.md.
use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

const TELLERS: usize = 6;
const KINDS: [&str; 3] = ["business", "personal", "enquiry"];
const MINUTES_BETWEEN_ARRIVALS: f64 = 1.2;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    fn wait(&mut self, mean: f64) -> f64 {
        -(self.next() as f64 / 2147483647.0).ln() * mean
    }
}

#[derive(Clone)]
enum Action {
    Arrival,
    Finished { teller: usize },
    BreakStart { teller: usize },
    BreakEnd { teller: usize },
    GiveUp { customer: usize },
}

struct Event {
    time: f64,
    number: i64,
    action: Action,
}

// BinaryHeap pops the greatest, so the earliest event is the greatest.
impl Ord for Event {
    fn cmp(&self, other: &Self) -> Ordering {
        other.time.total_cmp(&self.time).then_with(|| other.number.cmp(&self.number))
    }
}

impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Event {}

#[derive(PartialEq)]
enum State {
    Waiting,
    Served,
    Left,
}

struct Customer {
    kind: usize,
    arrived: f64,
    state: State,
}

struct Teller {
    speed: f64,
    free: bool,
    break_due: bool,
    busy_minutes: f64,
}

struct KindReport {
    served: i64,
    left: i64,
    waited: f64,
    longest: f64,
}

struct Branch {
    rng: Rng,
    now: f64,
    events: BinaryHeap<Event>,
    next_event: i64,
    customers: Vec<Customer>,
    queues: Vec<VecDeque<usize>>,
    tellers: Vec<Teller>,
    reports: Vec<KindReport>,
    settled: usize,
}

impl Branch {
    fn schedule(&mut self, delay: f64, action: Action) {
        self.events.push(Event { time: self.now + delay, number: self.next_event, action });
        self.next_event += 1;
    }

    fn arrive(&mut self, expected: usize) {
        let draw = self.rng.next() % 10;
        let kind = if draw < 2 {
            0
        } else if draw >= 7 {
            2
        } else {
            1
        };
        let customer = self.customers.len();
        self.customers.push(Customer { kind, arrived: self.now, state: State::Waiting });
        self.queues[kind].push_back(customer);
        let patience = 10.0 + self.rng.wait(20.0);
        self.schedule(patience, Action::GiveUp { customer });
        if self.customers.len() < expected {
            let delay = self.rng.wait(MINUTES_BETWEEN_ARRIVALS);
            self.schedule(delay, Action::Arrival);
        }
    }

    fn first_waiting(&mut self, kind: usize) -> Option<usize> {
        // Customers who gave up are still in the queue, so skip them.
        while let Some(&customer) = self.queues[kind].front() {
            if self.customers[customer].state == State::Waiting {
                return Some(customer);
            }
            self.queues[kind].pop_front();
        }
        None
    }

    fn next_customer(&mut self) -> Option<usize> {
        if let Some(business) = self.first_waiting(0) {
            return Some(business);
        }
        match (self.first_waiting(1), self.first_waiting(2)) {
            (Some(personal), Some(enquiry)) => Some(personal.min(enquiry)),
            (personal, enquiry) => personal.or(enquiry),
        }
    }

    fn serve(&mut self) {
        for number in 0..TELLERS {
            if !self.tellers[number].free {
                continue;
            }
            let Some(customer) = self.next_customer() else {
                return;
            };
            let kind = self.customers[customer].kind;
            let waited = self.now - self.customers[customer].arrived;
            self.queues[kind].pop_front();
            self.customers[customer].state = State::Served;
            let report = &mut self.reports[kind];
            report.served += 1;
            report.waited += waited;
            report.longest = report.longest.max(waited);
            self.settled += 1;
            let minutes = (2.0 + self.rng.wait(5.0)) * self.tellers[number].speed;
            self.tellers[number].free = false;
            self.tellers[number].busy_minutes += minutes;
            self.schedule(minutes, Action::Finished { teller: number });
        }
    }

    fn start_break(&mut self, number: usize) {
        self.tellers[number].free = false;
        self.tellers[number].break_due = false;
        self.schedule(15.0, Action::BreakEnd { teller: number });
    }

    fn handle(&mut self, action: Action, expected: usize) {
        match action {
            Action::Arrival => self.arrive(expected),
            Action::Finished { teller } => {
                self.tellers[teller].free = true;
                if self.tellers[teller].break_due {
                    self.start_break(teller);
                }
            }
            Action::BreakStart { teller } => {
                if self.tellers[teller].free {
                    self.start_break(teller);
                } else {
                    self.tellers[teller].break_due = true;
                }
            }
            Action::BreakEnd { teller } => {
                self.tellers[teller].free = true;
                self.schedule(180.0, Action::BreakStart { teller });
            }
            Action::GiveUp { customer } => {
                let leaving = &mut self.customers[customer];
                if leaving.state == State::Waiting {
                    leaving.state = State::Left;
                    self.reports[leaving.kind].left += 1;
                    self.settled += 1;
                }
            }
        }
    }

    fn simulate(&mut self, expected: usize) {
        for teller in 0..TELLERS {
            self.schedule(60.0 + 20.0 * teller as f64, Action::BreakStart { teller });
        }
        self.schedule(0.0, Action::Arrival);
        while self.settled < expected {
            let event = self.events.pop().unwrap();
            self.now = event.time;
            self.handle(event.action, expected);
            self.serve();
        }
    }
}

fn main() {
    let customers: usize = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: bank_queue_events <customers>");
    let mut tellers = Vec::new();
    for number in 0..TELLERS {
        tellers.push(Teller { speed: 0.8 + 0.1 * number as f64, free: true, break_due: false, busy_minutes: 0.0 });
    }
    let mut branch = Branch {
        rng: Rng { state: 1789 },
        now: 0.0,
        events: BinaryHeap::new(),
        next_event: 0,
        customers: Vec::new(),
        queues: KINDS.iter().map(|_| VecDeque::new()).collect(),
        tellers,
        reports: KINDS.iter().map(|_| KindReport { served: 0, left: 0, waited: 0.0, longest: 0.0 }).collect(),
        settled: 0,
    };
    branch.simulate(customers);

    let mut parts = Vec::new();
    for (kind, report) in branch.reports.iter().enumerate() {
        let mean = report.waited / report.served as f64;
        parts.push(format!("{}={}/{}/{mean:.3}/{:.3}", KINDS[kind], report.served, report.left, report.longest));
    }
    for teller in &branch.tellers {
        parts.push(format!("{:.3}", teller.busy_minutes / branch.now));
    }
    println!("bank_queue_events customers={customers} events={} {}", branch.next_event, parts.join(" "));
}
