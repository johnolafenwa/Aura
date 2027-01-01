//! Runs scripts: commands on files, on the parts of the server, and on an
//! engine whose clock is set by its steps.

use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use crate::answer_text::AnswerText;
use crate::api::{self, Prompt};
use crate::benchmark;
use crate::config::Config;
use crate::engine::{Output, Settings};
use crate::fault::{Fault, Result};
use crate::http;
use crate::json::{self, Value};
use crate::learn;
use crate::model::{Model, PageStore, Room, Run, PAGE};
use crate::random::{hash_hex, Random};
use crate::sampler::{self, Sampler, Sampling, Seen};
use crate::service::Service;
use crate::tokenizer::{self, Kept, Tokenizer};
use crate::weights::{self, joined, WeightFile};

const LARGEST: u64 = 1_000_000_000;
const STEP_MILLISECONDS: u64 = 10;

pub struct Session {
    dir: PathBuf,
    loaded: Option<(Arc<Model>, Arc<Tokenizer>)>,
    service: Option<Service>,
    clock: u64,
    out: String,
}

impl Session {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            loaded: None,
            service: None,
            clock: 0,
            out: String::new(),
        }
    }

    /// Runs all lines and gives what they print.
    pub fn run_script(mut self, script: &str) -> String {
        for line in script.split('\n') {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Err(fault) = self.command(line) {
                self.print(format!("error: {fault}"));
            }
        }
        self.out
    }

    fn print(&mut self, line: impl AsRef<str>) {
        self.out += line.as_ref();
        self.out.push('\n');
    }

    fn command(&mut self, line: &str) -> Result<()> {
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        match name {
            "make-tokenizer" => self.make_tokenizer(rest),
            "make-model" => self.make_model(rest),
            "inspect" => self.inspect(rest),
            "patch" => self.patch(rest),
            "truncate" => self.truncate(rest),
            "load" => self.load(rest),
            "pieces" => self.pieces(rest),
            "encode" => self.encode(rest),
            "decode" => self.decode(rest),
            "top" => self.top(rest),
            "sample" => self.sample(rest),
            "stream" => self.stream(rest),
            "http" => self.http(rest),
            "engine" => self.engine(rest),
            "request" => self.request(rest),
            "step" => self.step(rest),
            "run" => self.run(),
            "cancel" => self.cancel(rest),
            "state" => self.state(),
            _ => Err(Fault::Usage),
        }
    }

    fn make_tokenizer(&mut self, rest: &str) -> Result<()> {
        let (file, arguments) = file_and_arguments(rest, ["ranks", "seed"])?;
        let [ranks, seed] = arguments;
        let ranks = number(ranks, 256, 100_000)?;
        let seed = make_seed(seed)?;
        let tokens = learn::learn(ranks as usize, seed);
        let bytes = tokenizer::to_file(&tokens);
        fs::write(self.dir.join(file), &bytes)?;
        self.print(format!(
            "ranks={} bytes={} hash={}",
            tokens.len(),
            bytes.len(),
            hash_hex(&bytes)
        ));
        Ok(())
    }

    fn make_model(&mut self, rest: &str) -> Result<()> {
        let names = [
            "name", "vocab", "dim", "layers", "heads", "kv_heads", "hidden", "context", "seed",
        ];
        let (file, [name, sizes @ .., seed]) = file_and_arguments(rest, names)?;
        let mut numbers = [0; 7];
        for (number, text) in numbers.iter_mut().zip(sizes) {
            *number = size(text)?;
        }
        let [vocab, dim, layers, heads, kv_heads, hidden, context] = numbers;
        let config = Config {
            name: name.to_owned(),
            vocab,
            dim,
            layers,
            heads,
            kv_heads,
            hidden,
            context,
            rope_base: 10_000.0,
            norm_eps: 0.000_01,
        };
        let seed = make_seed(seed)?;
        config.check()?;
        let made = weights::make(&config, seed);
        fs::write(self.dir.join(file), &made.file)?;
        self.print(format!(
            "tensors={} parameters={} bytes={} hash={}",
            made.tensors,
            made.parameters,
            made.file.len(),
            hash_hex(&made.file)
        ));
        Ok(())
    }

    fn inspect(&mut self, rest: &str) -> Result<()> {
        let data = fs::read(self.dir.join(word(rest)?))?;
        let file = WeightFile::parse(&data)?;
        let sizes = file
            .config
            .sizes()
            .map(|(name, size)| format!("{name}={size}"));
        self.print(format!("{} {}", file.config.name, sizes.join(" ")));
        for (name, tensor) in &file.tensors {
            self.print(format!(
                "{name} {} {} {}",
                joined(&tensor.shape, "x"),
                tensor.start,
                tensor.end
            ));
        }
        Ok(())
    }

    fn patch(&mut self, rest: &str) -> Result<()> {
        let [file, offset, hex] = words(rest)?;
        let offset = number(offset, 0, LARGEST)?;
        let bytes = from_hex(hex).ok_or(Fault::Usage)?;
        let path = self.dir.join(file);
        let mut file = OpenOptions::new().write(true).open(path)?;
        if offset + bytes.len() as u64 > file.metadata()?.len() {
            return Err(Fault::Usage);
        }
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&bytes)?;
        self.print("patched");
        Ok(())
    }

    fn truncate(&mut self, rest: &str) -> Result<()> {
        let [file, size] = words(rest)?;
        let size = number(size, 0, LARGEST)?;
        let file = OpenOptions::new().write(true).open(self.dir.join(file))?;
        if file.metadata()?.len() <= size {
            return Err(Fault::Usage);
        }
        file.set_len(size)?;
        self.print("truncated");
        Ok(())
    }

    fn load(&mut self, rest: &str) -> Result<()> {
        let [model, tokenizer] = words(rest)?;
        let (model, tokenizer) = benchmark::load(&self.dir.join(model), &self.dir.join(tokenizer))?;
        self.print(format!("loaded {}", model.config.name));
        self.loaded = Some((model, tokenizer));
        self.service = None;
        Ok(())
    }

    fn loaded(&self) -> Result<(Arc<Model>, Arc<Tokenizer>)> {
        self.loaded.clone().ok_or(Fault::State)
    }

    fn pieces(&mut self, rest: &str) -> Result<()> {
        let text = json_string(rest)?;
        let pieces: Vec<String> = tokenizer::pieces(&text).map(json::quoted).collect();
        self.print(pieces.join(" "));
        Ok(())
    }

    fn encode(&mut self, rest: &str) -> Result<()> {
        let text = json_string(rest)?;
        let (_, tokenizer) = self.loaded()?;
        let mut tokens = Vec::new();
        tokenizer.encode(&text, &mut Kept::default(), &mut tokens);
        self.print(joined(&tokens, ","));
        Ok(())
    }

    fn decode(&mut self, rest: &str) -> Result<()> {
        let (_, tokenizer) = self.loaded()?;
        let tokens = json_places(&json_value(rest)?, tokenizer.vocab())?;
        self.print(json::quoted(&tokenizer.decode(&tokens)));
        Ok(())
    }

    fn top(&mut self, rest: &str) -> Result<()> {
        let (count, text) = rest.split_once(' ').ok_or(Fault::Usage)?;
        let count = number(count, 1, 1_000_000)? as usize;
        let text = json_string(text)?;
        let (model, tokenizer) = self.loaded()?;
        let tokens = Prompt::Text(text).tokens(&tokenizer, &mut Kept::default());
        if tokens.len() > model.config.context {
            return Err(Fault::Usage);
        }
        let pages: Vec<usize> = (0..tokens.len().div_ceil(PAGE)).collect();
        let mut store = PageStore::new(&model.config, pages.len());
        let mut room = Room::default();
        let run = Run {
            pages: &pages,
            start: 0,
            tokens: &tokens,
            scored: true,
        };
        model.forward(&[run], &mut store, &mut room);
        let mut sampler = Sampler::default();
        sampler.round(&room.scores[..model.config.vocab]);
        for (token, score) in sampler.ranked(count) {
            let text = json::quoted(&tokenizer.decode(&[token]));
            self.print(format!("{token} {} {text}", (score * 10.0 + 0.5).floor()));
        }
        Ok(())
    }

    fn sample(&mut self, rest: &str) -> Result<()> {
        let names = [
            "temperature",
            "top_k",
            "top_p",
            "penalty",
            "seed",
            "count",
            "seen",
        ];
        let (scores, arguments) = file_and_arguments(rest, names)?;
        let [temperature, top_k, top_p, penalty, seed, count, seen] = arguments;
        let scores = json_value(scores)?;
        let scores: Option<Vec<f64>> = scores
            .as_array()
            .ok_or(Fault::Usage)?
            .iter()
            .map(Value::as_f64)
            .collect();
        let scores: Vec<f64> = scores
            .ok_or(Fault::Usage)?
            .into_iter()
            .map(sampler::round_one)
            .collect();
        if scores.is_empty() {
            return Err(Fault::Usage);
        }
        let real = |text, range: &api::NumberRange| {
            json::parse_number(text)
                .map(|number| number.float)
                .filter(|&x| (range.holds)(x))
                .ok_or(Fault::Usage)
        };
        let sampling = Sampling {
            temperature: real(temperature, &api::TEMPERATURE)?,
            top_k: number(top_k, 0, 1_000_000)? as usize,
            top_p: real(top_p, &api::TOP_P)?,
            penalty: real(penalty, &api::PENALTY)?,
        };
        let mut random = Random::for_request(number(seed, 0, LARGEST)?);
        let count = number(count, 1, 1_000_000)?;
        let seen = json_places(&json_value(seen)?, scores.len())?;
        let mut places = Seen::default();
        seen.into_iter().for_each(|place| places.add(place));
        let mut sampler = Sampler::default();
        let chosen: Vec<u32> = (0..count)
            .map(|_| {
                sampler.set(&scores);
                sampler.choose(&places, &sampling, &mut random)
            })
            .collect();
        self.print(joined(&chosen, ","));
        Ok(())
    }

    fn stream(&mut self, rest: &str) -> Result<()> {
        let (stops, tokens) = rest.split_once(' ').ok_or(Fault::Usage)?;
        let stops = json_value(stops)?;
        let stops: Option<Vec<String>> = stops
            .as_array()
            .ok_or(Fault::Usage)?
            .iter()
            .map(|stop| stop.as_str().map(str::to_owned))
            .collect();
        let stops = stops
            .filter(|stops| api::stops_fit(stops))
            .ok_or(Fault::Usage)?;
        let tokens = json_value(tokens)?;
        let (_, tokenizer) = self.loaded()?;
        let tokens = json_places(&tokens, tokenizer.vocab())?;
        let mut text = AnswerText::new(stops);
        let stopped_at = |text: &mut AnswerText, parts: &mut Vec<String>| {
            tokens.iter().any(|&token| {
                let found = text.push(tokenizer.bytes(token));
                let part = if found {
                    text.finish(true)
                } else {
                    text.release()
                };
                if !part.is_empty() {
                    parts.push(json::quoted(part));
                }
                found
            })
        };
        let mut parts = Vec::new();
        if stopped_at(&mut text, &mut parts) {
            parts.push("stop".into());
        } else {
            let part = text.finish(false);
            if !part.is_empty() {
                parts.push(json::quoted(part));
            }
            parts.push("length".into());
        }
        self.print(parts.join(" "));
        Ok(())
    }

    fn http(&mut self, rest: &str) -> Result<()> {
        let data = json_string(rest)?;
        let line = match http::parse_request(data.as_bytes()) {
            Ok(Some(request)) => {
                let body = json::quoted(&String::from_utf8_lossy(request.body));
                format!("{} {} {body}", request.method, request.target)
            }
            Ok(None) => "incomplete".into(),
            Err(error) => format!("error {} {}", error.status, error.code),
        };
        self.print(line);
        Ok(())
    }

    fn engine(&mut self, rest: &str) -> Result<()> {
        let values = arguments(
            rest,
            ["pages", "batch", "tokens", "waiting", "user_waiting"],
        )?;
        let mut numbers = [0; 5];
        for (value, text) in numbers.iter_mut().zip(values) {
            *value = number(text, 0, LARGEST)? as usize;
        }
        let [pages, batch, tokens, waiting, user_waiting] = numbers;
        let (model, tokenizer) = self.loaded()?;
        let settings = Settings {
            pages,
            batch,
            tokens,
            waiting,
            user_waiting,
        };
        self.service = Some(Service::new(model, tokenizer, settings, 0)?);
        self.clock = 0;
        self.print("engine");
        Ok(())
    }

    fn service(&mut self) -> Result<&mut Service> {
        self.service.as_mut().ok_or(Fault::State)
    }

    fn request(&mut self, rest: &str) -> Result<()> {
        let clock = self.clock;
        let service = self.service()?;
        let mut words = rest.splitn(3, ' ');
        let method = words
            .next()
            .filter(|word| !word.is_empty())
            .ok_or(Fault::Usage)?;
        let target = words
            .next()
            .filter(|word| !word.is_empty())
            .ok_or(Fault::Usage)?;
        let body = words.next().unwrap_or("");
        let (number, reply) = service.request(method, target, body.as_bytes(), clock);
        match reply {
            None => self.print(format!("#{number} queued")),
            Some(reply) => self.print_body(number, reply.status, &reply.body),
        }
        Ok(())
    }

    fn print_body(&mut self, number: u64, status: u16, body: &str) {
        self.print(format!(
            "#{number} {status} {}",
            body.strip_suffix('\n').unwrap_or(body)
        ));
    }

    /// Runs a step if there is something to do.
    fn step_once(&mut self) -> Result<bool> {
        let clock = self.clock + STEP_MILLISECONDS;
        let service = self.service()?;
        if !service.engine.busy() {
            return Ok(false);
        }
        let outputs = service.step(clock);
        self.clock = clock;
        for (number, output) in outputs {
            match output {
                Output::Plain(body) => self.print_body(number, 200, &body),
                Output::Events { events, .. } => {
                    for event in events.split_terminator("\n\n") {
                        self.print(format!("#{number} {event}"));
                    }
                }
            }
        }
        Ok(true)
    }

    fn step(&mut self, rest: &str) -> Result<()> {
        let count = if rest.is_empty() {
            1
        } else {
            number(rest, 1, 1_000_000)?
        };
        for _ in 0..count {
            if !self.step_once()? {
                break;
            }
        }
        Ok(())
    }

    fn run(&mut self) -> Result<()> {
        let mut steps = 0;
        while self.step_once()? {
            steps += 1;
        }
        self.print(format!("steps={steps}"));
        Ok(())
    }

    fn cancel(&mut self, rest: &str) -> Result<()> {
        let service = self.service()?;
        service.engine.cancel(number(rest, 0, LARGEST)?)?;
        self.print("cancelled");
        Ok(())
    }

    fn state(&mut self) -> Result<()> {
        let engine = &self.service()?.engine;
        let list = |numbers: Vec<u64>| {
            if numbers.is_empty() {
                "-".into()
            } else {
                joined(&numbers, ",")
            }
        };
        let gauges = engine.gauges();
        let mut lines = vec![format!(
            "running={} waiting={} used={} cached={} free={}",
            list(engine.running()),
            list(engine.waiting()),
            gauges.used,
            gauges.cached,
            gauges.free
        )];
        lines.extend(
            engine
                .work()
                .map(|(user, work)| format!("user {} {work}", json::quoted(user))),
        );
        self.print(lines.join("\n"));
        Ok(())
    }
}

