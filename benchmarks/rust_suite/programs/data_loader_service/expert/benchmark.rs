//! The benchmark: makes datasets, serves them to clients and checks what they get.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::batch::batch_number;
use crate::client::Client;
use crate::dataset::{write_file, Layout};
use crate::fault::{fault, Result};
use crate::frame::{self, Frame};
use crate::hash::Fnv;
use crate::json::{self, object, Object, Value};
use crate::service::Service;
use crate::settings::Config;
use crate::stats::fill;
use crate::synth::{self, Plan, Style};
use crate::vocabulary::Vocabulary;

const AHEAD: usize = 4;
const VOCABULARY: &str = "vocab.txt";

/// What a client got.
#[derive(Default)]
struct Taken {
    batches: Vec<Vec<u8>>,
    position: Vec<u8>,
    stats: Vec<u8>,
    waits: Vec<Duration>,
}

/// Sums over the ranks.
#[derive(Default)]
struct Totals {
    batches: u64,
    rows: u64,
    samples: u64,
    tokens: u64,
    padding: u64,
    places: u64,
}

pub fn run(count: u64, dir: &Path) -> Result<()> {
    let files = make_files(count, dir)?;
    let mut totals = Totals::default();
    let mut waits = Vec::new();
    let mut time = Duration::ZERO;
    // The hash of what the clients of one service got is made while the next service runs.
    let checksum = std::thread::scope(|scope| {
        let (sender, receiver) = channel::<Taken>();
        let hasher = scope.spawn(move || {
            let mut checksum = Fnv::new();
            for taken in receiver {
                for payload in &taken.batches {
                    checksum.update(payload);
                }
                checksum.update(&taken.position);
                checksum.update(&taken.stats);
            }
            checksum
        });
        for (file, batches) in [("packed.json", count), ("split.json", count.div_ceil(4))] {
            let start = Instant::now();
            let config = Arc::new(Config::load(dir, file)?);
            let sequence = config.settings.sequence as u64;
            let ranks = config.settings.ranks;
            let service = Service::start(config, "127.0.0.1:0")
                .map_err(|_| fault("address", "127.0.0.1:0"))?;
            let front = service.front();
            let taken: Vec<Result<Taken>> = std::thread::scope(|scope| {
                let clients: Vec<_> = (0..ranks)
                    .map(|rank| scope.spawn(move || take(front, rank, batches as usize)))
                    .collect();
                clients
                    .into_iter()
                    .map(|client| client.join().expect("a client does not panic"))
                    .collect()
            });
            service.stop();
            time += start.elapsed();
            for taken in taken {
                let mut taken = taken?;
                totals.add(&taken.stats, sequence)?;
                waits.append(&mut taken.waits);
                sender.send(taken).expect("the hash goes on until the end");
            }
        }
        drop(sender);
        Ok(hasher.join().expect("a hash does not panic"))
    })?;
    let Totals {
        batches,
        rows,
        samples,
        tokens,
        padding,
        places,
    } = totals;
    println!(
        "data_loader_service batches={batches} rows={rows} samples={samples} tokens={tokens} padding={padding} fill={} files={} checksum={}",
        fill(padding, places),
        files.hex(),
        checksum.hex(),
    );
    waits.sort_unstable();
    let wait = |place: usize| waits[place].as_micros();
    eprintln!(
        "latency_us p50={} p99={} max={}",
        wait(waits.len() * 50 / 100),
        wait(waits.len() * 99 / 100),
        wait(waits.len() - 1)
    );
    eprintln!("work_s {:.6}", time.as_secs_f64());
    Ok(())
}

/// Makes the datasets and configurations, and gives the hash of the small files.
fn make_files(count: u64, dir: &Path) -> Result<Fnv> {
    let mut hash = Fnv::new();
    let (vocabulary, _) = synth::vocabulary(4242, 1200);
    write_file(dir, VOCABULARY, &vocabulary)?;
    hash.update(&vocabulary);
    let size = 10 + count / 2;
    let tokens = Layout::Tok(Vocabulary::load(dir, VOCABULARY)?);
    let plan = |name, layout, style, seed, shards, samples| Plan {
        name,
        layout,
        style,
        seed,
        shards,
        samples,
    };
    let plans = [
        plan("books", &Layout::Jsonl, Style::Prose, 11, 12, size),
        plan("chat", &Layout::Jsonl, Style::Chat, 12, 8, 2 * size),
        plan("code", &tokens, Style::Code, 13, 8, size),
        plan("wiki", &Layout::Tar, Style::Prose, 14, 6, size),
    ];
    for written in synth::make(dir, &plans) {
        hash.update(written?.manifest.as_bytes());
    }
    let damaged = "code-00003.tar";
    let mut data = std::fs::read(dir.join(damaged)).map_err(|_| fault("io", damaged))?;
    data[600] ^= 16;
    write_file(dir, damaged, &data)?;

    let Value::Object(packed) = packed_config() else {
        unreachable!("a configuration is an object")
    };
    let mut split = packed.clone();
    split.remove("open_rows");
    for (field, value) in [
        ("batch", Value::Whole(4)),
        ("mixing", "even".into()),
        ("packing", "split".into()),
        ("seed", Value::Whole(2025)),
        ("sequence", Value::Whole(512)),
    ] {
        split.insert(field.to_string(), value);
    }
    for (file, fields) in [("packed.json", packed), ("split.json", split)] {
        let text = Value::Object(fields).to_json();
        write_file(dir, file, text.as_bytes())?;
        hash.update(text.as_bytes());
    }
    Ok(hash)
}

