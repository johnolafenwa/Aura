//! A feature store: it ingests events, computes features at every point in time where
//! they change, builds training sets, and serves the newest values.

mod ast;
mod benchmark;
mod binary;
mod calendar;
mod colfile;
mod column;
mod command;
mod csv;
mod drift;
mod encoding;
mod error;
mod evaluate;
mod events;
mod ingestion;
mod keys;
mod lexer;
mod lineage;
mod listing;
mod offline;
mod online;
mod parser;
mod registry;
mod rows;
mod service;
mod serving;
mod session;
mod sorting;
mod state;
mod store;
mod texts;
mod training;
mod typing;
mod value;
mod windows;

use session::Session;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str = "give <events> <dir>, or script <file> <dir>";

fn run_script(file: &str, directory: &str) -> Result<(), String> {
    let script = std::fs::read_to_string(file).map_err(|error| format!("{file}: {error}"))?;
    let mut session = Session::open(Path::new(directory));
    let mut stdout = BufWriter::new(std::io::stdout().lock());
    let mut out = Vec::new();
    for line in script.split('\n') {
        session.run_line(line, &mut out);
        stdout.write_all(&out).map_err(|error| error.to_string())?;
        out.clear();
    }
    stdout.flush().map_err(|error| error.to_string())
}

fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, file, directory] if command == "script" => run_script(file, directory),
        [size, directory] => {
            let size = size.parse().ok();
            let size = size
                .filter(|size| (1..=100_000_000).contains(size))
                .ok_or("the size is a number from 1 to 100000000")?;
            let line = benchmark::run(size, Path::new(directory))?;
            println!("{line}");
            Ok(())
        }
        _ => Err(USAGE.to_string()),
    }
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
