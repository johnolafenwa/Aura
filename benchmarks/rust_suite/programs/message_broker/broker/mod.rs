use crate::EXPERT;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

mod client;
mod commands;
mod fast;
mod filters;
mod state;
pub use client::run;
use filters::{Expr, Pattern};
use state::*;

type Answer<T = String> = Result<T, &'static str>;

fn check(condition: bool, reason: &'static str) -> Answer<()> {
    if condition {
        Ok(())
    } else {
        Err(reason)
    }
}
fn syntax(condition: bool) -> Answer<()> {
    check(condition, "syntax")
}
fn number(text: &str) -> Answer<i64> {
    syntax(text.bytes().all(|c| c.is_ascii_digit()))?;
    let n = text.parse::<i64>().map_err(|_| "syntax")?;
    syntax(n <= 1_000_000_000)?;
    Ok(n)
}
fn bounded(text: &str, min: i64, max: i64) -> Answer<i64> {
    let n = number(text)?;
    syntax((min..=max).contains(&n))?;
    Ok(n)
}
fn positive(text: &str) -> Answer<i64> {
    bounded(text, 1, 1_000_000_000)
}
fn priority(text: &str) -> Answer<i64> {
    bounded(text, 0, 9)
}
fn name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}
fn name(text: &str) -> Answer<&str> {
    syntax((1..=64).contains(&text.len()) && text.bytes().all(name_byte))?;
    Ok(text)
}
fn topic(text: &str, pattern: bool) -> Answer<&str> {
    let mut n = 0;
    for part in text.split('.') {
        n += 1;
        if !pattern || !matches!(part, "#" | "*") {
            name(part)?;
        }
    }
    syntax(n <= 16)?;
    Ok(text)
}

fn list<I: IntoIterator<Item = String>>(values: I) -> String {
    let values: Vec<_> = values.into_iter().collect();
    if values.is_empty() {
        "-".into()
    } else {
        values.join(",")
    }
}
fn names<'a>(values: impl Iterator<Item = &'a String>) -> String {
    let mut values: Vec<_> = values.map(String::as_str).collect();
    values.sort_unstable();
    if values.is_empty() {
        "-".into()
    } else {
        values.join(",")
    }
}

#[derive(Clone)]
struct Record {
    command: String,
    expected: String,
}
#[derive(Default)]
struct Broker {
    state: State,
    history: Vec<Rc<Record>>,
    snapshots: HashMap<String, Vec<Rc<Record>>>,
    transaction: Option<usize>,
    checkpoints: fast::Checkpoints,
}

fn mutating(command: &str) -> bool {
    matches!(
        command,
        "QUEUE"
            | "CONFIG"
            | "REMOVE"
            | "PAUSE"
            | "RESUME"
            | "TICK"
            | "FILTER"
            | "UNFILTER"
            | "BIND"
            | "UNBIND"
            | "PUB"
            | "RULE"
            | "CLEAR"
            | "QUOTA"
            | "UNLIMIT"
            | "FORGET"
            | "REPLAY"
            | "FETCH"
            | "ACK"
            | "NACK"
            | "REJECT"
            | "EXTEND"
            | "ACKTO"
            | "DISCONNECT"
            | "RETRY"
            | "PRIORITY"
            | "CANCEL"
            | "PURGE"
            | "MOVE"
            | "COPY"
    )
}

impl Broker {
    fn rebuild(&mut self) -> Answer<()> {
        let mut state = State::default();
        for record in &self.history {
            let fields: Vec<_> = record.command.split_whitespace().collect();
            let actual = state.execute(&fields)?;
            check(actual == record.expected, "replay")?;
        }
        self.state = state;
        Ok(())
    }
    fn process(&mut self, line: &str, words: &[&str]) -> Answer {
        match words {
            ["BEGIN"] => {
                check(self.transaction.is_none(), "transaction")?;
                self.transaction = Some(self.history.len());
            }
            ["COMMIT"] => {
                self.transaction.take().ok_or("transaction")?;
            }
            ["ABORT"] => {
                self.history
                    .truncate(self.transaction.take().ok_or("transaction")?);
                self.rebuild()?;
            }
            ["SNAPS" | "RESTORE" | "SNAP" | "UNSNAP", ..] if self.transaction.is_some() => {
                return Err("transaction")
            }
            ["SNAPS"] => return Ok(format!("SNAPS {}", names(self.snapshots.keys()))),
            ["SNAP", s] => {
                check(!self.snapshots.contains_key(name(s)?), "exists")?;
                self.snapshots.insert((*s).into(), self.history.clone());
            }
            ["UNSNAP", s] => {
                self.snapshots.remove(name(s)?).ok_or("missing")?;
            }
            ["RESTORE", s] => {
                self.history = self.snapshots.get(name(s)?).ok_or("missing")?.clone();
                self.rebuild()?;
            }
            _ => {
                let response = self.state.execute(words)?;
                if mutating(words[0]) && !response.starts_with("DUP ") {
                    self.history.push(Rc::new(Record {
                        command: line.to_string(),
                        expected: response.clone(),
                    }));
                }
                return Ok(response);
            }
        }
        Ok("OK".into())
    }
    fn command(&mut self, line: &str) -> String {
        if EXPERT {
            return fast::parse(line, |words| {
                self.checkpoints.execute(&mut self.state, words)
            })
            .unwrap_or_else(|reason| format!("ERR {reason}"));
        }
        let words: Vec<_> = line.split_whitespace().collect();
        self.process(line, &words)
            .unwrap_or_else(|reason| format!("ERR {reason}"))
    }
}
