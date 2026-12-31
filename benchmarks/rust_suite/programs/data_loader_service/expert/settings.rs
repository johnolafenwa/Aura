//! Configurations: the settings, and the vocabulary and manifests that they name.

use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;

use crate::fault::{fault, Result};
use crate::hash::hash_hex;
use crate::json::{self, object, Object, Value};
use crate::manifest::{is_path, Manifest};
use crate::samples::{Damage, Shard};
use crate::shelf::Shelf;
use crate::vocabulary::Vocabulary;

const FIELDS: [&str; 15] = [
    "seed",
    "vocab",
    "datasets",
    "mixing",
    "shuffle_shards",
    "buffer",
    "packing",
    "open_rows",
    "sequence",
    "batch",
    "partial",
    "ranks",
    "workers",
    "prefetch",
    "damaged",
];
const DATASET_FIELDS: [&str; 5] = ["manifest", "weight", "epochs", "min_tokens", "max_tokens"];
const MOST_PLACES: i64 = 4_194_304;

pub struct DatasetSettings {
    pub manifest: String,
    pub weight: i64,
    pub epochs: i64,
    pub min_tokens: usize,
    pub max_tokens: usize,
}

pub struct Settings {
    pub seed: u64,
    pub vocab: String,
    pub datasets: Vec<DatasetSettings>,
    pub random_mixing: bool,
    pub shuffle_shards: bool,
    pub buffer: usize,
    pub fit: bool,
    pub open_rows: usize,
    pub sequence: usize,
    pub batch: usize,
    pub partial: bool,
    pub ranks: usize,
    pub workers: usize,
    pub prefetch: usize,
    pub skip_damaged: bool,
}

/// Settings with everything they need, ready to serve.
pub struct Config {
    pub settings: Settings,
    pub vocabulary: Vocabulary,
    pub manifests: Vec<Manifest>,
    pub fingerprint: String,
    shelf: Shelf,
}

impl Settings {
    pub fn lanes(&self) -> usize {
        self.ranks * self.workers
    }

    fn from_fields(fields: &Object) -> std::result::Result<Settings, String> {
        check_known(fields, &FIELDS)?;
        let reader = Reader { fields };
        let seed = reader.whole("seed", None, 1..=2_147_483_646)? as u64;
        let vocab = reader.path("vocab")?;
        let list = fields
            .get("datasets")
            .and_then(Value::list)
            .filter(|list| (1..=16).contains(&list.len()));
        let mut datasets = Vec::new();
        for (i, item) in list.ok_or("datasets")?.iter().enumerate() {
            let dataset = item.object().ok_or_else(|| format!("datasets[{i}]"))?;
            datasets.push(
                DatasetSettings::from_fields(dataset)
                    .map_err(|field| format!("datasets[{i}].{field}"))?,
            );
        }
        let random_mixing = reader.choice("mixing", ["random", "even"])?;
        let shuffle_shards = reader.flag("shuffle_shards")?;
        let buffer = reader.whole("buffer", Some(256), 1..=65536)? as usize;
        let fit = !reader.choice("packing", ["split", "fit"])?;
        let open_rows = reader.whole("open_rows", Some(1), 1..=64)? as usize;
        let sequence = reader.whole("sequence", None, 2..=32768)?;
        let batch = reader.whole("batch", None, 1..=4096.min(MOST_PLACES / sequence))? as usize;
        Ok(Settings {
            seed,
            vocab,
            datasets,
            random_mixing,
            shuffle_shards,
            buffer,
            fit,
            open_rows,
            sequence: sequence as usize,
            batch,
            partial: reader.flag("partial")?,
            ranks: reader.whole("ranks", Some(1), 1..=64)? as usize,
            workers: reader.whole("workers", Some(1), 1..=16)? as usize,
            prefetch: reader.whole("prefetch", Some(4), 1..=1024)? as usize,
            skip_damaged: !reader.choice("damaged", ["fail", "skip"])?,
        })
    }

