//! Scripts: commands that make and look at files, and that talk to a service.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use crate::batch;
use crate::client::Client;
use crate::dataset::{self, write_file, Layout, Written};
use crate::fault::{fault, Fault, Result};
use crate::feed::Feed;
use crate::frame::{self, Frame};
use crate::hash::crc_hex;
use crate::json::{self, Value};
use crate::manifest::{Kind, Manifest};
use crate::position::Position;
use crate::samples::{self, Key, Sink};
use crate::service::Service;
use crate::settings::Config;
use crate::shelf;
use crate::source::shard_order;
use crate::synth::{self, Plan, Style};
use crate::tar;
use crate::vocabulary::Vocabulary;

/// The largest number in a script, and the most shards and samples in each that it can make.
const MOST: u64 = 1 << 40;
const MOST_SHARDS: u64 = 100_000;
const MOST_SAMPLES: u64 = 1_000_000;

struct Script<'a> {
    dir: &'a Path,
    config: Option<Arc<Config>>,
    service: Option<Service>,
    clients: HashMap<String, Client>,
    /// What the current command prints.
    out: String,
}

pub fn run(file: &str, dir: &Path) -> Result<()> {
    let text = std::fs::read_to_string(file).map_err(|_| fault("io", file))?;
    let mut script = Script {
        dir,
        config: None,
        service: None,
        clients: HashMap::new(),
        out: String::new(),
    };
    let mut out = BufWriter::new(std::io::stdout().lock());
    for line in text
        .split('\n')
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let result = script.command(line);
        let printed = writeln!(out, "> {line}").and_then(|()| out.write_all(script.out.as_bytes()));
        let printed = printed.and_then(|()| match &result {
            Ok(()) => Ok(()),
            Err(fault) => writeln!(out, "error: {fault}"),
        });
        if printed.is_err() {
            break;
        }
        script.out.clear();
    }
    script.stop();
    out.flush().map_err(|_| fault("io", "standard output"))
}

/// A number of 1 to 15 decimal digits, at most `MOST`.
pub fn number<T: TryFrom<u64>>(word: &str) -> Option<T> {
    let good = (1..=15).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_digit());
    let number = good.then(|| word.parse::<u64>().ok())??;
    T::try_from(number).ok().filter(|_| number <= MOST)
}

fn read(dir: &Path, file: &str) -> Result<Vec<u8>> {
    std::fs::read(dir.join(file)).map_err(|_| fault("io", file))
}

/// The bytes that a `<rest>` stands for.
fn unescape(rest: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut parts = rest.split('\\');
    out.extend_from_slice(parts.next()?.as_bytes());
    while let Some(part) = parts.next() {
        let after = match part.as_bytes().first() {
            None => {
                // Two backslashes in a row: what follows the second one is plain.
                out.push(b'\\');
                parts.next()?
            }
            Some(b'n') => {
                out.push(b'\n');
                &part[1..]
            }
            Some(b't') => {
                out.push(b'\t');
                &part[1..]
            }
            Some(b'x') => {
                let digits = part
                    .get(1..3)
                    .filter(|digits| digits.bytes().all(|digit| digit.is_ascii_hexdigit()))?;
                out.push(u8::from_str_radix(digits, 16).ok()?);
                &part[3..]
            }
            Some(b'z') => {
                let (count, after) = part[1..].split_once(';')?;
                let count: usize = number(count).filter(|_| (1..=6).contains(&count.len()))?;
                out.resize(out.len() + count, 0);
                after
            }
            Some(_) => return None,
        };
        out.extend_from_slice(after.as_bytes());
    }
    Some(out)
}

fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn shard_problem(file: &str, problem: &str) -> Fault {
    fault("shard", format!("{file}: {problem}"))
}

