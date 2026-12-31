//! Trains small transformer language models: a corpus becomes shards of tokens, a model learns
//! from them with AdamW, and its checkpoints let a run go on to the same bits. The way back
//! through the model is written out by hand, and all arithmetic is in kernels for the processor.

mod benchmark;
mod checkpoint;
mod config;
mod corpus;
mod dataset;
mod error;
mod inspect;
mod json;
#[allow(clippy::needless_range_loop)]
mod kernels;
mod loader;
mod model;
mod network;
mod optimizer;
mod random;
mod run;
mod sampler;
mod script;
#[allow(clippy::needless_range_loop)]
mod simd;
mod tensors;

use std::error::Error;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: training_run <steps> <width> <dir> | script <file> <dir> | train <dir>";

/// A number between two others that is written with digits only.
fn argument(text: &str, low: usize, high: usize, step: usize) -> Result<usize, String> {
    let value = text.parse().ok();
    value
        .filter(|value: &usize| (low..=high).contains(value) && value.is_multiple_of(step))
        .ok_or_else(|| format!("{text} is no multiple of {step} from {low} to {high}"))
}

fn train(root: &Path) -> Result<(), Box<dyn Error>> {
    let config = config::Config::parse(&error::read(&root.join("config.toml"))?)?;
    let mut run = run::Run::open(root, config, root.join("run"))?;
    let mut out = io::stdout().lock();
    while !run.is_finished() {
        let done = run.step();
        for line in run.take_lines() {
            writeln!(out, "{line}")?;
        }
        out.flush()?;
        done?;
    }
    Ok(())
}

fn run(arguments: &[&str]) -> Result<(), Box<dyn Error>> {
    match arguments {
        ["script", file, dir] => {
            let text = error::read_text(Path::new(file))?;
            let mut out = BufWriter::new(io::stdout().lock());
            script::Script::new(Path::new(dir)).execute(&text, &mut out)?;
            out.flush()?;
        }
        ["train", dir] => train(Path::new(dir))?,
        [steps, width, dir] => {
            let (steps, width) = (
                argument(steps, 2, 100_000, 2)?,
                argument(width, 4, 1024, 4)?,
            );
            println!("{}", benchmark::run(steps, width, Path::new(dir))?);
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let text = error.to_string();
            println!(
                "{}{text}",
                if text.starts_with("error: ") {
                    ""
                } else {
                    "error: "
                }
            );
            ExitCode::FAILURE
        }
    }
}