/// The first word, which must be there.
fn word(rest: &str) -> Result<&str> {
    rest.split(' ')
        .next()
        .filter(|word| !word.is_empty())
        .ok_or(Fault::Usage)
}

fn words<const N: usize>(rest: &str) -> Result<[&str; N]> {
    let words: Vec<&str> = rest
        .split(' ')
        .filter(|word| !word.is_empty())
        .take(N)
        .collect();
    words.try_into().map_err(|_| Fault::Usage)
}

/// A first word and arguments like `key=value` after it.
fn file_and_arguments<'a, const N: usize>(
    rest: &'a str,
    names: [&str; N],
) -> Result<(&'a str, [&'a str; N])> {
    let file = word(rest)?;
    let rest = rest[file.len()..].strip_prefix(' ').ok_or(Fault::Usage)?;
    Ok((file, arguments(rest, names)?))
}

/// The values of `names`, each of which must be there once.
fn arguments<'a, const N: usize>(rest: &'a str, names: [&str; N]) -> Result<[&'a str; N]> {
    let mut values = [None; N];
    for word in rest.split(' ') {
        let (name, value) = word.split_once('=').ok_or(Fault::Usage)?;
        let place = names
            .iter()
            .position(|&known| known == name)
            .ok_or(Fault::Usage)?;
        if values[place].replace(value).is_some() {
            return Err(Fault::Usage);
        }
    }
    let values: Vec<&str> = values.into_iter().flatten().collect();
    values.try_into().map_err(|_| Fault::Usage)
}