impl Script<'_> {
    fn command(&mut self, line: &str) -> Result<()> {
        let words: Vec<&str> = line.split(' ').collect();
        // A command gives nothing when its words are wrong.
        self.files(&words, line)
            .or_else(|| self.looks(&words, line))
            .or_else(|| self.talks(&words, line))
            .unwrap_or_else(|| Err(fault("usage", words[0])))
    }

    fn print(&mut self, line: &str) {
        self.out.push_str(line);
        self.out.push('\n');
    }

    fn print_sum(&mut self, data: &[u8]) {
        self.print(&format!("{} {}", data.len(), crc_hex(data)));
    }

    fn files(&mut self, words: &[&str], line: &str) -> Option<Result<()>> {
        match *words {
            ["write", file, _, ..] => {
                let data = unescape(&line["write ".len() + file.len() + 1..])?;
                Some(self.store(file, &data))
            }
            ["crc", file] => Some(read(self.dir, file).map(|data| self.print_sum(&data))),
            ["flip", file, offset, mask] => {
                let (offset, mask) = (number::<u64>(offset)?, number::<u8>(mask)?);
                let mut data = match read(self.dir, file) {
                    Ok(data) => data,
                    Err(fault) => return Some(Err(fault)),
                };
                *data.get_mut(usize::try_from(offset).ok()?)? ^= mask;
                Some(self.store(file, &data))
            }
            ["cut", file, size] => {
                let size = number::<u64>(size)?;
                Some(read(self.dir, file).and_then(|mut data| {
                    data.truncate(size as usize);
                    self.store(file, &data)
                }))
            }
            ["remove", file] => {
                Some(std::fs::remove_file(self.dir.join(file)).map_err(|_| fault("io", file)))
            }
            ["vocab", file, seed, count] => {
                let seed = number(seed).filter(|seed| (1..=2_147_483_646).contains(seed))?;
                let count = number(count).filter(|count| (256..=65_000).contains(count))?;
                let (data, count) = synth::vocabulary(seed, count);
                Some(
                    write_file(self.dir, file, &data)
                        .map(|()| self.print(&format!("{count} {}", crc_hex(&data)))),
                )
            }
            ["make", name, layout, style, seed, shards, samples, ref vocab @ ..] => {
                let style = Style::parse(style)?;
                let seed = number(seed).filter(|seed| (1..=2_147_483_646).contains(seed))?;
                let shards =
                    number::<u64>(shards).filter(|shards| (1..=MOST_SHARDS).contains(shards))?;
                let samples = number::<u64>(samples)
                    .filter(|samples| (1..=MOST_SAMPLES).contains(samples))?;
                let layout = self.layout(name, layout, vocab)?;
                Some(layout.and_then(|layout| {
                    let plan = Plan {
                        name,
                        layout: &layout,
                        style,
                        seed,
                        shards,
                        samples,
                    };
                    for written in synth::make(self.dir, &[plan]) {
                        self.print_written(&written?);
                    }
                    Ok(())
                }))
            }
            ["shard", name, layout, samples, source, ref vocab @ ..] => {
                let samples = number::<u64>(samples).filter(|&samples| samples > 0)?;
                let layout = self.layout(name, layout, vocab)?;
                Some(layout.and_then(|layout| {
                    let data = read(self.dir, source)?;
                    let written = dataset::write(self.dir, name, &layout, samples, source, &data)?;
                    self.print_written(&written);
                    Ok(())
                }))
            }
            _ => None,
        }
    }

    fn store(&mut self, file: &str, data: &[u8]) -> Result<()> {
        write_file(self.dir, file, data)?;
        self.print_sum(data);
        Ok(())
    }

    fn layout(&self, name: &str, layout: &str, vocab: &[&str]) -> Option<Result<Layout>> {
        match (layout, vocab) {
            _ if !is_name(name) => None,
            ("jsonl", []) => Some(Ok(Layout::Jsonl)),
            ("tar", []) => Some(Ok(Layout::Tar)),
            ("tok", [file]) => Some(Vocabulary::load(self.dir, file).map(Layout::Tok)),
            _ => None,
        }
    }

    fn print_written(&mut self, written: &Written) {
        let Written {
            shards,
            samples,
            manifest,
        } = written;
        self.print(&format!(
            "{shards} {samples} {}",
            crc_hex(manifest.as_bytes())
        ));
    }

    fn looks(&mut self, words: &[&str], line: &str) -> Option<Result<()>> {
        match *words {
            ["encode", file, _, ..] => {
                let text =
                    String::from_utf8(unescape(&line["encode ".len() + file.len() + 1..])?).ok()?;
                Some(self.encode(file, &text))
            }
            ["decode", file, ..] => {
                let ids: Vec<u64> = words[2..]
                    .iter()
                    .map(|word| number(word))
                    .collect::<Option<_>>()?;
                Some(Vocabulary::load(self.dir, file).map(|vocabulary| {
                    self.print(&Value::from(vocabulary.decode(&ids)).to_json());
                }))
            }
            ["entries", file] => Some(self.entries(file)),
            ["samples", kind, file, vocab] => Some(self.samples(Kind::parse(kind)?, file, vocab)),
            ["manifest", file] => Some(self.manifest(file)),
            ["verify", file, vocab] => Some(self.verify(file, vocab)),
            ["config", file] if self.service.is_none() => Some(self.load_config(file)),
            ["order", dataset, epoch] => {
                let config = self.config.clone()?;
                let dataset =
                    number::<usize>(dataset).filter(|&dataset| dataset < config.manifests.len())?;
                let epoch = number(epoch)?;
                for lane in 0..config.settings.lanes() {
                    let shards = shard_order(&config, dataset, epoch, lane);
                    let shards: String = shards.iter().map(|shard| format!(" {shard}")).collect();
                    self.print(&format!("{lane}:{shards}"));
                }
                Some(Ok(()))
            }
            ["show", rank, first, count] => {
                let config = self.config.clone()?;
                let rank = number::<usize>(rank).filter(|&rank| rank < config.settings.ranks)?;
                Some(self.show(&config, rank, number(first)?, number(count)?))
            }
            _ => None,
        }
    }

    fn encode(&mut self, file: &str, text: &str) -> Result<()> {
        let mut tokens = Vec::new();
        Vocabulary::load(self.dir, file)?.encode(text, &mut tokens);
        let tokens: Vec<String> = tokens.iter().map(u16::to_string).collect();
        self.print(&tokens.join(" "));
        Ok(())
    }

    fn entries(&mut self, file: &str) -> Result<()> {
        let data = read(self.dir, file)?;
        for entry in tar::files(&data).map_err(|problem| shard_problem(file, problem))? {
            self.print(&format!(
                "{} {} {}",
                entry.data.len(),
                crc_hex(entry.data),
                entry.name
            ));
        }
        Ok(())
    }

    fn samples(&mut self, kind: Kind, file: &str, vocab: &str) -> Result<()> {
        let vocabulary = Vocabulary::load(self.dir, vocab)?;
        let data = read(self.dir, file)?;
        let mut list = List {
            vocabulary: &vocabulary,
            tokens: Vec::new(),
            out: String::new(),
        };
        samples::read(&data, kind, vocabulary.len(), &mut list)
            .map_err(|problem| shard_problem(file, problem))?;
        self.out.push_str(&list.out);
        Ok(())
    }

    fn manifest(&mut self, file: &str) -> Result<()> {
        let manifest = Manifest::load(self.dir, file)?;
        let Manifest {
            name,
            kind,
            shards,
            samples,
            ..
        } = &manifest;
        self.print(&format!(
            "{name} {} {} {samples}",
            kind.name(),
            shards.len()
        ));
        for shard in shards {
            self.print(&format!(
                "{} {} {} {}",
                shard.file, shard.bytes, shard.crc32, shard.samples
            ));
        }
        Ok(())
    }

    fn verify(&mut self, file: &str, vocab: &str) -> Result<()> {
        let manifest = Manifest::load(self.dir, file)?;
        let vocabulary = Vocabulary::load(self.dir, vocab)?;
        let mut good = 0;
        let mut buffer = Vec::new();
        for (i, shard) in manifest.shards.iter().enumerate() {
            let result = shelf::verify(&manifest, &vocabulary, i, &mut buffer);
            good += usize::from(result.is_ok());
            self.print(&format!("{} {}", shard.file, result.err().unwrap_or("ok")));
        }
        self.print(&format!(
            "{good} good, {} bad",
            manifest.shards.len() - good
        ));
        Ok(())
    }

    fn load_config(&mut self, file: &str) -> Result<()> {
        let config = Config::load(self.dir, file)?;
        let (datasets, lanes) = (config.manifests.len(), config.settings.lanes());
        self.print(&format!(
            "{} {datasets} {lanes} {}",
            config.fingerprint,
            config.vocabulary.len() + 2
        ));
        self.config = Some(Arc::new(config));
        Ok(())
    }

    fn show(&mut self, config: &Arc<Config>, rank: usize, first: u64, count: u64) -> Result<()> {
        let mut feed = Feed::start(config, rank, Position::start(config, rank));
        while feed.position().batch < first.saturating_add(count) {
            let Some(frame) = feed.next(|| Ok(())).expect("nothing to do before a wait")? else {
                self.print(&format!("end {}", feed.position().batch));
                break;
            };
            if feed.position().batch > first {
                self.print(&batch::line(&frame[frame::HEADER..]));
                batch::write_rows(&frame[frame::HEADER..], &mut self.out);
            }
        }
        Ok(())
    }

    fn talks(&mut self, words: &[&str], line: &str) -> Option<Result<()>> {
        match *words {
            ["serve"] if self.service.is_none() => {
                let service = Service::start(self.config.clone()?, "127.0.0.1:0");
                self.service = service.ok();
                Some(if self.service.is_some() {
                    Ok(())
                } else {
                    Err(fault("io", "127.0.0.1:0"))
                })
            }
            ["stop"] => {
                self.service.as_ref()?;
                self.stop();
                Some(Ok(()))
            }
            ["route", rank] => {
                let front = self.service.as_ref()?.front();
                let rank: u32 = number(rank)?;
                let Ok(mut client) = Client::connect(front) else {
                    return Some(Err(fault("io", front.to_string())));
                };
                client.send(frame::ROUTE, &rank.to_le_bytes());
                client.send(frame::BYE, &0u64.to_le_bytes());
                for _ in 0..2 {
                    self.print_answer(client.read());
                }
                Some(Ok(()))
            }
            ["join", name, rank, start] => {
                self.free_rank(name, rank)?;
                let start = match start {
                    "begin" | "committed" => format!("\"{start}\"").into_bytes(),
                    file => match read(self.dir, file) {
                        Ok(position) if std::str::from_utf8(&position).is_ok() => position,
                        Ok(_) => return Some(Err(fault("io", file))),
                        Err(fault) => return Some(Err(fault)),
                    },
                };
                Some(self.connect(name, rank).map(|()| {
                    let client = self.clients.get_mut(name).unwrap();
                    client.hello(name, rank.parse().unwrap(), &start);
                    let answer = client.read();
                    self.print_answer(answer);
                }))
            }
            ["open", name, rank] => {
                self.free_rank(name, rank)?;
                Some(self.connect(name, rank))
            }
            ["next", name, count, received] => {
                let (count, received) = (number::<u32>(count)?, number(received)?);
                self.clients.get_mut(name)?.next(count, received);
                // Even a request for nothing has an answer.
                for _ in 0..count.max(1) {
                    let answer = self.clients.get_mut(name)?.read();
                    let more = matches!(
                        answer,
                        Some(Frame {
                            kind: frame::BATCH,
                            ..
                        })
                    );
                    self.print_answer(answer);
                    if !more {
                        break;
                    }
                }
                Some(Ok(()))
            }
            ["position", name, batch, file] => {
                let batch: u64 = number(batch)?;
                let client = self.clients.get_mut(name)?;
                client.send(frame::POSITION, &batch.to_le_bytes());
                let answer = client.read();
                if let Some(Frame {
                    kind: frame::POSITION_IS,
                    payload,
                }) = &answer
                {
                    if let Err(fault) = write_file(self.dir, file, payload) {
                        return Some(Err(fault));
                    }
                }
                self.print_answer(answer);
                Some(Ok(()))
            }
            ["stats", name] => {
                let client = self.clients.get_mut(name)?;
                client.send(frame::STATS, b"");
                let answer = client.read();
                self.print_answer(answer);
                Some(Ok(()))
            }
            ["bye", name, received] => {
                let received: u64 = number(received)?;
                let client = self.clients.get_mut(name)?;
                client.send(frame::BYE, &received.to_le_bytes());
                let answer = client.read();
                if matches!(
                    answer,
                    Some(Frame {
                        kind: frame::GOODBYE,
                        ..
                    })
                ) {
                    self.clients.remove(name);
                }
                self.print_answer(answer);
                Some(Ok(()))
            }
            ["leave", name] => self.clients.remove(name).map(|_| Ok(())),
            ["raw", name, _, ..] => {
                let bytes = unescape(&line["raw ".len() + name.len() + 1..])?;
                self.clients.get_mut(name)?.send_raw(&bytes);
                Some(Ok(()))
            }
            ["frame", name, kind, _, ..] => {
                let bytes = unescape(&line["frame ".len() + name.len() + 1 + kind.len() + 1..])?;
                let kind = number(kind)?;
                self.clients.get_mut(name)?.send(kind, &bytes);
                Some(Ok(()))
            }
            ["read", name] => {
                let answer = self.clients.get_mut(name)?.read();
                self.print_answer(answer);
                Some(Ok(()))
            }
            _ => None,
        }
    }

    /// Whether a client of this name can connect to this rank.
    fn free_rank(&self, name: &str, rank: &str) -> Option<()> {
        self.service.as_ref()?;
        let rank: usize = number(rank)?;
        (rank < self.config.as_ref()?.settings.ranks
            && !name.is_empty()
            && !self.clients.contains_key(name))
        .then_some(())
    }

    fn connect(&mut self, name: &str, rank: &str) -> Result<()> {
        let address = self.service.as_ref().unwrap().rank(rank.parse().unwrap());
        let client = Client::connect(address).map_err(|_| fault("io", address.to_string()))?;
        self.clients.insert(name.to_string(), client);
        Ok(())
    }

    fn print_answer(&mut self, answer: Option<Frame>) {
        let Some(Frame { kind, payload }) = answer else {
            return self.print("closed");
        };
        let text = String::from_utf8_lossy(&payload);
        let named = |name: &str| format!("{name} {text}");
        let line = match kind {
            frame::BATCH => batch::line(&payload),
            frame::POSITION_IS => format!("position {}", crc_hex(&payload)),
            frame::WELCOME => named("welcome"),
            frame::END => named("end"),
            frame::STATS_ARE => named("stats"),
            frame::GOODBYE => named("bye"),
            frame::ADDRESS => format!(
                "address {}:<port>",
                text.rsplit_once(':').map_or("", |(host, _)| host)
            ),
            frame::ERROR => error_line(&payload).unwrap_or_else(|| named("error")),
            _ => named(&kind.to_string()),
        };
        self.print(&line);
    }

    fn stop(&mut self) {
        self.clients.clear();
        if let Some(service) = self.service.take() {
            service.stop();
        }
    }
}

/// Lists samples as text.
struct List<'a> {
    vocabulary: &'a Vocabulary,
    tokens: Vec<u16>,
    out: String,
}

impl Sink for List<'_> {
    fn text(&mut self, key: Key, prompt: Option<&str>, text: &str, _: &[u8]) {
        self.tokens.clear();
        let prompt = samples::encode(prompt, text, self.vocabulary, &mut self.tokens);
        writeln!(self.out, "{key} {prompt} {}", self.tokens.len()).unwrap();
    }

    fn tokens(&mut self, key: &str, prompt: usize, tokens: &[u16]) {
        writeln!(self.out, "{key} {prompt} {}", tokens.len()).unwrap();
    }
}

fn error_line(payload: &[u8]) -> Option<String> {
    let fields = json::parse_object(payload)?;
    let text = |field: &str| fields.get(field).and_then(Value::text);
    let end = if fields.get("fatal")?.flag()? {
        " (fatal)"
    } else {
        ""
    };
    Some(format!("error: {} {}{end}", text("code")?, text("detail")?))
}
