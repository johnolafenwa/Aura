//! Runs agent plans: tools, models and sub-plans under permissions and budgets, with a log that
//! can be replayed and resumed.
//!
//! `agent_runtime <jobs> <dir>` runs the benchmark, `agent_runtime script <file> <dir>` a script.

mod ast;
mod binder;
mod bytes;
mod calculator;
mod conversation;
mod engine;
mod evaluate;
mod expression_parser;
mod functions;
mod journal;
mod json;
mod lexer;
mod parser;
mod patch;
mod paths;
mod reply;
mod run;
mod schema;
mod session;
mod text;
mod toolbox;
mod value;
mod workload;
mod workspace;

use session::Session;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn run_file(file: &str, folder: &str) -> io::Result<()> {
    let source = std::fs::read_to_string(file)?;
    let mut session = Session::new(Path::new(folder))?;
    let result = session.run_script(&source);
    io::stdout().write_all(session.out.as_bytes())?;
    result
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["script", file, folder] => run_file(file, folder),
        [jobs, folder] if jobs.parse::<usize>().is_ok() => {
            let jobs = jobs.parse().unwrap_or_default();
            workload::run(jobs, Path::new(folder)).map(|line| println!("{line}"))
        }
        _ => {
            eprintln!("usage: agent_runtime <jobs> <dir> | agent_runtime script <file> <dir>");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            println!("error: io");
            ExitCode::FAILURE
        }
    }
}
