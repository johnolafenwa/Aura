//! Scripts: one command on a line.

use crate::compare;
use crate::convert::{Conversion, Options};
use crate::error::{self, Result};
use crate::gguf::is_alignment;
use crate::inspect;
use crate::kinds::Kind;
use crate::make::{is_size, Recipe, LARGEST_SEED};
use crate::patterns::Pattern;
use crate::seal;
use crate::tokens::{Parsed, Tokens, Wrong};
use std::io::{self, Write};
use std::path::PathBuf;

enum Command {
    List {
        file: String,
        like: Vec<Pattern>,
    },
    Keys(String),
    Stats {
        file: String,
        like: Vec<Pattern>,
        against: Option<String>,
    },
    Diff {
        first: String,
        second: String,
        within: Option<f64>,
    },
    Check(String),
    Seal(String),
    Plan {
        input: String,
        target: String,
        options: Options,
    },
    Convert {
        input: String,
        target: String,
        options: Options,
    },
    Make(Recipe),
}

fn like(tokens: &mut Tokens) -> Parsed<Vec<Pattern>> {
    if tokens.accept("like") {
        tokens.list(|tokens| Pattern::parse(&tokens.text()?))
    } else {
        Ok(Vec::new())
    }
}

/// Puts the value of an option in its place, which must be free.
fn put<T>(place: &mut Option<T>, value: T) -> Parsed<()> {
    match place.replace(value) {
        Some(_) => Err(Wrong),
        None => Ok(()),
    }
}

fn shard(tokens: &mut Tokens) -> Parsed<u64> {
    match tokens.integer()? {
        0 => Err(Wrong),
        bytes => Ok(bytes),
    }
}

/// The names and the options of `plan` and `convert`.
fn conversion(tokens: &mut Tokens) -> Parsed<(String, String, Options)> {
    let input = tokens.text()?;
    tokens.expect("to")?;
    let target = tokens.text()?;
    let mut options = Options::default();
    while !tokens.is_empty() {
        match tokens.word()?.as_str() {
            "rules" => put(&mut options.rules, tokens.text()?)?,
            "config" => put(&mut options.config, tokens.text()?)?,
            "tokenizer" => put(&mut options.tokenizer, tokens.text()?)?,
            "pre" => put(&mut options.splitting, tokens.text()?)?,
            "arch" => put(&mut options.architecture, tokens.text()?)?,
            "name" => put(&mut options.name, tokens.text()?)?,
            "type" => put(&mut options.kind, tokens.kind()?)?,
            "shard" => put(&mut options.shard, shard(tokens)?)?,
            "align" => {
                let alignment = tokens.integer()?;
                if !is_alignment(alignment) {
                    return Err(Wrong);
                }
                put(&mut options.alignment, alignment)?;
            }
            _ => return Err(Wrong),
        }
    }
    Ok((input, target, options))
}

fn recipe(tokens: &mut Tokens) -> Parsed<Recipe> {
    let file = tokens.text()?;
    let mut named = |word| {
        tokens.expect(word)?;
        tokens.integer()
    };
    let (layers, width, seed) = (named("layers")?, named("width")?, named("seed")?);
    let kind = if tokens.accept("type") {
        tokens.kind()?
    } else {
        Kind::F32
    };
    let shard = if tokens.accept("shard") {
        Some(shard(tokens)?)
    } else {
        None
    };
    if !is_size(layers, width)
        || seed > LARGEST_SEED
        || !matches!(kind, Kind::F32 | Kind::F16 | Kind::BF16)
    {
        return Err(Wrong);
    }
    Ok(Recipe {
        file,
        layers,
        width,
        seed,
        kind,
        shard,
    })
}

impl Command {
    fn parse(line: &str) -> Parsed<Command> {
        let tokens = &mut Tokens::of(line)?;
        let command = match tokens.word()?.as_str() {
            "list" => Command::List {
                file: tokens.text()?,
                like: like(tokens)?,
            },
            "keys" => Command::Keys(tokens.text()?),
            "stats" => Command::Stats {
                file: tokens.text()?,
                like: like(tokens)?,
                against: if tokens.accept("against") {
                    Some(tokens.text()?)
                } else {
                    None
                },
            },
            "diff" => Command::Diff {
                first: tokens.text()?,
                second: tokens.text()?,
                within: if tokens.accept("within") {
                    let number = tokens.number()?;
                    let limit = number.parse().map_err(|_| Wrong)?;
                    if number.starts_with('-') || f64::is_infinite(limit) {
                        return Err(Wrong);
                    }
                    Some(limit)
                } else {
                    None
                },
            },
            "check" => Command::Check(tokens.text()?),
            "seal" => Command::Seal(tokens.text()?),
            verb @ ("plan" | "convert") => {
                let (input, target, options) = conversion(tokens)?;
                if verb == "plan" {
                    Command::Plan {
                        input,
                        target,
                        options,
                    }
                } else {
                    Command::Convert {
                        input,
                        target,
                        options,
                    }
                }
            }
            "make" => Command::Make(recipe(tokens)?),
            _ => return Err(Wrong),
        };
        tokens.end()?;
        Ok(command)
    }
}

/// Runs the commands of scripts in a folder.
pub struct Session {
    folder: PathBuf,
    /// The size of all model files that were written.
    pub written: u64,
}

impl Session {
    pub fn new(folder: impl Into<PathBuf>) -> Session {
        Session {
            folder: folder.into(),
            written: 0,
        }
    }

    /// Runs every command of a script, also after one that failed.
    pub fn run(&mut self, script: &str, out: &mut impl Write) -> io::Result<()> {
        for (number, line) in (1..).zip(script.split('\n')) {
            let line = line.trim_matches([' ', '\t', '\r']);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            writeln!(out, "> {line}")?;
            let result = Command::parse(line)
                .map_err(|Wrong| error::syntax(format!("line {number}")))
                .and_then(|command| self.execute(&command));
            match result {
                Ok(text) => out.write_all(text.as_bytes())?,
                Err(error) => writeln!(out, "{error}")?,
            }
        }
        Ok(())
    }

    fn execute(&mut self, command: &Command) -> Result<String> {
        let folder = &self.folder;
        let (text, written) = match command {
            Command::List { file, like } => return inspect::list(folder, file, like),
            Command::Keys(file) => return inspect::keys(folder, file),
            Command::Stats {
                file,
                like,
                against,
            } => return inspect::stats(folder, file, like, against.as_deref()),
            Command::Diff {
                first,
                second,
                within,
            } => return compare::diff(folder, first, second, *within),
            Command::Check(file) => return seal::check(folder, file),
            Command::Seal(file) => return seal::seal(folder, file),
            Command::Plan {
                input,
                target,
                options,
            } => return Ok(Conversion::plan(folder, input, target, options)?.report()),
            Command::Convert {
                input,
                target,
                options,
            } => Conversion::plan(folder, input, target, options)?.run(folder)?,
            Command::Make(recipe) => recipe.make(folder)?,
        };
        self.written += written;
        Ok(text)
    }
}
