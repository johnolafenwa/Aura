//! Scripts: one command on each line, for tests and for work by hand.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::checkpoint::model_file;
use crate::config::Config;
use crate::corpus;
use crate::dataset::{self, Dataset};
use crate::error::{copy_directory, list, read, read_text, remove, write, Error, Result};
use crate::inspect;
use crate::json::{quote, Json};
use crate::kernels::squares;
use crate::loader::{Batch, Loader};
use crate::model::{parameters, Model};
use crate::network::Workspace;
use crate::random::{fnv, hex};
use crate::run::{Opened, Run};
use crate::sampler::{sample, Settings};

const LARGEST_SEED: u64 = 2147483646;
const LARGEST_NUMBER: u64 = 9_999_999_999;

/// For each command its number of fixed words, the keys of its other words, and whether it has a text.
const COMMANDS: [(&str, usize, &[&str], bool); 30] = [
    ("corpus", 1, &["documents", "seed"], false),
    ("write", 1, &[], true),
    ("show", 1, &[], false),
    ("list", 1, &[], false),
    ("patch", 3, &[], false),
    ("truncate", 2, &[], false),
    ("remove", 1, &[], false),
    ("copy", 2, &[], false),
    ("prepare", 2, &["shard_tokens", "validation"], false),
    ("dataset", 1, &[], false),
    ("encode", 1, &[], true),
    ("config", 1, &[], false),
    ("parameters", 1, &[], false),
    ("rates", 2, &[], false),
    ("batches", 1, &["count", "epoch", "position"], false),
    ("tokens", 1, &[], false),
    ("weights", 2, &[], false),
    ("gradients", 2, &[], false),
    ("check", 1, &[], false),
    ("open", 2, &[], false),
    ("steps", 1, &[], false),
    ("run", 0, &[], false),
    ("save", 0, &[], false),
    ("state", 0, &[], false),
    ("evaluate", 0, &[], false),
    (
        "sample",
        0,
        &["tokens", "temperature", "top_k", "top_p", "seed"],
        true,
    ),
    ("close", 0, &[], false),
    ("checkpoints", 1, &[], false),
    ("compare", 2, &[], false),
    ("summary", 1, &[], false),
];

/// The words of a command whose number, keys and text are right.
struct Command<'a> {
    name: &'a str,
    words: Vec<&'a str>,
    keys: Vec<(&'a str, &'a str)>,
    text: String,
}

impl<'a> Command<'a> {
    fn parse(line: &'a str) -> Result<Command<'a>> {
        let (before, text) = match line.find(" \"") {
            Some(place) => {
                let text = Json::parse(&line[place + 1..]);
                let text = text
                    .as_ref()
                    .and_then(Json::as_text)
                    .ok_or_else(Error::usage)?;
                (&line[..place], Some(text.to_string()))
            }
            None => (line, None),
        };
        let mut words = before.split(' ');
        let name = words.next().unwrap_or_default();
        let words: Vec<&str> = words.collect();
        let known = COMMANDS.iter().find(|(known, ..)| *known == name);
        let &(_, fixed, names, has_text) = known.ok_or_else(Error::usage)?;
        if words.contains(&"") || words.len() != fixed + names.len() || text.is_some() != has_text {
            return Err(Error::usage());
        }
        let mut keys: Vec<(&str, &str)> = Vec::new();
        for word in &words[fixed..] {
            let (key, value) = word.split_once('=').ok_or_else(Error::usage)?;
            if !names.contains(&key) || keys.iter().any(|(known, _)| *known == key) {
                return Err(Error::usage());
            }
            keys.push((key, value));
        }
        Ok(Command {
            name,
            words: words[..fixed].to_vec(),
            keys,
            text: text.unwrap_or_default(),
        })
    }

    fn key(&self, name: &str) -> &'a str {
        let found = self.keys.iter().find(|(key, _)| *key == name);
        found.expect("all keys of a command are given").1
    }

    fn number(&self, name: &str, low: u64, high: u64) -> Result<u64> {
        whole(self.key(name), low, high)
    }

    fn real(&self, name: &str, high: f64) -> Result<f64> {
        let text = self.key(name);
        let is_good = match text.split_once('.') {
            Some((left, right)) => is_digits(left) && is_digits(right),
            None => is_digits(text),
        };
        let value = if is_good { text.parse().ok() } else { None };
        value
            .filter(|&value| value <= high)
            .ok_or_else(Error::usage)
    }
}

