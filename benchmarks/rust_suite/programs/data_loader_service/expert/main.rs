//! A service that feeds training jobs with shuffled, mixed, tokenized and packed batches over TCP.

mod batch;
mod benchmark;
mod client;
mod dataset;
mod fault;
mod feed;
mod frame;
mod hash;
mod json;
mod lane;
mod manifest;
mod mixer;
mod packer;
mod position;
mod queue;
mod rank;
mod samples;
mod script;
mod service;
mod settings;
mod shelf;
mod source;
mod stats;
mod synth;
mod tar;
mod vocabulary;

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use fault::{fault, Result};
use service::Service;
use settings::Config;

const USAGE: &str =
    "data_loader_service <batches> <dir> | script <file> <dir> | serve <dir> <config> <address>";

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let words: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    if let Err(fault) = run(&words) {
        println!("error: {fault}");
        std::process::exit(1);
    }
}

fn run(words: &[String]) -> Result<()> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words[..] {
        ["script", file, dir] => {
            check_dir(dir)?;
            script::run(file, Path::new(dir))
        }
        ["serve", dir, config, address] => {
            check_dir(dir)?;
            serve(Path::new(dir), config, address)
        }
        [batches, dir] => {
            let count =
                script::number::<u64>(batches).filter(|count| (1..=1_000_000).contains(count));
            let count = count.ok_or_else(|| fault("usage", USAGE))?;
            check_dir(dir)?;
            benchmark::run(count, Path::new(dir))
        }
        _ => Err(fault("usage", USAGE)),
    }
}

fn check_dir(dir: &str) -> Result<()> {
    if Path::new(dir).is_dir() {
        Ok(())
    } else {
        Err(fault("io", dir))
    }
}

fn serve(dir: &Path, config: &str, address: &str) -> Result<()> {
    let config = Arc::new(Config::load(dir, config)?);
    let service = Service::start(config, address).map_err(|_| fault("address", address))?;
    println!("listening on {}", service.front());
    std::io::stdout()
        .flush()
        .map_err(|_| fault("io", "standard output"))?;
    service.wait();
    Ok(())
}
