//! Positions: all that is needed to go on with a rank, and their JSON form.

use std::sync::Arc;

use crate::fault::{fault, Result};
use crate::json::{object, Object, Value};
use crate::mixer::Mixer;
use crate::settings::Config;
use crate::source::first_generator;

const MOST_DIGITS: usize = 12;
const MOST_STATE: i64 = 2_147_483_646;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SampleId {
    pub shard: u32,
    pub sample: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Bad {
    pub shard: usize,
    pub fault: String,
}

#[derive(Clone)]
pub struct SourceState {
    pub bad: Vec<Bad>,
    pub buffer: Vec<SampleId>,
    pub ended: bool,
    pub epoch: i64,
    pub generator: u64,
    pub given: i64,
    pub long: i64,
    pub opened: i64,
    pub sample: i64,
    pub samples: i64,
    pub shards: i64,
    pub short: i64,
    pub tokens: i64,
}

#[derive(Clone)]
pub struct PieceState {
    pub dataset: usize,
    pub id: SampleId,
    pub start: usize,
    pub length: usize,
}

pub type RowState = Vec<PieceState>;

pub struct LaneState {
    pub credits: Vec<i64>,
    pub done: Vec<RowState>,
    pub open: Vec<RowState>,
    pub finished: bool,
    pub mixer: u64,
    pub padding: i64,
    pub rows: i64,
    pub truncated: i64,
    pub sources: Vec<SourceState>,
}

#[derive(Clone)]
pub struct Position {
    pub batch: u64,
    pub turn: usize,
    pub lanes: Vec<Arc<LaneState>>,
}

impl LaneState {
    fn new(config: &Config, lane: usize) -> LaneState {
        let sources = (0..config.manifests.len()).map(|dataset| SourceState {
            bad: Vec::new(),
            buffer: Vec::new(),
            ended: false,
            epoch: 0,
            generator: first_generator(config, dataset, 0, lane),
            given: 0,
            long: 0,
            opened: 0,
            sample: -1,
            samples: 0,
            shards: 0,
            short: 0,
            tokens: 0,
        });
        LaneState {
            credits: vec![0; config.manifests.len()],
            done: Vec::new(),
            open: Vec::new(),
            finished: false,
            mixer: Mixer::first_state(&config.settings, lane),
            padding: 0,
            rows: 0,
            truncated: 0,
            sources: sources.collect(),
        }
    }
}

impl Position {
    /// The start of a rank.
    pub fn start(config: &Config, rank: usize) -> Position {
        let workers = config.settings.workers;
        let lanes =
            (0..workers).map(|worker| Arc::new(LaneState::new(config, rank * workers + worker)));
        Position {
            batch: 0,
            turn: 0,
            lanes: lanes.collect(),
        }
    }

    pub fn to_json(&self, config: &Config, rank: usize) -> String {
        let lanes: Vec<Value> = self.lanes.iter().map(|lane| lane_value(lane)).collect();
        object([
            ("batch", self.batch.into()),
            ("fingerprint", config.fingerprint.as_str().into()),
            ("lanes", lanes.into()),
            ("rank", rank.into()),
            ("turn", self.turn.into()),
        ])
        .to_json()
    }

    /// Reads a position of a rank and checks it.
    pub fn from_value(value: &Value, config: &Config, rank: usize) -> Result<Position> {
        let form = || fault("position", "form");
        let fields = value.object().ok_or_else(form)?;
        let batch = whole(fields, "batch").ok_or_else(form)?;
        let fingerprint = fields
            .get("fingerprint")
            .and_then(Value::text)
            .ok_or_else(form)?;
        let lanes: Option<Vec<RawLane>> =
            list(fields, "lanes").and_then(|lanes| lanes.iter().map(read_lane).collect());
        let lanes = lanes.ok_or_else(form)?;
        let own_rank = whole(fields, "rank").ok_or_else(form)?;
        let turn = whole(fields, "turn").ok_or_else(form)?;
        if fingerprint != config.fingerprint {
            return Err(fault("position", "fingerprint"));
        }
        if own_rank != rank as i64 {
            return Err(fault("position", "rank"));
        }
        let workers = config.settings.workers;
        let mut good = batch >= 0 && (0..workers as i64).contains(&turn) && lanes.len() == workers;
        good = good
            && lanes
                .iter()
                .enumerate()
                .all(|(worker, lane)| lane.is_good(config, rank * workers + worker));
        if !good {
            return Err(fault("position", "state"));
        }
        let lanes = lanes.into_iter().map(|lane| Arc::new(lane.state)).collect();
        Ok(Position {
            batch: batch as u64,
            turn: turn as usize,
            lanes,
        })
    }
}

fn lane_value(lane: &LaneState) -> Value {
    let sources: Vec<Value> = lane.sources.iter().map(source_value).collect();
    let rows = |rows: &[RowState]| Value::from(rows.iter().map(row_text).collect::<Vec<_>>());
    object([
        ("credits", lane.credits.clone().into()),
        ("done", rows(&lane.done)),
        ("finished", lane.finished.into()),
        ("mixer", lane.mixer.into()),
        ("open", rows(&lane.open)),
        ("padding", lane.padding.into()),
        ("rows", lane.rows.into()),
        ("sources", sources.into()),
        ("truncated", lane.truncated.into()),
    ])
}

fn row_text(row: &RowState) -> String {
    let pieces = row.iter().map(|piece| {
        let PieceState {
            dataset,
            id,
            start,
            length,
        } = piece;
        format!("{dataset}.{}.{}.{start}.{length}", id.shard, id.sample)
    });
    pieces.collect::<Vec<_>>().join(" ")
}

fn source_value(source: &SourceState) -> Value {
    let bad: Vec<String> = source
        .bad
        .iter()
        .map(|bad| format!("{}.{}", bad.shard, bad.fault))
        .collect();
    let buffer: Vec<String> = source
        .buffer
        .iter()
        .map(|id| format!("{}.{}", id.shard, id.sample))
        .collect();
    object([
        ("bad", bad.into()),
        ("buffer", buffer.join(" ").into()),
        ("ended", source.ended.into()),
        ("epoch", source.epoch.into()),
        ("generator", source.generator.into()),
        ("given", source.given.into()),
        ("long", source.long.into()),
        ("opened", source.opened.into()),
        ("sample", source.sample.into()),
        ("samples", source.samples.into()),
        ("shards", source.shards.into()),
        ("short", source.short.into()),
        ("tokens", source.tokens.into()),
    ])
}

/// A lane of the right form, whose generator states may still be out of range.
struct RawLane {
    state: LaneState,
    generators: Vec<i64>,
}

fn whole(fields: &Object, field: &str) -> Option<i64> {
    fields.get(field)?.whole()
}

fn list<'a>(fields: &'a Object, field: &str) -> Option<&'a [Value]> {
    fields.get(field)?.list()
}

