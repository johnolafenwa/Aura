//! Reads, converts, checks and compares model files in the formats safetensors and GGUF.

mod benchmark;
mod compare;
mod config;
mod convert;
mod drafts;
mod error;
mod files;
mod floats;
mod gguf;
mod inspect;
mod json;
mod kernels;
mod kinds;
mod layout;
mod make;
mod model;
mod open;
mod patterns;
mod rules;
mod safetensors;
mod seal;
mod session;
mod tokenizer;
mod tokens;

use session::Session;
use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: model_converter <layers> <width> <dir> | script <file> <dir>";

fn run(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let [first, second, folder] = arguments else {
        return Err(USAGE.into());
    };
    if first == "script" {
        let script = std::fs::read_to_string(second).map_err(|_| format!("io: {second}"))?;
        let mut out = io::BufWriter::new(io::stdout().lock());
        Session::new(folder).run(&script, &mut out)?;
        out.flush()?;
        return Ok(());
    }
    let (Ok(layers), Ok(width)) = (first.parse(), second.parse()) else {
        return Err(USAGE.into());
    };
    if !make::is_size(layers, width) {
        return Err("wrong size".into());
    }
    println!("{}", benchmark::run(layers, width, Path::new(folder))?);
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
