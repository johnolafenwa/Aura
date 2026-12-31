//! Joins training events with the feature values that were known at the time of each event.
//!
//! Taking a later value would leak the future into the training set. For every event this
//! finds the last update of the same user that is not newer, unless it is too old. Making
//! the events and updates is not timed as work.
use std::collections::HashMap;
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

/// The updates of each user, still in order of time.
fn by_user(updates: &[Update]) -> HashMap<i64, Vec<Update>> {
    let mut table: HashMap<i64, Vec<Update>> = HashMap::new();
    for update in updates {
        table.entry(update.user).or_default().push(*update);
    }
    table
}

fn latest<'a>(
    table: &'a HashMap<i64, Vec<Update>>,
    event: &Event,
    max_age: i64,
) -> Option<&'a Update> {
    let history = table.get(&event.user)?;
    let end = history.partition_point(|update| update.time <= event.time);
    let update = history[..end].last()?;
    (event.time - update.time <= max_age).then_some(update)
}

/// One training row. A missing feature is None.
struct Row {
    label: i64,
    spend: Option<i64>,
    spend_age: i64,
    score: Option<i64>,
}

fn join(events: &[Event], spends: &[Update], scores: &[Update], max_age: i64) -> Vec<Row> {
    let spend_table = by_user(spends);
    let score_table = by_user(scores);
    events
        .iter()
        .map(|event| {
            let spend = latest(&spend_table, event, max_age);
            // Scores change rarely, so they stay valid for longer.
            let score = latest(&score_table, event, max_age * 10);
            Row {
                label: event.label,
                spend: spend.map(|update| update.cents),
                spend_age: spend.map_or(0, |update| event.time - update.time),
                score: score.map(|update| update.cents),
            }
        })
        .collect()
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
    for (place, row) in rows.iter().enumerate() {
        let place = place as i64;
        let cents = row.spend.unwrap_or(0);
        if row.spend.is_some() {
            totals.spends += 1;
            totals.age += row.spend_age;
        }
        if let Some(score) = row.score {
            totals.scores += 1;
            totals.weighted += score * (place % 97);
        }
        if row.label == 1 {
            totals.positive += 1;
            totals.positive_cents += cents;
        }
        totals.weighted += cents * (place % 1000 + 1);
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
    let rows = join(&events, &spends, &scores, users * 20);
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
