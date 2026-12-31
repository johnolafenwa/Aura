//! A vector database in one directory: collections of points, exact and
//! approximate search with filters, a small query language, a write-ahead log
//! and snapshots.

mod benchmark;
mod bytes;
mod collection;
mod column;
mod error;
mod filter;
mod hnsw;
mod ivf;
mod journal;
mod lexer;
mod mask;
mod math;
mod operation;
mod parser;
mod points;
mod quantizer;
mod rows;
mod search;
mod session;
mod simd;
mod snapshot;
mod store;
mod syntax;
mod value;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str = "usage: vector_database <points> <dims> <queries> <dir>
       vector_database script <file> <dir>";

fn run(arguments: &[String]) -> Result<Vec<u8>, String> {
    match arguments {
        [command, file, dir] if command == "script" => {
            let script = std::fs::read(file).map_err(|error| format!("{file}: {error}"))?;
            let mut session = session::Session::open(Path::new(dir)).map_err(|f| f.to_string())?;
            Ok(session.run(&script))
        }
        [points, dims, queries, dir] => {
            let sizes = benchmark::Sizes::parse(points, dims, queries)?;
            let line = benchmark::run(sizes, Path::new(dir)).map_err(|f| f.to_string())?;
            Ok(format!("{line}\n").into_bytes())
        }
        _ => Err(USAGE.to_string()),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (output, status) = match run(&arguments) {
        Ok(output) => (output, ExitCode::SUCCESS),
        Err(message) => (
            format!("error: {message}\n").into_bytes(),
            ExitCode::FAILURE,
        ),
    };
    if io::stdout().write_all(&output).is_err() {
        return ExitCode::FAILURE;
    }
    status
}
