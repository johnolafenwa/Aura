//! The configuration of a run: a small part of TOML, a table of keys, and a canonical text.

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Bool(bool),
    Text(String),
    Integer(i64),
    Float(f64),
    List(Vec<String>),
}

/// A value and its canonical text.
type Written = (Value, String);

type Section = (String, Vec<(String, Written)>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Gelu,
    Relu,
    Silu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Constant,
    Linear,
    Cosine,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub width: usize,
    pub heads: usize,
    pub layers: usize,
    pub context: usize,
    pub hidden: usize,
    pub activation: Activation,
    pub tied: bool,
    pub dropout: f64,
    pub scale: f64,
    pub model_seed: u64,
    pub data_path: String,
    pub batch: usize,
    pub accumulate: usize,
    pub data_seed: u64,
    pub rate: f64,
    pub beta1: f64,
    pub beta2: f64,
    pub epsilon: f64,
    pub decay: f64,
    pub clip: f64,
    pub undecayed: Vec<String>,
    pub shape: Shape,
    pub steps: usize,
    pub warmup: usize,
    pub floor: f64,
    pub evaluate_every: usize,
    pub evaluate_batches: usize,
    pub patience: usize,
    pub margin: f64,
    pub checkpoint_every: usize,
    pub keep: usize,
    pub log_every: usize,
    /// The canonical text.
    pub text: String,
}

const TABLE: [(&str, &[&str]); 7] = [
    (
        "model",
        &[
            "width",
            "heads",
            "layers",
            "context",
            "hidden",
            "activation",
            "tied",
            "dropout",
            "scale",
            "seed",
        ],
    ),
    ("data", &["path", "batch", "accumulate", "seed"]),
    (
        "optimizer",
        &[
            "rate",
            "beta1",
            "beta2",
            "epsilon",
            "decay",
            "clip",
            "undecayed",
        ],
    ),
    ("schedule", &["shape", "steps", "warmup", "floor"]),
    ("evaluation", &["every", "batches", "patience", "margin"]),
    ("checkpoints", &["every", "keep"]),
    ("log", &["every"]),
];

impl Config {
    pub fn parse(data: &[u8]) -> Result<Config> {
        let text = std::str::from_utf8(data).map_err(|_| Error::new("syntax", "line 0"))?;
        let sections = read_sections(text)?;
        for (section, keys) in &sections {
            let Some((_, known)) = TABLE.iter().find(|(name, _)| name == section) else {
                return Err(Error::new("unknown", section));
            };
            if let Some((key, _)) = keys.iter().find(|(key, _)| !known.contains(&key.as_str())) {
                return Err(Error::new("unknown", format!("{section}.{key}")));
            }
        }
        let config = Config::from_sections(&sections)?;
        if config.width % config.heads != 0 {
            return Err(Error::new("conflict", "model.heads"));
        }
        if config.warmup > config.steps {
            return Err(Error::new("conflict", "schedule.warmup"));
        }
        if config.patience > 0 && config.evaluate_every == 0 {
            return Err(Error::new("conflict", "evaluation.patience"));
        }
        Ok(config)
    }