fn packed_config() -> Value {
    let whole = Value::Whole;
    let datasets = vec![
        object([("manifest", "books.json".into()), ("weight", whole(4))]),
        object([
            ("epochs", whole(2)),
            ("manifest", "chat.json".into()),
            ("weight", whole(3)),
        ]),
        object([
            ("manifest", "code.json".into()),
            ("max_tokens", whole(200)),
            ("weight", whole(2)),
        ]),
        object([
            ("manifest", "wiki.json".into()),
            ("min_tokens", whole(20)),
            ("weight", whole(1)),
        ]),
    ];
    object([
        ("batch", whole(8)),
        ("buffer", whole(128)),
        ("damaged", "skip".into()),
        ("datasets", datasets.into()),
        ("open_rows", whole(4)),
        ("packing", "fit".into()),
        ("ranks", whole(2)),
        ("seed", whole(2024)),
        ("sequence", whole(256)),
        ("vocab", VOCABULARY.into()),
        ("workers", whole(2)),
    ])
}

/// Everything one client does, from its first batch to its last.
fn take(front: SocketAddr, rank: usize, count: usize) -> Result<Taken> {
    let address = route(front, rank)?;
    let mut taken = Taken::default();
    let half = count / 2;

    let (mut client, first) = join(address, rank, b"\"begin\"")?;
    taken.receive(&mut client, first, half + 1, true)?;
    client.send(frame::POSITION, &(half as u64).to_le_bytes());
    taken.position = expect(&mut client, frame::POSITION_IS)?;
    drop(client);

    let (mut client, first) = join(address, rank, b"\"committed\"")?;
    taken.receive(&mut client, first, count, true)?;
    client.send(frame::STATS, b"");
    taken.stats = expect(&mut client, frame::STATS_ARE)?;
    say_bye(&mut client, count)?;

    let (mut client, first) = join(address, rank, &taken.position)?;
    let end = (first + count / 8 + 1).min(count);
    taken.receive(&mut client, first, end, false)?;
    say_bye(&mut client, end)?;
    Ok(taken)
}

fn wrong(what: &str) -> crate::fault::Fault {
    fault("benchmark", what)
}

fn expect(client: &mut Client, kind: u8) -> Result<Vec<u8>> {
    match client.read() {
        Some(Frame {
            kind: found,
            payload,
        }) if found == kind => Ok(payload),
        _ => Err(wrong("answer")),
    }
}

fn route(front: SocketAddr, rank: usize) -> Result<SocketAddr> {
    let mut client = Client::connect(front).map_err(|_| wrong("connection"))?;
    client.send(frame::ROUTE, &(rank as u32).to_le_bytes());
    let address = expect(&mut client, frame::ADDRESS)?;
    say_bye(&mut client, 0)?;
    std::str::from_utf8(&address)
        .ok()
        .and_then(|address| address.parse().ok())
        .ok_or_else(|| wrong("address"))
}

/// Joins a rank, and gives the number of its first batch.
fn join(address: SocketAddr, rank: usize, start: &[u8]) -> Result<(Client, usize)> {
    let mut client = Client::connect(address).map_err(|_| wrong("connection"))?;
    client.hello("benchmark", rank, start);
    let fields = json::parse_object(&expect(&mut client, frame::WELCOME)?)
        .ok_or_else(|| wrong("welcome"))?;
    Ok((client, count(&fields, "batch")? as usize))
}

fn say_bye(client: &mut Client, received: usize) -> Result<()> {
    client.send(frame::BYE, &(received as u64).to_le_bytes());
    expect(client, frame::GOODBYE).map(drop)
}

fn count(fields: &Object, field: &str) -> Result<u64> {
    let number = fields.get(field).and_then(Value::whole);
    number
        .and_then(|number| u64::try_from(number).ok())
        .ok_or_else(|| wrong(field))
}

impl Taken {
    /// Takes the batches from `first` up to `end`. Those it had before must be the same.
    fn receive(
        &mut self,
        client: &mut Client,
        first: usize,
        end: usize,
        timed: bool,
    ) -> Result<()> {
        let mut asked = (first + AHEAD).min(end);
        if asked > first {
            client.queue(
                frame::NEXT,
                &frame::next_payload((asked - first) as u32, first as u64),
            );
        }
        for number in first..end {
            let start = Instant::now();
            let payload = expect(client, frame::BATCH)?;
            if timed {
                self.waits.push(start.elapsed());
            }
            if asked < end {
                client.queue(frame::NEXT, &frame::next_payload(1, number as u64 + 1));
                asked += 1;
            }
            if batch_number(&payload) != number as u64 {
                return Err(wrong("batch number"));
            }
            match self.batches.get(number) {
                Some(known) if *known != payload => return Err(wrong("batch")),
                Some(_) => {}
                None => self.batches.push(payload),
            }
        }
        Ok(())
    }
}

impl Totals {
    fn add(&mut self, stats: &[u8], sequence: u64) -> Result<()> {
        let fields = json::parse_object(stats).ok_or_else(|| wrong("statistics"))?;
        self.batches += count(&fields, "batches")?;
        self.rows += count(&fields, "rows")?;
        self.places += count(&fields, "rows")? * sequence;
        self.padding += count(&fields, "padding")?;
        for dataset in fields
            .get("datasets")
            .and_then(Value::list)
            .ok_or_else(|| wrong("datasets"))?
        {
            let dataset = dataset.object().ok_or_else(|| wrong("datasets"))?;
            self.samples += count(dataset, "samples")?;
            self.tokens += count(dataset, "tokens")?;
        }
        Ok(())
    }
}
