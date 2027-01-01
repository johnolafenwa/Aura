//! Reads CSV files into typed columns, stores them in a compressed columnar
//! file, and runs queries written in a small pipeline language.

mod aggregate;
mod ast;
mod benchmark;
mod bind;
mod bytes;
mod compress;
mod csv;
mod csv_batch;
mod date;
mod encoding;
mod error;
mod eval;
mod exec;
mod expr;
mod format;
mod hash;
mod keys;
mod lexer;
mod parser;
mod plan;
mod prune;
mod session;
mod simd;
mod sort;
mod storage;
mod value;
mod window;

use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

/// Large columns come and go with every statement, and this allocator keeps
/// their pages.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str = "usage: columnar_pipeline <rows> <dir>
       columnar_pipeline script <file> <dir>";

fn run(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let output = match arguments {
        [rows, dir] => (benchmark::run(rows.parse()?, Path::new(dir))? + "\n").into_bytes(),
        [command, file, dir] if command == "script" => {
            session::Session::new(dir).run_script(&std::fs::read_to_string(file)?)
        }
        _ => return Err(USAGE.into()),
    };
    io::stdout().write_all(&output)?;
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