    /// Reads the keys in the order of the table, so that the first error is the right one.
    fn from_sections(sections: &[Section]) -> Result<Config> {
        const SEED: (i64, i64) = (0, 2147483646);
        const MILLION: (i64, i64) = (0, 1_000_000);
        let mut keys = Keys {
            sections,
            text: String::new(),
        };
        keys.section("model");
        let width = keys.count("model.width", None, (1, 4096))?;
        let heads = keys.count("model.heads", None, (1, 64))?;
        let layers = keys.count("model.layers", None, (1, 64))?;
        let context = keys.count("model.context", None, (1, 4096))?;
        let hidden = keys.count("model.hidden", Some(4 * width as i64), (1, 16384))?;
        let activation = keys.choice(
            "model.activation",
            "gelu",
            &[
                ("gelu", Activation::Gelu),
                ("relu", Activation::Relu),
                ("silu", Activation::Silu),
            ],
        )?;
        let tied = keys.flag("model.tied", true)?;
        let dropout = keys.float("model.dropout", Some("0.0"), |v| (0.0..1.0).contains(&v))?;
        let scale = keys.float("model.scale", Some("0.02"), |v| v > 0.0 && v <= 1.0)?;
        let model_seed = keys.count("model.seed", Some(1), SEED)? as u64;
        keys.section("data");
        let data_path = keys.path("data.path")?;
        let batch = keys.count("data.batch", None, (1, 4096))?;
        let accumulate = keys.count("data.accumulate", Some(1), (1, 1024))?;
        let data_seed = keys.count("data.seed", Some(1), SEED)? as u64;
        keys.section("optimizer");
        let rate = keys.float("optimizer.rate", None, |v| v > 0.0 && v <= 1000.0)?;
        let beta1 = keys.float("optimizer.beta1", Some("0.9"), |v| (0.0..1.0).contains(&v))?;
        let beta2 = keys.float("optimizer.beta2", Some("0.999"), |v| {
            (0.0..1.0).contains(&v)
        })?;
        let epsilon = keys.float("optimizer.epsilon", Some("0.00000001"), |v| {
            v > 0.0 && v <= 1.0
        })?;
        let decay = keys.float("optimizer.decay", Some("0.01"), |v| {
            (0.0..=1.0).contains(&v)
        })?;
        let clip = keys.float("optimizer.clip", Some("1.0"), |v| (0.0..=1e6).contains(&v))?;
        let undecayed = keys.list("optimizer.undecayed", &["bias", "norm", "positions"])?;
        keys.section("schedule");
        let shape = keys.choice(
            "schedule.shape",
            "cosine",
            &[
                ("constant", Shape::Constant),
                ("linear", Shape::Linear),
                ("cosine", Shape::Cosine),
            ],
        )?;
        let steps = keys.count("schedule.steps", None, (1, 1_000_000))?;
        let warmup = keys.count("schedule.warmup", Some(0), MILLION)?;
        let floor = keys.float("schedule.floor", Some("0.1"), |v| (0.0..=1.0).contains(&v))?;
        keys.section("evaluation");
        let evaluate_every = keys.count("evaluation.every", Some(0), MILLION)?;
        let evaluate_batches = keys.count("evaluation.batches", Some(0), MILLION)?;
        let patience = keys.count("evaluation.patience", Some(0), MILLION)?;
        let margin = keys.float("evaluation.margin", Some("0.0"), |v| {
            (0.0..=1000.0).contains(&v)
        })?;
        keys.section("checkpoints");
        let checkpoint_every = keys.count("checkpoints.every", Some(0), MILLION)?;
        let keep = keys.count("checkpoints.keep", Some(2), (1, 1000))?;
        keys.section("log");
        let log_every = keys.count("log.every", Some(10), (1, 1_000_000))?;
        Ok(Config {
            width,
            heads,
            layers,
            context,
            hidden,
            activation,
            tied,
            dropout,
            scale,
            model_seed,
            data_path,
            batch,
            accumulate,
            data_seed,
            rate,
            beta1,
            beta2,
            epsilon,
            decay,
            clip,
            undecayed,
            shape,
            steps,
            warmup,
            floor,
            evaluate_every,
            evaluate_batches,
            patience,
            margin,
            checkpoint_every,
            keep,
            log_every,
            text: keys.text,
        })
    }

    /// The learning rate of a step, counted from 1.
    pub fn rate_at(&self, step: usize) -> f64 {
        if step <= self.warmup {
            return self.rate * step as f64 / self.warmup as f64;
        }
        let low = self.rate * self.floor;
        let t = (step - self.warmup) as f64 / (self.steps - self.warmup) as f64;
        match self.shape {
            Shape::Constant => self.rate,
            Shape::Linear => self.rate + (low - self.rate) * t,
            Shape::Cosine => {
                low + (self.rate - low) * (1.0 + (std::f64::consts::PI * t).cos()) / 2.0
            }
        }
    }

    pub fn is_decayed(&self, parameter: &str) -> bool {
        !self
            .undecayed
            .iter()
            .any(|part| parameter.contains(part.as_str()))
    }
}

/// Looks keys up by `section.key` and collects the canonical text on the way.
struct Keys<'a> {
    sections: &'a [Section],
    text: String,
}