fn is_digits(text: &str) -> bool {
    (1..=10).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn whole(text: &str, low: u64, high: u64) -> Result<u64> {
    let value = if is_digits(text) {
        text.parse().ok()
    } else {
        None
    };
    value
        .filter(|value| (low..=high).contains(value))
        .ok_or_else(Error::usage)
}

/// Bytes from pairs of hexadecimal digits.
fn hex_bytes(text: &str) -> Result<Vec<u8>> {
    let is_good = !text.is_empty()
        && text.len().is_multiple_of(2)
        && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !is_good {
        return Err(Error::usage());
    }
    let pairs = (0..text.len()).step_by(2).map(|i| &text[i..i + 2]);
    Ok(pairs
        .map(|pair| u8::from_str_radix(pair, 16).expect("two digits"))
        .collect())
}

fn join<T: ToString>(items: impl IntoIterator<Item = T>, between: &str) -> String {
    items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>()
        .join(between)
}

fn or_dash(text: String) -> String {
    if text.is_empty() {
        "-".into()
    } else {
        text
    }
}

pub struct Script {
    root: PathBuf,
    run: Option<Run>,
}

impl Script {
    pub fn new(root: &Path) -> Script {
        Script {
            root: root.into(),
            run: None,
        }
    }

    /// Runs all commands of a script and prints what they say.
    pub fn execute(&mut self, text: &str, out: &mut impl Write) -> io::Result<()> {
        for line in text
            .split('\n')
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let lines = Command::parse(line).and_then(|command| self.command(&command));
            let lines = lines.unwrap_or_else(|error| {
                let mut lines = self.run.as_mut().map(Run::take_lines).unwrap_or_default();
                lines.push(error.to_string());
                if matches!(error, Error::Diverged(_)) {
                    self.run = None;
                }
                lines
            });
            for line in lines {
                writeln!(out, "{line}")?;
            }
        }
        Ok(())
    }

    fn command(&mut self, command: &Command) -> Result<Vec<String>> {
        let words = &command.words;
        let path = |i: usize| self.root.join(words[i]);
        match command.name {
            "corpus" => {
                let documents = command.number("documents", 0, 1_000_000)?;
                let text =
                    corpus::make(documents as usize, command.number("seed", 0, LARGEST_SEED)?);
                write(&path(0), text.as_bytes())?;
                let hash = hex(fnv(text.as_bytes()));
                Ok(vec![format!(
                    "documents={documents} bytes={} hash={hash}",
                    text.len()
                )])
            }
            "write" => {
                write(&path(0), command.text.as_bytes())?;
                Ok(vec![format!("bytes={}", command.text.len())])
            }
            "show" => {
                let text = read_text(&path(0))?;
                let lines = text.strip_suffix('\n').unwrap_or(&text).split('\n');
                Ok(if text.is_empty() {
                    Vec::new()
                } else {
                    lines.map(String::from).collect()
                })
            }
            "list" => Ok(vec![or_dash(list(&path(0))?.join(" "))]),
            "patch" => {
                let at = whole(words[1], 0, LARGEST_NUMBER)? as usize;
                let bytes = hex_bytes(words[2])?;
                let mut data = read(&path(0))?;
                data.get_mut(at..at + bytes.len())
                    .ok_or_else(Error::usage)?
                    .copy_from_slice(&bytes);
                write(&path(0), &data)?;
                Ok(vec!["patched".into()])
            }
            "truncate" => {
                let size = whole(words[1], 0, LARGEST_NUMBER)? as usize;
                let data = read(&path(0))?;
                if size >= data.len() {
                    return Err(Error::usage());
                }
                write(&path(0), &data[..size])?;
                Ok(vec!["truncated".into()])
            }
            "remove" => {
                remove(&path(0))?;
                Ok(vec!["removed".into()])
            }
            "copy" => {
                if path(1).exists() {
                    return Err(Error::io(&path(1)));
                }
                copy_directory(&path(0), &path(1)).map_err(|_| Error::io(&path(0)))?;
                Ok(vec!["copied".into()])
            }
            "prepare" => {
                let shard_tokens = command.number("shard_tokens", 1, LARGEST_NUMBER)? as usize;
                let validation = command.number("validation", 0, LARGEST_NUMBER)? as usize;
                let documents = corpus::read_documents(&path(0))?;
                dataset::prepare(&documents, &path(1), shard_tokens, validation)?;
                Ok(Dataset::open(&path(1))?.lines())
            }
            "dataset" => Ok(Dataset::open(&path(0))?.lines()),
            "encode" => {
                let tokens = Dataset::open(&path(0))?.vocabulary.encode(&command.text)?;
                Ok(vec![or_dash(join(tokens, ","))])
            }
            "config" => Ok(self
                .config(words[0])?
                .text
                .lines()
                .map(String::from)
                .collect()),
            "parameters" => self.parameters(words[0]),
            "rates" => {
                let steps = words[1].split(',').map(|step| whole(step, 1, 1_000_000));
                let steps = steps.collect::<Result<Vec<_>>>()?;
                let config = self.config(words[0])?;
                if steps.iter().any(|&step| step > config.steps as u64) {
                    return Err(Error::usage());
                }
                let rates = steps
                    .iter()
                    .map(|&step| format!("{:.8}", config.rate_at(step as usize)));
                Ok(vec![join(rates, " ")])
            }
            "batches" => self.batches(command),
            "tokens" => {
                let (config, _, mut loader) = self.source(words[0])?;
                let batch = loader.next_batch();
                let rows = batch
                    .inputs
                    .chunks(config.context)
                    .zip(batch.targets.chunks(config.context));
                Ok(rows
                    .map(|(inputs, targets)| join(inputs.iter().chain(targets.last()), ","))
                    .collect())
            }
            "weights" => {
                let (config, dataset, _) = self.source(words[0])?;
                let model = Model::new(&config, dataset.vocabulary.size());
                write(&path(1), &model_file(&model.parameters, &model.values, 0))?;
                Ok(vec![format!(
                    "tensors={} parameters={}",
                    model.parameters.len(),
                    model.values.len()
                )])
            }
            "gradients" => {
                let (mut model, batch) = self.first_batch(words[0])?;
                let mut work = Workspace::new(&model.sizes, model.sizes.context);
                let mut slopes = vec![0.0; model.values.len()];
                let loss = model.gradients(&batch, false, 1.0, &mut work, &mut slopes);
                write(&path(1), &model_file(&model.parameters, &slopes, 0))?;
                Ok(vec![format!(
                    "loss={loss:.3} norm={:.3}",
                    squares(model.level, &slopes).sqrt()
                )])
            }
            "check" => self.check(words[0]),
            "open" => {
                self.run = None;
                let run = Run::open(&self.root, self.config(words[0])?, path(1))?;
                let line = match run.opened {
                    Opened::New => "new".into(),
                    Opened::From { step, skipped } => {
                        format!("opened step={step} skipped={skipped}")
                    }
                };
                self.run = Some(run);
                Ok(vec![line])
            }
            "steps" => {
                let count = whole(words[0], 1, 1_000_000)?;
                self.steps(count)
            }
            "run" => self.steps(u64::MAX),
            "save" => {
                let run = self.opened()?;
                run.save()?;
                Ok(run.take_lines())
            }
            "state" => self.state(),
            "evaluate" => {
                let found = self.opened()?.evaluate();
                if found.tokens == 0 {
                    return Err(Error::new("data", "validation"));
                }
                if !found.loss.is_finite() {
                    return Err(Error::Diverged(None));
                }
                Ok(vec![format!(
                    "loss={:.3} accuracy={:.2} tokens={}",
                    found.loss, found.accuracy, found.tokens
                )])
            }
            "sample" => {
                let settings = Settings {
                    tokens: command.number("tokens", 1, 10_000)? as usize,
                    temperature: command.real("temperature", 10.0)?,
                    top_k: command.number("top_k", 0, LARGEST_NUMBER)? as usize,
                    top_p: command.real("top_p", 1.0)?,
                    seed: command.number("seed", 0, LARGEST_SEED)?,
                };
                let run = self.opened()?;
                let vocabulary = &run.dataset.vocabulary;
                let found = sample(
                    &run.model,
                    vocabulary,
                    run.config.context,
                    &command.text,
                    &settings,
                )?;
                let stop = if found.is_ended { "end" } else { "length" };
                Ok(vec![format!(
                    "{} tokens={} stop={stop}",
                    quote(&found.text),
                    found.tokens
                )])
            }
            "close" => {
                self.opened()?;
                self.run = None;
                Ok(vec!["closed".into()])
            }
            "checkpoints" => inspect::checkpoints(&self.root, words[0]),
            "compare" => Ok(vec![inspect::compare(&self.root, words[0], words[1])?]),
            "summary" => inspect::summary(&read_text(&path(0).join("log.jsonl"))?),
            name => unreachable!("the table has the command {name}"),
        }
    }

    fn opened(&mut self) -> Result<&mut Run> {
        self.run.as_mut().ok_or_else(|| Error::plain("closed"))
    }

    fn config(&self, file: &str) -> Result<Config> {
        Config::parse(&read(&self.root.join(file))?)
    }

    fn source(&self, file: &str) -> Result<(Config, Dataset, Loader)> {
        let config = self.config(file)?;
        let dataset = Dataset::open(&self.root.join(&config.data_path))?;
        let loader = Loader::new(&dataset, &config)?;
        Ok((config, dataset, loader))
    }

    /// A new model and the first batch for it.
    fn first_batch(&self, file: &str) -> Result<(Model, Batch)> {
        let (config, dataset, mut loader) = self.source(file)?;
        Ok((
            Model::new(&config, dataset.vocabulary.size()),
            loader.next_batch(),
        ))
    }

    fn parameters(&self, file: &str) -> Result<Vec<String>> {
        let config = self.config(file)?;
        let dataset = Dataset::open(&self.root.join(&config.data_path))?;
        let found = parameters(&config, dataset.vocabulary.size());
        let mut lines = Vec::new();
        for parameter in &found {
            let decayed = if config.is_decayed(&parameter.name) {
                "decayed"
            } else {
                "undecayed"
            };
            lines.push(format!(
                "{} {} {decayed}",
                parameter.name,
                join(&parameter.shape, "x")
            ));
        }
        lines.push(format!(
            "parameters={}",
            found
                .iter()
                .map(|parameter| parameter.place.len())
                .sum::<usize>()
        ));
        Ok(lines)
    }

    fn batches(&self, command: &Command) -> Result<Vec<String>> {
        let count = command.number("count", 1, 1000)?;
        let epoch = command.number("epoch", 0, 1_000_000)? as usize;
        let position = command.number("position", 0, LARGEST_NUMBER)? as usize;
        let (_, _, mut loader) = self.source(command.words[0])?;
        if !loader.move_to(epoch, position) {
            return Err(Error::usage());
        }
        let mut lines = Vec::new();
        for _ in 0..count {
            let mut line = format!("{}:{}", loader.epoch(), loader.position());
            for (shard, window) in loader.next_windows() {
                line += &format!(" {shard}:{window}");
            }
            lines.push(line);
        }
        Ok(lines)
    }

    /// Compares the largest gradient of each parameter with a difference of losses.
    fn check(&self, file: &str) -> Result<Vec<String>> {
        let (mut model, batch) = self.first_batch(file)?;
        let mut work = Workspace::new(&model.sizes, model.sizes.context);
        let mut slopes = vec![0.0; model.values.len()];
        model.gradients(&batch, false, 1.0, &mut work, &mut slopes);
        let places: Vec<_> = model
            .parameters
            .iter()
            .map(|parameter| parameter.place.clone())
            .collect();
        let mut good = 0;
        for place in &places {
            let mut largest = place.start;
            for i in place.clone() {
                if slopes[i].abs() > slopes[largest].abs() {
                    largest = i;
                }
            }
            let old = model.values[largest];
            let mut loss_at = |value: f32| {
                model.values[largest] = value;
                model.turned.renew(model.level, &model.sizes, &model.values);
                model.evaluate(&batch, &mut work).0 / batch.targets.len() as f64
            };
            let (high, low) = (old + 0.01, old - 0.01);
            let slope = (loss_at(high) - loss_at(low)) / (f64::from(high) - f64::from(low));
            loss_at(old);
            let gradient = f64::from(slopes[largest]);
            good += usize::from((slope - gradient).abs() <= 0.002 + 0.02 * gradient.abs());
        }
        Ok(vec![format!("checked={} good={good}", places.len())])
    }

    /// Does up to `count` steps, but at least tries one.
    fn steps(&mut self, count: u64) -> Result<Vec<String>> {
        let run = self.opened()?;
        run.step()?;
        for _ in 1..count {
            if run.is_finished() {
                break;
            }
            run.step()?;
        }
        Ok(run.take_lines())
    }

    fn state(&mut self) -> Result<Vec<String>> {
        let state = self.opened()?.state();
        Ok(vec![format!(
            "step={} epoch={} position={} dropout={} tokens={} clipped={} evaluations={} best={} best_step={} \
             best_checkpoint={} bad={} finished={}",
            state.step,
            state.epoch,
            state.position,
            state.dropout,
            state.tokens,
            state.clipped,
            state.evaluations,
            state.best_loss.map_or("-".into(), |loss| format!("{loss:.3}")),
            state.best_step,
            state.best_checkpoint,
            state.bad,
            state.finished
        )])
    }
}
