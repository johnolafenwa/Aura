//! Cleans a text corpus, learns a byte-pair vocabulary from it, saves and loads
//! it as a `tokenizer.json`, and encodes, decodes and rates text with it.

mod benchmark;
mod bytelevel;
mod cleaner;
mod corpus;
mod display;
mod encoder;
mod error;
mod files;
mod generator;
mod hash;
mod idfile;
mod json;
mod minhash;
mod normalize;
mod options;
mod pairmap;
mod parallel;
mod pretokenize;
mod quality;
mod scan;
mod script;
mod session;
mod specials;
mod texts;
mod tokfile;
mod tokload;
mod trainer;
mod vocabulary;
mod words;

use std::io::Write;

/// Many small buffers come and go in every step.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
use std::process::ExitCode;

/// Reads a whole number written in decimal digits only.
fn number(text: &str, low: usize, high: usize) -> Option<usize> {
    options::decimal(text)
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| (low..=high).contains(value))
}

/// Runs the program and gives what it prints and its exit status.
fn run(arguments: &[String]) -> (String, u8) {
    let failed = |code: &str, status| (format!("error: {code}\n"), status);
    match arguments {
        [command, file, dir] if command == "script" => match std::fs::read(file) {
            Ok(script) => (script::run(&script, dir), 0),
            Err(_) => failed("io", 1),
        },
        [documents, vocab, dir] => {
            let (Some(documents), Some(vocab)) = (
                number(documents, 1, 10_000_000),
                number(vocab, 258, trainer::MAX_VOCAB),
            ) else {
                return failed("usage", 2);
            };
            match benchmark::run(documents, vocab, dir) {
                Ok(line) => (line + "\n", 0),
                Err(error) => failed(error.code(), 1),
            }
        }
        _ => failed("usage", 2),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let (output, status) = run(&arguments);
    match std::io::stdout().write_all(output.as_bytes()) {
        Ok(()) => ExitCode::from(status),
        Err(_) => ExitCode::FAILURE,
    }
}
