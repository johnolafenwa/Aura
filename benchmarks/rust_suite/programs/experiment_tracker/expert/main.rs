//! Keeps machine learning experiments in a directory, and answers questions about them.

mod ast;
mod benchmark;
mod bytes;
mod changes;
mod chart;
mod chunk;
mod compare;
mod error;
mod export;
mod expr;
mod import;
mod json;
mod lexer;
mod number;
mod parser;
mod points;
mod query;
mod random;
mod report;
mod segment;
mod series;
mod session;
mod simd;
mod statistics;
mod store;
mod sweep;
mod table;
mod tracker;
mod value;

use error::Result;
use session::Session;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn run(arguments: &[String]) -> Result<Vec<u8>> {
    match arguments {
        [mode, file, directory] if mode == "script" => {
            let script = fs::read(file)?;
            let mut session = Session::open(Path::new(directory))?;
            Ok(session.run(&script).into_bytes())
        }
        [runs, directory] => {
            let runs = runs.parse().unwrap_or(0);
            let line = benchmark::run(runs, Path::new(directory))?;
            Ok(format!("{line}\n").into_bytes())
        }
        _ => Ok(b"usage: experiment_tracker <runs> <dir> | script <file> <dir>\n".to_vec()),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (out, code) = match run(&arguments) {
        Ok(out) => (out, ExitCode::SUCCESS),
        Err(fault) => (format!("error: {fault}\n").into_bytes(), ExitCode::FAILURE),
    };
    match io::stdout().write_all(&out) {
        Ok(()) => code,
        Err(_) => ExitCode::FAILURE,
    }
}