    /// All settings that change what is served.
    fn to_json(&self) -> String {
        let choice =
            |first: bool, names: [&'static str; 2]| Value::from(names[usize::from(!first)]);
        let datasets: Vec<Value> = self
            .datasets
            .iter()
            .map(DatasetSettings::to_value)
            .collect();
        object([
            ("batch", self.batch.into()),
            ("buffer", self.buffer.into()),
            ("damaged", choice(!self.skip_damaged, ["fail", "skip"])),
            ("datasets", datasets.into()),
            ("mixing", choice(self.random_mixing, ["random", "even"])),
            ("open_rows", self.open_rows.into()),
            ("packing", choice(!self.fit, ["split", "fit"])),
            ("partial", self.partial.into()),
            ("ranks", self.ranks.into()),
            ("seed", self.seed.into()),
            ("sequence", self.sequence.into()),
            ("shuffle_shards", self.shuffle_shards.into()),
            ("vocab", self.vocab.as_str().into()),
            ("workers", self.workers.into()),
        ])
        .to_json()
    }
}

impl DatasetSettings {
    fn from_fields(fields: &Object) -> std::result::Result<DatasetSettings, String> {
        check_known(fields, &DATASET_FIELDS)?;
        let reader = Reader { fields };
        Ok(DatasetSettings {
            manifest: reader.path("manifest")?,
            weight: reader.whole("weight", Some(1), 1..=1_000_000)?,
            epochs: reader.whole("epochs", Some(0), 0..=1_000_000)?,
            min_tokens: reader.whole("min_tokens", Some(1), 1..=1_000_000)? as usize,
            max_tokens: reader.whole("max_tokens", Some(0), 0..=1_000_000)? as usize,
        })
    }

    fn to_value(&self) -> Value {
        object([
            ("epochs", self.epochs.into()),
            ("manifest", self.manifest.as_str().into()),
            ("max_tokens", self.max_tokens.into()),
            ("min_tokens", self.min_tokens.into()),
            ("weight", self.weight.into()),
        ])
    }
}

fn check_known(fields: &Object, known: &[&str]) -> std::result::Result<(), String> {
    match fields.keys().find(|field| !known.contains(&field.as_str())) {
        Some(field) => Err(field.clone()),
        None => Ok(()),
    }
}

/// Reads fields one after the other. The fault of a wrong one is its name.
struct Reader<'a> {
    fields: &'a Object,
}

impl Reader<'_> {
    fn whole(
        &self,
        field: &str,
        default: Option<i64>,
        range: RangeInclusive<i64>,
    ) -> std::result::Result<i64, String> {
        match self.fields.get(field) {
            None => default,
            Some(value) => value.whole().filter(|number| range.contains(number)),
        }
        .ok_or_else(|| field.to_string())
    }

    fn path(&self, field: &str) -> std::result::Result<String, String> {
        let name = self
            .fields
            .get(field)
            .and_then(Value::text)
            .filter(|name| is_path(name));
        name.map(str::to_string).ok_or_else(|| field.to_string())
    }

    fn flag(&self, field: &str) -> std::result::Result<bool, String> {
        self.fields
            .get(field)
            .map_or(Some(true), Value::flag)
            .ok_or_else(|| field.to_string())
    }

    /// Whether the field has the first of two names, which is its default.
    fn choice(&self, field: &str, names: [&str; 2]) -> std::result::Result<bool, String> {
        match self.fields.get(field) {
            None => Ok(true),
            Some(value) => match value.text() {
                Some(name) if name == names[0] => Ok(true),
                Some(name) if name == names[1] => Ok(false),
                _ => Err(field.to_string()),
            },
        }
    }
}

impl Config {
    pub fn load(dir: &Path, file: &str) -> Result<Config> {
        let data = std::fs::read(dir.join(file)).map_err(|_| fault("io", file))?;
        let fields = json::parse_object(&data).ok_or_else(|| fault("json", file))?;
        let settings = Settings::from_fields(&fields).map_err(|place| fault("config", place))?;
        let vocabulary = Vocabulary::load(dir, &settings.vocab)?;
        let mut manifests: Vec<Manifest> = Vec::new();
        for (i, dataset) in settings.datasets.iter().enumerate() {
            let manifest = Manifest::load(dir, &dataset.manifest)?;
            if manifests.iter().any(|other| other.name == manifest.name) {
                return Err(fault("config", format!("datasets[{i}].name")));
            }
            if manifest.shards.len() < settings.lanes() {
                return Err(fault("config", format!("datasets[{i}].shards")));
            }
            manifests.push(manifest);
        }
        let mut lines = settings.to_json() + "\n" + &vocabulary.hash + "\n";
        for manifest in &manifests {
            lines += &manifest.hash;
            lines += "\n";
        }
        let shelf = Shelf::new(&manifests);
        Ok(Config {
            settings,
            vocabulary,
            manifests,
            fingerprint: hash_hex(lines.as_bytes()),
            shelf,
        })
    }

    /// Reads a shard and checks it. `file` is room for its bytes.
    pub fn open(
        &self,
        dataset: usize,
        shard: usize,
        file: &mut Vec<u8>,
    ) -> std::result::Result<Arc<Shard>, Damage> {
        self.shelf
            .open(&self.manifests, &self.vocabulary, dataset, shard, file)
    }
}