impl Keys<'_> {
    fn section(&mut self, name: &str) {
        let gap = if self.text.is_empty() { "" } else { "\n" };
        self.text += &format!("{gap}[{name}]\n");
    }

    fn find(&mut self, name: &str, default: Option<Written>) -> Result<Value> {
        let (section, key) = name.split_once('.').expect("a name has two parts");
        let given = self
            .sections
            .iter()
            .find(|(found, _)| found == section)
            .and_then(|(_, keys)| keys.iter().find(|(found, _)| found == key))
            .map(|(_, written)| written.clone());
        let (value, text) = given
            .or(default)
            .ok_or_else(|| Error::new("missing", name))?;
        self.text += &format!("{key} = {text}\n");
        Ok(value)
    }

    fn count(
        &mut self,
        name: &str,
        default: Option<i64>,
        (low, high): (i64, i64),
    ) -> Result<usize> {
        let default = default.map(|value| (Value::Integer(value), value.to_string()));
        match self.find(name, default)? {
            Value::Integer(value) if (low..=high).contains(&value) => Ok(value as usize),
            Value::Integer(_) => Err(Error::new("range", name)),
            _ => Err(Error::new("type", name)),
        }
    }

    fn float(
        &mut self,
        name: &str,
        default: Option<&str>,
        is_good: impl Fn(f64) -> bool,
    ) -> Result<f64> {
        let default = default.map(|text| {
            (
                Value::Float(text.parse().expect("a number")),
                text.to_string(),
            )
        });
        let value = match self.find(name, default)? {
            Value::Integer(value) => value as f64,
            Value::Float(value) => value,
            _ => return Err(Error::new("type", name)),
        };
        if is_good(value) {
            Ok(value)
        } else {
            Err(Error::new("range", name))
        }
    }

    fn flag(&mut self, name: &str, default: bool) -> Result<bool> {
        match self.find(name, Some((Value::Bool(default), default.to_string())))? {
            Value::Bool(value) => Ok(value),
            _ => Err(Error::new("type", name)),
        }
    }

    fn choice<T: Copy>(&mut self, name: &str, default: &str, choices: &[(&str, T)]) -> Result<T> {
        let Value::Text(value) =
            self.find(name, Some((Value::Text(default.into()), quote(default))))?
        else {
            return Err(Error::new("type", name));
        };
        let found = choices.iter().find(|(choice, _)| *choice == value);
        found
            .map(|(_, choice)| *choice)
            .ok_or_else(|| Error::new("range", name))
    }

    fn path(&mut self, name: &str) -> Result<String> {
        match self.find(name, None)? {
            Value::Text(value) if value.is_empty() => Err(Error::new("range", name)),
            Value::Text(value) => Ok(value),
            _ => Err(Error::new("type", name)),
        }
    }

    fn list(&mut self, name: &str, default: &[&str]) -> Result<Vec<String>> {
        let default: Vec<String> = default.iter().map(|item| item.to_string()).collect();
        let text = write_list(&default);
        match self.find(name, Some((Value::List(default), text)))? {
            Value::List(items) => Ok(items),
            _ => Err(Error::new("type", name)),
        }
    }
}

fn quote(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", text.replace('\n', "\\n").replace('\t', "\\t"))
}

fn write_list(items: &[String]) -> String {
    let items: Vec<String> = items.iter().map(|item| quote(item)).collect();
    format!("[{}]", items.join(", "))
}

enum Line {
    Empty,
    Section(String),
    Key(String, Written),
}

fn read_sections(text: &str) -> Result<Vec<Section>> {
    let mut sections: Vec<Section> = Vec::new();
    for (number, line) in text.split('\n').enumerate() {
        let fault = |code| Error::new(code, format!("line {}", number + 1));
        let line = line.strip_suffix('\r').unwrap_or(line);
        match read_line(line).ok_or_else(|| fault("syntax"))? {
            Line::Empty => {}
            Line::Section(name) => {
                if sections.iter().any(|(found, _)| *found == name) {
                    return Err(fault("duplicate"));
                }
                sections.push((name, Vec::new()));
            }
            Line::Key(name, value) => {
                let (_, keys) = sections.last_mut().ok_or_else(|| fault("syntax"))?;
                if keys.iter().any(|(found, _)| *found == name) {
                    return Err(fault("duplicate"));
                }
                keys.push((name, value));
            }
        }
    }
    Ok(sections)
}

