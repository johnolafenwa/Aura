//! Statistics of a rank, summed over its lanes.

use crate::json::{object, Value};
use crate::position::Position;
use crate::settings::Config;

pub fn fill(padding: u64, places: u64) -> String {
    let used = places.saturating_sub(padding);
    let share = (10000 * used + places / 2).checked_div(places).unwrap_or(0);
    format!("{}.{:04}", share / 10000, share % 10000)
}

pub fn to_json(position: &Position, config: &Config) -> String {
    let sum = |count: fn(&crate::position::LaneState) -> i64| {
        position.lanes.iter().map(|lane| count(lane)).sum::<i64>()
    };
    let (padding, rows) = (sum(|lane| lane.padding), sum(|lane| lane.rows));
    let places = rows * config.settings.sequence as i64;
    let datasets: Vec<Value> = (0..config.manifests.len())
        .map(|i| dataset(position, config, i))
        .collect();
    object([
        ("batches", position.batch.into()),
        ("datasets", datasets.into()),
        ("fill", fill(padding as u64, places as u64).into()),
        ("padding", padding.into()),
        ("rows", rows.into()),
        ("truncated", sum(|lane| lane.truncated).into()),
    ])
    .to_json()
}

fn dataset(position: &Position, config: &Config, place: usize) -> Value {
    let manifest = &config.manifests[place];
    let sources = || position.lanes.iter().map(|lane| &lane.sources[place]);
    let bad = sources().flat_map(|source| &source.bad);
    let damaged: Vec<String> = bad
        .map(|bad| format!("{} {}", manifest.shards[bad.shard].file, bad.fault))
        .collect();
    object([
        ("damaged", damaged.into()),
        (
            "epoch",
            sources()
                .map(|source| source.epoch)
                .max()
                .unwrap_or(0)
                .into(),
        ),
        (
            "long",
            sources().map(|source| source.long).sum::<i64>().into(),
        ),
        ("name", manifest.name.as_str().into()),
        (
            "samples",
            sources().map(|source| source.samples).sum::<i64>().into(),
        ),
        (
            "shards",
            sources().map(|source| source.shards).sum::<i64>().into(),
        ),
        (
            "short",
            sources().map(|source| source.short).sum::<i64>().into(),
        ),
        (
            "tokens",
            sources().map(|source| source.tokens).sum::<i64>().into(),
        ),
    ])
}
