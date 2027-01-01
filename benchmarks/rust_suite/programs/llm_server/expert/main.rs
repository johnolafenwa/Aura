//! A language-model server on one CPU machine: a weight file and a tokenizer,
//! a small transformer with a paged cache, changing batches, and an HTTP API.

mod answer_text;
mod api;
mod benchmark;
mod client;
mod config;
mod engine;
mod fault;
mod http;
mod json;
mod learn;
mod matrix;
mod metrics;
mod model;
mod pool;
mod random;
mod sampler;
mod script;
mod server;
mod service;
mod simd;
mod tokenizer;
mod weights;
mod workload;

use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str =
    "usage: llm_server <requests> <dir>, script <file> <dir>, or serve <dir> <address>";
const MAX_REQUESTS: usize = 1_000_000;

fn serve(dir: &Path, address: &str) -> Result<(), Box<dyn Error>> {
    let address = address
        .parse()
        .map_err(|_| "the address is not like 127.0.0.1:8000")?;
    let server = server::Server::bind(address)?;
    let model = dir.join(benchmark::MODEL_FILE);
    let tokenizer = dir.join(benchmark::TOKENIZER_FILE);
    if !(model.exists() && tokenizer.exists()) {
        fs::write(model, benchmark::make_model_file())?;
        fs::write(tokenizer, benchmark::make_tokenizer_file())?;
    }
    println!("listening on {}", server.address()?);
    Ok(server.run(benchmark::load_service(dir)?)?)
}

fn run(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let output = match words[..] {
        ["script", file, dir] => script::Session::new(dir).run_script(&fs::read_to_string(file)?),
        ["serve", dir, address] => return serve(Path::new(dir), address),
        [requests, dir] => {
            let requests = requests
                .parse()
                .ok()
                .filter(|count| (1..=MAX_REQUESTS).contains(count));
            benchmark::run(requests.ok_or(USAGE)?, Path::new(dir))? + "\n"
        }
        _ => return Err(USAGE.into()),
    };
    io::stdout().write_all(output.as_bytes())?;
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
