//! A compiler for a small tensor language: it parses and checks a program,
//! lowers a function to a graph, differentiates and optimizes the graph,
//! plans its memory and runs it.
//!
//! Nodes are small and the passes work in place. A planned graph becomes a list of
//! instructions for vector loops.

mod benchmark;
mod builtins;
mod check;
mod elements;
mod fault;
mod gradient;
mod graph;
mod lexer;
mod lists;
mod lower;
mod machine;
mod numbers;
mod parser;
mod passes;
mod plan;
mod program;
mod session;
mod simd;
mod syntax;
mod text;
mod typed;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

enum Failure {
    Usage,
    Io,
}

impl From<io::Error> for Failure {
    fn from(_: io::Error) -> Self {
        Failure::Io
    }
}

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn count(text: &str, low: usize, high: usize) -> Result<usize, Failure> {
    text.parse()
        .ok()
        .filter(|n| (low..=high).contains(n))
        .ok_or(Failure::Usage)
}

fn run(arguments: &[String]) -> Result<(), Failure> {
    let output = match arguments {
        [command, file] if command == "script" => {
            session::Session::default().run_script(&std::fs::read_to_string(file)?)
        }
        [programs, steps, dir] => {
            let programs = count(programs, 0, 100_000)?;
            let steps = count(steps, 1, 100_000)?;
            benchmark::run(programs, steps, Path::new(dir))? + "\n"
        }
        _ => return Err(Failure::Usage),
    };
    io::stdout().write_all(output.as_bytes())?;
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let reason = match failure {
                Failure::Usage => "usage",
                Failure::Io => "io",
            };
            println!("error: {reason}");
            ExitCode::FAILURE
        }
    }
}
