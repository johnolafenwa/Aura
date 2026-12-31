//! Follows a stream of events through steps that pass on one event at a time: read, parse,
//! keep some, join them into sessions, and sum up.
use std::collections::HashMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Event {
    time: i64,
    user: i64,
    kind: String,
    amount: i64,
}

#[derive(Clone, Copy)]
struct Session {
    user: i64,
    start: i64,
    end: i64,
    spent: i64,
    events: i64,
}

fn lines(count: usize) -> impl Iterator<Item = String> {
    let mut rng = Rng { state: 199 };
    let mut time = 0;
    (0..count).map(move |_| {
        time += rng.next() % 3;
        let kind = ["view", "click", "buy", "ping"][(rng.next() % 4) as usize];
        format!("{time} {} {kind} {}", rng.next() % 50, rng.next() % 500)
    })
}

fn parsed(source: impl Iterator<Item = String>) -> impl Iterator<Item = Event> {
    source.filter_map(|line| {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[..] {
            [time, user, kind, amount] => Some(Event {
                time: time.parse().unwrap(),
                user: user.parse().unwrap(),
                kind: kind.to_string(),
                amount: amount.parse().unwrap(),
            }),
            _ => None,
        }
    })
}

/// A session ends when its user has been away for more than 60 seconds. The sessions left
/// at the end come in the order in which their users first appeared.
struct Sessions<I> {
    source: I,
    open: HashMap<i64, Session>,
    users: Vec<i64>,
    left: usize,
}

fn sessions<I: Iterator<Item = Event>>(source: I) -> Sessions<I> {
    Sessions {
        source,
        open: HashMap::new(),
        users: Vec::new(),
        left: 0,
    }
}

impl<I: Iterator<Item = Event>> Iterator for Sessions<I> {
    type Item = Session;

    fn next(&mut self) -> Option<Session> {
        for event in self.source.by_ref() {
            if event.kind == "ping" {
                continue;
            }
            let spent = if event.kind == "buy" { event.amount } else { 0 };
            let (user, time) = (event.user, event.time);
            let fresh = Session {
                user,
                start: time,
                end: time,
                spent,
                events: 1,
            };
            match self.open.get_mut(&user) {
                Some(session) if time - session.end > 60 => {
                    return Some(std::mem::replace(session, fresh));
                }
                Some(session) => {
                    session.end = time;
                    session.spent += spent;
                    session.events += 1;
                }
                None => {
                    self.open.insert(user, fresh);
                    self.users.push(user);
                }
            }
        }
        let user = self.users.get(self.left)?;
        self.left += 1;
        Some(self.open[user])
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut kept = 0;
    let mut spent = 0;
    let mut longest = 0;
    let mut checksum = 0;
    let stream = sessions(parsed(lines(count)));
    let scores = stream
        .filter(|s| s.events > 1)
        .map(|s| (s.spent, s.end - s.start, s.user));
    for score in scores {
        kept += 1;
        spent += score.0;
        longest = longest.max(score.1);
        checksum = (checksum * 31 + score.0 + score.1 * 7 + score.2) % 1000000007;
    }
    let squares = lines(count)
        .take(count / 2)
        .map(|line| line.chars().count())
        .fold(0, |sum, length| sum + length * length);
    println!("event_stream count={count} sessions={kept} spent={spent} longest={longest} checksum={checksum} squares={squares}");
}