fn read_line(line: &str) -> Option<Line> {
    let mut cursor = Cursor { rest: line };
    cursor.blanks();
    let found = if cursor.is_at_end() {
        Line::Empty
    } else if cursor.take('[') {
        cursor.blanks();
        let name = cursor.name()?;
        cursor.blanks();
        cursor.expect(']')?;
        Line::Section(name)
    } else {
        let name = cursor.name()?;
        cursor.blanks();
        cursor.expect('=')?;
        cursor.blanks();
        Line::Key(name, cursor.value()?)
    };
    cursor.blanks();
    cursor.is_at_end().then_some(found)
}

/// The rest of a line that is being read.
struct Cursor<'a> {
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    fn blanks(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\t']);
    }

    /// Nothing or a comment is left.
    fn is_at_end(&self) -> bool {
        self.rest.is_empty() || self.rest.starts_with('#')
    }

    fn take(&mut self, c: char) -> bool {
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, c: char) -> Option<()> {
        self.take(c).then_some(())
    }

    fn take_while(&mut self, is_good: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !is_good(c)).unwrap_or(self.rest.len());
        let (found, rest) = self.rest.split_at(end);
        self.rest = rest;
        found
    }

    fn name(&mut self) -> Option<String> {
        let name = self.take_while(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'));
        (!name.is_empty()).then(|| name.to_string())
    }

    fn value(&mut self) -> Option<Written> {
        match self.rest.chars().next()? {
            '"' => {
                let text = self.string()?;
                let written = quote(&text);
                Some((Value::Text(text), written))
            }
            '[' => {
                let items = self.strings()?;
                let written = write_list(&items);
                Some((Value::List(items), written))
            }
            't' | 'f' => {
                let word = self.take_while(|c| c.is_ascii_alphabetic());
                Some((Value::Bool(word.parse().ok()?), word.to_string()))
            }
            _ => self.number(),
        }
    }

    fn string(&mut self) -> Option<String> {
        self.expect('"')?;
        let mut found = String::new();
        loop {
            let c = self.rest.chars().next()?;
            self.rest = &self.rest[c.len_utf8()..];
            match c {
                '"' => return Some(found),
                '\\' => {
                    let escape = self.rest.chars().next()?;
                    self.rest = &self.rest[escape.len_utf8()..];
                    found.push(match escape {
                        '"' | '\\' => escape,
                        'n' => '\n',
                        't' => '\t',
                        _ => return None,
                    });
                }
                c if c < ' ' && c != '\t' => return None,
                c => found.push(c),
            }
        }
    }

    fn strings(&mut self) -> Option<Vec<String>> {
        self.expect('[')?;
        let mut items = Vec::new();
        self.blanks();
        while !self.take(']') {
            items.push(self.string()?);
            self.blanks();
            if !self.take(',') {
                self.expect(']')?;
                break;
            }
            self.blanks();
        }
        Some(items)
    }

    fn number(&mut self) -> Option<Written> {
        let mut text = String::new();
        if self.take('-') {
            text.push('-');
        } else {
            self.take('+');
        }
        text += &self.digits()?;
        let mut is_whole = true;
        if self.take('.') {
            is_whole = false;
            text.push('.');
            text += &self.digits()?;
        }
        if let Some(e) = self.rest.chars().next().filter(|c| matches!(c, 'e' | 'E')) {
            is_whole = false;
            self.take(e);
            text.push(e);
            if let Some(sign) = self.rest.chars().next().filter(|c| matches!(c, '+' | '-')) {
                self.take(sign);
                text.push(sign);
            }
            text += &self.digits()?;
        }
        let value = if is_whole {
            Value::Integer(text.parse().ok()?)
        } else {
            Value::Float(text.parse().ok().filter(|value: &f64| value.is_finite())?)
        };
        Some((value, text))
    }

    /// Digits without the `_` that may stand between two of them.
    fn digits(&mut self) -> Option<String> {
        let found = self.take_while(|c| c.is_ascii_digit() || c == '_');
        let is_good = found.split('_').all(|part| !part.is_empty());
        is_good.then(|| found.replace('_', ""))
    }
}
