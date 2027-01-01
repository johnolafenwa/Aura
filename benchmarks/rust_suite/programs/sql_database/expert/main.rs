//! The SQL database of `SPEC.md`, written for speed.
//!
//! What differs from the ordinary version:
//!
//! - A statement's tokens, tree, plan and values live in one arena that is
//!   reset before the next statement. Values are `Copy` and text borrows from
//!   the statement, a page or the arena.
//! - Pages are contiguous, and only the columns a query uses are decoded.
//! - Inserts and updates reuse the place that the checks before them found.
//! - A commit gathers pages straight from memory, and opening maps the log.

mod ast;
mod benchmark;
mod btree;
mod check;
mod database;
mod error;
mod eval;
mod exec;
mod lexer;
mod page;
mod pager;
mod parser;
mod plan;
mod record;
mod schema;
mod script;
mod value;
mod wal;

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use error::Result;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["script", file, directory] => run_script(Path::new(file), Path::new(directory)),
        [orders, directory] => match orders.parse() {
            Ok(orders) if orders >= 1 => {
                benchmark::run(orders, Path::new(directory)).map(|line| println!("{line}"))
            }
            _ => return usage(),
        },
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: sql_database <n> <dir>\n       sql_database script <file> <dir>");
    ExitCode::FAILURE
}

fn run_script(file: &Path, directory: &Path) -> Result<()> {
    let text = std::fs::read_to_string(file)?;
    let mut stdout = std::io::stdout().lock();
    script::run(&text, directory, |output| Ok(stdout.write_all(output)?))
}
