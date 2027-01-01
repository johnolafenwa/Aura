//! Makes a model, serves it, and lets eight clients talk to it at once.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::client::{self, Body, ModelAnswer};
use crate::config::Config;
use crate::engine::Settings;
use crate::fault::{Fault, Result};
use crate::learn;
use crate::model::Model;
use crate::random::Hash;
use crate::server::Server;
use crate::service::Service;
use crate::tokenizer::{self, Tokenizer};
use crate::weights::{self, WeightFile};
use crate::workload::{self, Item};

pub const MODEL_FILE: &str = "model.safetensors";
pub const TOKENIZER_FILE: &str = "tokenizer.tiktoken";
const RANKS: usize = 763;
const TOKENIZER_SEED: u64 = 101;
const MODEL_SEED: u64 = 103;
const REQUESTS_SEED: u64 = 137;
const CLIENTS: usize = 8;
const SETTINGS: Settings = Settings {
    pages: 48,
    batch: 8,
    tokens: 96,
    waiting: 64,
    user_waiting: 64,
};

pub fn make_tokenizer_file() -> Vec<u8> {
    tokenizer::to_file(&learn::learn(RANKS, TOKENIZER_SEED))
}

pub fn make_model_file() -> Vec<u8> {
    let config = Config {
        name: workload::MODEL.into(),
        vocab: 768,
        dim: 64,
        layers: 3,
        heads: 4,
        kv_heads: 2,
        hidden: 160,
        context: 512,
        rope_base: 10_000.0,
        norm_eps: 0.000_01,
    };
    weights::make(&config, MODEL_SEED).file
}

/// Reads the two files. They must fit together.
pub fn load(model: &Path, tokenizer: &Path) -> Result<(Arc<Model>, Arc<Tokenizer>)> {
    let model = Model::load(&WeightFile::parse(&fs::read(model)?)?)?;
    let tokenizer = Tokenizer::from_file(&fs::read(tokenizer)?)?;
    if model.config.vocab != tokenizer.vocab() {
        return Err(Fault::Vocab);
    }
    Ok((Arc::new(model), Arc::new(tokenizer)))
}

/// The service for the files in a directory.
pub fn load_service(dir: &Path) -> std::result::Result<Service, Box<dyn Error>> {
    let (model, tokenizer) = load(&dir.join(MODEL_FILE), &dir.join(TOKENIZER_FILE))?;
    let created = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    Ok(Service::new(model, tokenizer, SETTINGS, created)?)
}

/// What a client got for one request.
struct Got {
    status: u16,
    /// The answer of the model, or else the body.
    answer: std::result::Result<ModelAnswer, String>,
    time: Duration,
}

fn ask(address: SocketAddr, item: &Item) -> std::io::Result<Got> {
    let start = Instant::now();
    let response = client::send(address, item.method, item.path, &item.body)?;
    let time = start.elapsed();
    let answer = match &response.body {
        Body::Whole(body) if !item.answered || response.status != 200 => {
            Err(String::from_utf8_lossy(body).into_owned())
        }
        _ => Ok(response.model_answer()?),
    };
    Ok(Got {
        status: response.status,
        answer,
        time,
    })
}

/// Sends every request and gives the answers in their order.
fn run_clients(address: SocketAddr, items: &[Item], count: usize) -> std::io::Result<Vec<Got>> {
    let run = |client: usize| -> std::io::Result<Vec<Got>> {
        (client..count)
            .step_by(CLIENTS)
            .map(|number| ask(address, &items[workload::place(number)]))
            .collect()
    };
    let parts = thread::scope(|scope| {
        let run = &run;
        let clients: Vec<_> = (0..CLIENTS)
            .map(|client| scope.spawn(move || run(client)))
            .collect();
        let join =
            |client: thread::ScopedJoinHandle<_>| client.join().expect("a client does not panic");
        clients
            .into_iter()
            .map(join)
            .collect::<std::io::Result<Vec<_>>>()
    })?;
    let mut parts: Vec<_> = parts.into_iter().map(Vec::into_iter).collect();
    Ok((0..count)
        .filter_map(|number| parts[number % CLIENTS].next())
        .collect())
}

