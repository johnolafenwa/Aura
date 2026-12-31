//! Reads CSV files into typed columns, stores them in a compressed columnar
//! file, and runs queries written in a small pipeline language.

mod aggregate;
mod ast;
mod benchmark;
mod bind;
mod bytes;
mod compress;
mod csv;
mod date;
mod encoding;
mod error;
mod exec;
mod expr;
mod groups;
mod lexer;
mod parser;
mod plan;
mod prune;
mod session;
mod storage;
mod value;
mod window;

use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: columnar_pipeline <rows> <dir>
       columnar_pipeline script <file> <dir>";

fn run(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let output = match arguments {
        [rows, dir] => benchmark::run(rows.parse()?, Path::new(dir))? + "\n",
        [command, file, dir] if command == "script" => {
            session::Session::new(dir).run_script(&std::fs::read_to_string(file)?)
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
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
