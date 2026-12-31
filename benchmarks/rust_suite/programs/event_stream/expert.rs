//! Follows a stream of events in one loop, with each line in one reused buffer and a slot
//! for every user.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

const KINDS: [&str; 4] = ["view", "click", "buy", "ping"];

#[derive(Clone, Copy, Default)]
struct Session {
    start: i64,
    end: i64,
    spent: i64,
    events: i64,
}

#[derive(Default)]
struct Totals {
    kept: i64,
    spent: i64,
    longest: i64,
    checksum: i64,
}

impl Totals {
    fn add(&mut self, user: usize, session: &Session) {
        if session.events > 1 {
            let length = session.end - session.start;
            self.kept += 1;
            self.spent += session.spent;
            self.longest = self.longest.max(length);
            self.checksum =
                (self.checksum * 31 + session.spent + length * 7 + user as i64) % 1000000007;
        }
    }
}

struct Lines {
    rng: Rng,
    time: i64,
    line: Vec<u8>,
}

impl Lines {
    fn new() -> Self {
        Self {
            rng: Rng { state: 199 },
            time: 0,
            line: Vec::with_capacity(64),
        }
    }

    fn next(&mut self) -> &[u8] {
        let mut digits = itoa::Buffer::new();
        self.time += self.rng.next() % 3;
        let kind = KINDS[(self.rng.next() % 4) as usize];
        self.line.clear();
        self.line
            .extend_from_slice(digits.format(self.time).as_bytes());
        self.line.push(b' ');
        self.line
            .extend_from_slice(digits.format(self.rng.next() % 50).as_bytes());
        self.line.push(b' ');
        self.line.extend_from_slice(kind.as_bytes());
        self.line.push(b' ');
        self.line
            .extend_from_slice(digits.format(self.rng.next() % 500).as_bytes());
        &self.line
    }
}

/// Reads a number up to a space or the end, and moves past the space.
fn number(line: &[u8], at: &mut usize) -> i64 {
    let mut value = 0;
    while *at < line.len() && line[*at] != b' ' {
        value = value * 10 + (line[*at] - b'0') as i64;
        *at += 1;
    }
    *at += 1;
    value
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut lines = Lines::new();
    let mut open = [Session::default(); 50];
    let mut users = Vec::with_capacity(50);
    let mut totals = Totals::default();
    let mut squares = 0;
    for index in 0..count {
        let line = lines.next();
        if index < count / 2 {
            squares += line.len() * line.len();
        }
        let mut at = 0;
        let time = number(line, &mut at);
        let user = number(line, &mut at) as usize;
        let kind = line[at];
        if kind == b'p' {
            continue;
        }
        let spent = if kind == b'b' {
            at += 4;
            number(line, &mut at)
        } else {
            0
        };
        let session = &mut open[user];
        if session.events > 0 && time - session.end <= 60 {
            session.end = time;
            session.spent += spent;
            session.events += 1;
            continue;
        }
        if session.events > 0 {
            totals.add(user, session);
        } else {
            users.push(user);
        }
        *session = Session {
            start: time,
            end: time,
            spent,
            events: 1,
        };
    }
    for user in users {
        totals.add(user, &open[user]);
    }
    println!(
        "event_stream count={count} sessions={} spent={} longest={} checksum={} squares={squares}",
        totals.kept, totals.spent, totals.longest, totals.checksum
    );
}