/// Checks that the server counted the answers that the clients got.
fn check_metrics(address: SocketAddr, results: &[Got]) -> std::result::Result<(), Box<dyn Error>> {
    let response = client::send(address, "GET", "/metrics", b"")?;
    let Body::Whole(page) = response.body else {
        return Err("the metrics are streamed".into());
    };
    let page = String::from_utf8(page)?;
    let mut want: BTreeMap<u16, usize> = BTreeMap::new();
    for got in results {
        *want.entry(got.status).or_default() += 1;
    }
    let want: Vec<String> = want
        .iter()
        .map(|(status, count)| format!("llm_requests_total{{code=\"{status}\"}} {count}"))
        .collect();
    let got: Vec<&str> = page
        .lines()
        .filter(|line| line.starts_with("llm_requests_total{"))
        .collect();
    if got != want {
        return Err(format!("the metrics say {got:?}, the clients say {want:?}").into());
    }
    Ok(())
}

fn check_repeats(items: &[Item], results: &[Got]) -> std::result::Result<(), Box<dyn Error>> {
    for (number, got) in results.iter().enumerate() {
        // The first request with the same content, and the one it may repeat.
        let mut first = workload::place(number);
        if first % 10 == 9 {
            first -= 5;
        }
        debug_assert_eq!(items[first].path, items[workload::place(number)].path);
        if (got.status, &got.answer) != (results[first].status, &results[first].answer) {
            return Err(format!("request {number} got another answer than request {first}").into());
        }
    }
    Ok(())
}

pub fn run(count: usize, dir: &Path) -> std::result::Result<String, Box<dyn Error>> {
    let files = [
        (TOKENIZER_FILE, make_tokenizer_file()),
        (MODEL_FILE, make_model_file()),
    ];
    let mut files_hash = Hash::new();
    for (name, bytes) in &files {
        fs::write(dir.join(name), bytes)?;
        files_hash.update(bytes);
    }
    let service = load_service(dir)?;
    let items = workload::make(count, TOKENIZER_SEED, REQUESTS_SEED);

    let start = Instant::now();
    let server = Server::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let address = server.address()?;
    let stopper = server.stopper();
    let (results, work) = thread::scope(|scope| {
        let serving = scope.spawn(move || server.run(service));
        let results = run_clients(address, &items, count);
        let work = start.elapsed();
        let checked = match &results {
            Ok(results) => check_metrics(address, results),
            Err(_) => Ok(()),
        };
        stopper.stop()?;
        serving.join().expect("the server does not panic")?;
        checked?;
        Ok::<_, Box<dyn Error>>((results?, work))
    })?;
    check_repeats(&items, &results)?;

    let (mut answered, mut errors, mut streamed) = (0, 0, 0);
    let (mut prompt_tokens, mut completion_tokens) = (0, 0);
    let mut checksum = Hash::new();
    for (number, got) in results.iter().enumerate() {
        let status = got.status;
        errors += usize::from(status != 200);
        let line = match &got.answer {
            Ok(answer) => {
                answered += 1;
                streamed += usize::from(items[workload::place(number)].stream);
                prompt_tokens += answer.prompt_tokens;
                completion_tokens += answer.completion_tokens;
                let ModelAnswer {
                    finish,
                    prompt_tokens,
                    completion_tokens,
                    text,
                } = answer;
                format!("{number} {status} {finish} {prompt_tokens} {completion_tokens} {text}\n")
            }
            Err(body) => format!("{number} {status} {body}\n"),
        };
        checksum.update(line.as_bytes());
    }

    let mut times: Vec<u128> = results.iter().map(|got| got.time.as_micros()).collect();
    times.sort_unstable();
    let at = |percent: usize| times[count * percent / 100];
    eprintln!(
        "latency_us p50={} p99={} max={}",
        at(50),
        at(99),
        times[count - 1]
    );
    eprintln!("work_s {:.6}", work.as_secs_f64());
    Ok(format!(
        "llm_server requests={count} answered={answered} errors={errors} streamed={streamed} \
         prompt_tokens={prompt_tokens} completion_tokens={completion_tokens} files={} checksum={}",
        files_hash.hex(),
        checksum.hex()
    ))
}