fn number(text: &str, least: u64, most: u64) -> Result<u64> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let value = u64::from_str(text).ok().filter(|_| digits);
    value
        .filter(|value| (least..=most).contains(value))
        .ok_or(Fault::Usage)
}

/// A number of `make-model`. The configuration checks its range.
fn size(text: &str) -> Result<usize> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Fault::Usage);
    }
    Ok(text.parse().unwrap_or(usize::MAX))
}

fn make_seed(text: &str) -> Result<u64> {
    number(text, 1, 2_147_483_646)
}

fn json_value(text: &str) -> Result<Value> {
    json::parse(text.as_bytes()).ok_or(Fault::Usage)
}

fn json_string(text: &str) -> Result<String> {
    match json_value(text)? {
        Value::String(text) => Ok(text),
        _ => Err(Fault::Usage),
    }
}

/// An array of whole numbers below `limit`.
fn json_places(value: &Value, limit: usize) -> Result<Vec<u32>> {
    let place = |item: &Value| {
        u32::try_from(item.as_i64()?)
            .ok()
            .filter(|&place| (place as usize) < limit)
    };
    value
        .as_array()
        .and_then(|items| items.iter().map(place).collect())
        .ok_or(Fault::Usage)
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u32>> = text.chars().map(|digit| digit.to_digit(16)).collect();
    let digits = digits.filter(|digits| digits.len() % 2 == 0)?;
    Some(
        digits
            .chunks(2)
            .map(|pair| (pair[0] * 16 + pair[1]) as u8)
            .collect(),
    )
}