fn read_lane(value: &Value) -> Option<RawLane> {
    let fields = value.object()?;
    let rows = |field: &str| {
        list(fields, field)?
            .iter()
            .map(|row| read_row(row.text()?))
            .collect::<Option<Vec<_>>>()
    };
    let sources: Vec<SourceState> = list(fields, "sources")?
        .iter()
        .map(read_source)
        .collect::<Option<_>>()?;
    let mixer = whole(fields, "mixer")?;
    let generators = sources
        .iter()
        .map(|source| source.generator as i64)
        .chain([mixer])
        .collect();
    let state = LaneState {
        credits: list(fields, "credits")?
            .iter()
            .map(Value::whole)
            .collect::<Option<_>>()?,
        done: rows("done")?,
        open: rows("open")?,
        finished: fields.get("finished")?.flag()?,
        mixer: mixer as u64,
        padding: whole(fields, "padding")?,
        rows: whole(fields, "rows")?,
        truncated: whole(fields, "truncated")?,
        sources,
    };
    Some(RawLane { state, generators })
}

fn read_source(value: &Value) -> Option<SourceState> {
    let fields = value.object()?;
    Some(SourceState {
        bad: list(fields, "bad")?
            .iter()
            .map(|bad| read_bad(bad.text()?))
            .collect::<Option<_>>()?,
        buffer: words(fields.get("buffer")?.text()?)
            .map(|word| read_numbers::<2>(word).map(|[shard, sample]| sample_id(shard, sample)))
            .collect::<Option<_>>()?,
        ended: fields.get("ended")?.flag()?,
        epoch: whole(fields, "epoch")?,
        generator: whole(fields, "generator")? as u64,
        given: whole(fields, "given")?,
        long: whole(fields, "long")?,
        opened: whole(fields, "opened")?,
        sample: whole(fields, "sample")?,
        samples: whole(fields, "samples")?,
        shards: whole(fields, "shards")?,
        short: whole(fields, "short")?,
        tokens: whole(fields, "tokens")?,
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(' ').filter(|_| !text.is_empty())
}

fn read_number(text: &str) -> Option<usize> {
    let good =
        (1..=MOST_DIGITS).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    good.then(|| text.parse().ok())?
}

fn read_numbers<const N: usize>(text: &str) -> Option<[usize; N]> {
    let numbers = text
        .split('.')
        .map(read_number)
        .collect::<Option<Vec<_>>>()?;
    numbers.try_into().ok()
}

/// Numbers that are too large become the largest one, which no shard or sample has.
fn sample_id(shard: usize, sample: usize) -> SampleId {
    let short = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    SampleId {
        shard: short(shard),
        sample: short(sample),
    }
}

fn read_bad(text: &str) -> Option<Bad> {
    let (shard, fault) = text.split_once('.')?;
    let known = matches!(
        fault,
        "missing" | "size" | "checksum" | "format" | "truncated" | "header" | "samples"
    );
    Some(Bad {
        shard: read_number(shard).filter(|_| known)?,
        fault: fault.to_string(),
    })
}

fn read_row(text: &str) -> Option<RowState> {
    text.split(' ')
        .map(|word| {
            read_numbers::<5>(word).map(|[dataset, shard, sample, start, length]| PieceState {
                dataset,
                id: sample_id(shard, sample),
                start,
                length,
            })
        })
        .collect()
}

impl RawLane {
    fn is_good(&self, config: &Config, lane: usize) -> bool {
        let (state, settings, datasets) = (&self.state, &config.settings, config.manifests.len());
        let open_rows = if settings.fit { settings.open_rows } else { 1 };
        [state.padding, state.rows, state.truncated]
            .iter()
            .all(|&count| count >= 0)
            && self
                .generators
                .iter()
                .all(|state| (1..=MOST_STATE).contains(state))
            && state.credits.len() == datasets
            && state.sources.len() == datasets
            && state
                .sources
                .iter()
                .enumerate()
                .all(|(dataset, source)| source_is_good(source, config, dataset, lane))
            && state.open.len() <= open_rows
            && state
                .open
                .iter()
                .chain(&state.done)
                .all(|row| row_is_good(row, config))
    }
}

fn source_is_good(source: &SourceState, config: &Config, dataset: usize, lane: usize) -> bool {
    let shards = config.manifests[dataset].shards.len();
    let own = (shards - lane).div_ceil(config.settings.lanes()) as i64;
    let counts = [
        source.epoch,
        source.given,
        source.long,
        source.samples,
        source.shards,
        source.short,
        source.tokens,
    ];
    counts.iter().all(|&count| count >= 0)
        && (0..=own).contains(&source.opened)
        && source.sample >= -1
        && (source.opened > 0 || source.sample == -1)
        && source.bad.iter().all(|bad| bad.shard < shards)
        && source.buffer.iter().all(|id| (id.shard as usize) < shards)
        && source.buffer.len() <= config.settings.buffer
}

fn row_is_good(row: &RowState, config: &Config) -> bool {
    let exists = |piece: &PieceState| {
        config
            .manifests
            .get(piece.dataset)
            .is_some_and(|manifest| (piece.id.shard as usize) < manifest.shards.len())
    };
    row.iter().all(|piece| piece.length >= 1 && exists(piece))
        && row.iter().map(|piece| piece.length).sum::<usize>() <= config.settings.sequence
}
