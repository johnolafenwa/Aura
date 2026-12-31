//! Joins training events with the feature values that were known at the time of each event.
//!
//! Walks the three logs together in order of time, and keeps the last update of each user in
//! a flat table, so that no update is searched for. Making the logs is not timed as work.
use std::time::Instant;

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
    user: i64,
    time: i64,
    label: i64,
}

#[derive(Clone, Copy)]
struct Update {
    user: i64,
    time: i64,
    cents: i64,
}

/// Some users are far more active than others.
fn pick_user(users: i64, rng: &mut Rng) -> i64 {
    let user = rng.next();
    user % (1 + rng.next() % users)
}

/// Both logs are in order of time, with about `gap` seconds between lines.
fn make_events(count: usize, users: i64, gap: i64, rng: &mut Rng) -> Vec<Event> {
    let mut now = 0;
    (0..count)
        .map(|_| {
            now += rng.next() % (2 * gap + 1);
            Event {
                user: pick_user(users, rng),
                time: now,
                label: rng.next() % 2,
            }
        })
        .collect()
}

fn make_updates(count: usize, users: i64, gap: i64, rng: &mut Rng) -> Vec<Update> {
    let mut now = 0;
    (0..count)
        .map(|_| {
            now += rng.next() % (2 * gap + 1);
            Update {
                user: pick_user(users, rng),
                time: now,
                cents: rng.next() % 100000 - 20000,
            }
        })
        .collect()
}

/// The last update of each user so far. A time far in the past stands for none.
struct Latest<'a> {
    updates: std::iter::Peekable<std::slice::Iter<'a, Update>>,
    users: Vec<(i64, i64)>,
    max_age: i64,
}

impl<'a> Latest<'a> {
    fn new(updates: &'a [Update], users: usize, max_age: i64) -> Latest<'a> {
        Latest {
            updates: updates.iter().peekable(),
            users: vec![(i64::MIN / 2, 0); users],
            max_age,
        }
    }

    /// The age and value for an event, or None. Events must come in order of time.
    #[inline]
    fn at(&mut self, event: &Event) -> Option<(i64, i64)> {
        while let Some(update) = self.updates.next_if(|update| update.time <= event.time) {
            self.users[update.user as usize] = (update.time, update.cents);
        }
        let (time, cents) = self.users[event.user as usize];
        let age = event.time - time;
        (age <= self.max_age).then_some((age, cents))
    }
}

/// One training row. The age is negative when the spend is missing.
struct Row {
    spend: i32,
    spend_age: i32,
    score: i32,
    has_score: bool,
    label: bool,
}

#[derive(Default)]
struct Totals {
    spends: i64,
    scores: i64,
    age: i64,
    positive: i64,
    positive_cents: i64,
    weighted: i64,
}

fn summarise(rows: &[Row]) -> Totals {
    let mut totals = Totals::default();
    let (mut weight, mut score_weight) = (1, 0);
    for row in rows {
        let cents = row.spend as i64;
        totals.spends += (row.spend_age >= 0) as i64;
        totals.age += row.spend_age.max(0) as i64;
        totals.scores += row.has_score as i64;
        totals.positive += row.label as i64;
        totals.positive_cents += if row.label { cents } else { 0 };
        totals.weighted += cents * weight + row.score as i64 * score_weight;
        weight = if weight == 1000 { 1 } else { weight + 1 };
        score_weight = if score_weight == 96 {
            0
        } else {
            score_weight + 1
        };
    }
    totals
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let users: i64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 312 };
    let events = make_events(count, users, 10, &mut rng);
    let spends = make_updates(count * 2, users, 5, &mut rng);
    let scores = make_updates(count / 5, users, 50, &mut rng);
    let started = Instant::now();
    let mut spends = Latest::new(&spends, users as usize, users * 20);
    let mut scores = Latest::new(&scores, users as usize, users * 200);
    let rows: Vec<Row> = events
        .iter()
        .map(|event| {
            let (spend_age, spend) = spends.at(event).unwrap_or((-1, 0));
            let score = scores.at(event);
            Row {
                spend: spend as i32,
                spend_age: spend_age as i32,
                score: score.map_or(0, |(_, cents)| cents as i32),
                has_score: score.is_some(),
                label: event.label == 1,
            }
        })
        .collect();
    let totals = summarise(&rows);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "feature_join events={} spends={} scores={} mean_age={} positive_mean={:.4} weighted={}",
        rows.len(),
        totals.spends,
        totals.scores,
        totals.age / totals.spends,
        totals.positive_cents as f64 / (100 * totals.positive) as f64,
        totals.weighted
    );
}
