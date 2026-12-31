//! Watches requests in a sliding window of time: the slowest one, the one in the middle,
//! and who sends too many.
use std::collections::VecDeque;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
struct Request {
    time: i64,
    user: i64,
    took: i64,
}

struct Window {
    span: i64,
    requests: VecDeque<Request>,
    /// Requests that are slower than every later one.
    slowest: VecDeque<Request>,
    total: i64,
}

impl Window {
    fn add(&mut self, request: Request) {
        while self
            .slowest
            .back()
            .is_some_and(|last| last.took <= request.took)
        {
            self.slowest.pop_back();
        }
        self.slowest.push_back(request);
        self.requests.push_back(request);
        self.total += request.took;
        self.drop_before(request.time - self.span);
    }

    fn drop_before(&mut self, time: i64) {
        while !self.requests.is_empty() && self.requests[0].time < time {
            let old = self.requests.pop_front().unwrap();
            self.total -= old.took;
        }
        while !self.slowest.is_empty() && self.slowest[0].time < time {
            self.slowest.pop_front();
        }
    }

    fn middle(&self) -> i64 {
        self.requests[self.requests.len() / 2].took
    }
}

fn allowed(recent: &mut VecDeque<i64>, time: i64) -> bool {
    while !recent.is_empty() && recent[0] < time - 1000 {
        recent.pop_front();
    }
    if recent.len() >= 5 {
        return false;
    }
    recent.push_back(time);
    true
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 179 };
    let mut window = Window {
        span: 2000,
        requests: VecDeque::new(),
        slowest: VecDeque::new(),
        total: 0,
    };
    let mut users = vec![VecDeque::new(); 100];
    let mut time = 0;
    let mut refused = 0;
    let mut slowest = 0;
    let mut averages = 0;
    let mut middles = 0;
    for _ in 0..count {
        time += rng.next() % 5;
        let user = rng.next() % 100;
        let user = user * (rng.next() % 100) / 100;
        let request = Request {
            time,
            user,
            took: rng.next() % 900,
        };
        if !allowed(&mut users[request.user as usize], time) {
            refused += 1;
            continue;
        }
        window.add(request);
        slowest += window.slowest[0].took;
        averages += window.total / window.requests.len() as i64;
        middles += window.middle();
    }
    println!("request_window count={count} refused={refused} slowest={slowest} averages={averages} middles={middles}");
}
