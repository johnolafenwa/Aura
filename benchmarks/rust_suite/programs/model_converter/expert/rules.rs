//! The rules of a rule file, and their grammar.

use crate::error::{self, Result};
use crate::kinds::Kind;
use crate::model::{read_text, Value, ValueType};
use crate::patterns::{Pattern, Template};
use crate::tokens::{Parsed, Tokens, Wrong};
use std::path::Path;

/// The last axis that a rule can name.
const LAST_AXIS: u64 = 7;

/// A number in a rule, or the key of the config that has it.
#[derive(Debug, Clone)]
pub enum Amount {
    Number(u64),
    Config(String),
}

#[derive(Debug, Clone)]
pub enum Action {
    Rename {
        pattern: Pattern,
        to: Template,
    },
    Drop(Pattern),
    Keep(Vec<Pattern>),
    Transpose {
        pattern: Pattern,
        order: Option<Vec<usize>>,
    },
    Slice {
        pattern: Pattern,
        axis: usize,
        start: Amount,
        end: Amount,
    },
    Split {
        pattern: Pattern,
        axis: usize,
        parts: Vec<(Template, Option<Amount>)>,
    },
    Join {
        pattern: Pattern,
        others: Vec<Template>,
        axis: usize,
        into: Template,
    },
    Stack {
        pattern: Pattern,
        by: String,
        into: Template,
    },
    Unstack {
        pattern: Pattern,
        into: Template,
    },
    Rotary {
        pattern: Pattern,
        heads: Amount,
        undo: bool,
    },
    Type {
        pattern: Pattern,
        kind: Kind,
    },
    Set {
        key: String,
        value: Value,
    },
    Unset(String),
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub action: Action,
    /// Whether it may match nothing.
    pub maybe: bool,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct RuleFile {
    pub name: String,
    pub rules: Vec<Rule>,
}

impl RuleFile {
    pub fn read(folder: &Path, name: &str) -> Result<RuleFile> {
        let text = read_text(folder, name)?;
        let mut rules = Vec::new();
        for (line, text) in (1..).zip(text.split('\n')) {
            match parse_rule(text) {
                Ok(Some((action, maybe))) => rules.push(Rule {
                    action,
                    maybe,
                    line,
                }),
                Ok(None) => {}
                Err(Wrong) => return Err(error::syntax(format!("{name} line {line}"))),
            }
        }
        Ok(RuleFile {
            name: name.to_owned(),
            rules,
        })
    }
}

fn pattern(tokens: &mut Tokens) -> Parsed<Pattern> {
    Pattern::parse(&tokens.text()?)
}

fn template(tokens: &mut Tokens, pattern: &Pattern) -> Parsed<Template> {
    Template::parse(&tokens.text()?, |name| pattern.has_name(name))
}

fn axis(tokens: &mut Tokens) -> Parsed<usize> {
    tokens.expect("axis")?;
    match tokens.integer()? {
        axis @ 0..=LAST_AXIS => Ok(axis as usize),
        _ => Err(Wrong),
    }
}

fn amount(tokens: &mut Tokens) -> Parsed<Amount> {
    if tokens.accept("config") {
        tokens.text().map(Amount::Config)
    } else {
        tokens.integer().map(Amount::Number)
    }
}

/// An order holds each number from 0 to its length minus 1 once.
fn order(tokens: &mut Tokens) -> Parsed<Vec<usize>> {
    let order = tokens.list(Tokens::integer)?;
    let mut sorted = order.clone();
    sorted.sort_unstable();
    if sorted.into_iter().ne(0..order.len() as u64) {
        return Err(Wrong);
    }
    Ok(order.into_iter().map(|axis| axis as usize).collect())
}

fn value(tokens: &mut Tokens) -> Parsed<Value> {
    let value_type = ValueType::from_name(&tokens.word()?).ok_or(Wrong)?;
    match value_type {
        ValueType::Str => tokens.text().map(Value::text),
        ValueType::Bool if tokens.accept("true") => Ok(Value::bool(true)),
        ValueType::Bool if tokens.accept("false") => Ok(Value::bool(false)),
        ValueType::Bool | ValueType::F64 => Err(Wrong),
        ValueType::F32 => {
            let real: f64 = tokens.number()?.parse().map_err(|_| Wrong)?;
            if real.is_infinite() {
                return Err(Wrong);
            }
            Ok(Value::f32(real))
        }
        integer => {
            let number: i64 = tokens.number()?.parse().map_err(|_| Wrong)?;
            let (smallest, largest) = integer.limits().ok_or(Wrong)?;
            if !(smallest..=largest).contains(&number) {
                return Err(Wrong);
            }
            Ok(Value::integer(integer, number))
        }
    }
}

/// The rule of a line, and whether it starts with `maybe`.
fn parse_rule(line: &str) -> Parsed<Option<(Action, bool)>> {
    let tokens = &mut Tokens::of(line)?;
    if tokens.is_empty() {
        return Ok(None);
    }
    let maybe = tokens.accept("maybe");
    let action = parse_action(tokens)?;
    tokens.end()?;
    Ok(Some((action, maybe)))
}

fn parse_action(tokens: &mut Tokens) -> Parsed<Action> {
    let verb = tokens.word()?;
    match verb.as_str() {
        "set" => {
            return Ok(Action::Set {
                key: tokens.text()?,
                value: value(tokens)?,
            });
        }
        "unset" => return tokens.text().map(Action::Unset),
        "keep" => return tokens.list(pattern).map(Action::Keep),
        _ => {}
    }
    let pattern = pattern(tokens)?;
    Ok(match verb.as_str() {
        "rename" => {
            tokens.expect("to")?;
            let to = template(tokens, &pattern)?;
            Action::Rename { pattern, to }
        }
        "drop" => Action::Drop(pattern),
        "transpose" => {
            let order = if tokens.accept("order") {
                Some(order(tokens)?)
            } else {
                None
            };
            Action::Transpose { pattern, order }
        }
        "slice" => {
            let axis = axis(tokens)?;
            tokens.expect("from")?;
            let start = amount(tokens)?;
            tokens.expect("to")?;
            let end = amount(tokens)?;
            Action::Slice {
                pattern,
                axis,
                start,
                end,
            }
        }
        "split" => {
            let axis = axis(tokens)?;
            tokens.expect("into")?;
            let parts = tokens.list(|tokens| {
                let name = template(tokens, &pattern)?;
                let size = if tokens.accept("size") {
                    Some(amount(tokens)?)
                } else {
                    None
                };
                Ok((name, size))
            })?;
            let sizes = parts.iter().filter(|(_, size)| size.is_some()).count();
            if sizes != 0 && sizes != parts.len() {
                return Err(Wrong);
            }
            Action::Split {
                pattern,
                axis,
                parts,
            }
        }
        "join" => {
            if !tokens.comma() {
                return Err(Wrong);
            }
            let others = tokens.list(|tokens| template(tokens, &pattern))?;
            let axis = axis(tokens)?;
            tokens.expect("into")?;
            let into = template(tokens, &pattern)?;
            Action::Join {
                pattern,
                others,
                axis,
                into,
            }
        }
        "stack" => {
            tokens.expect("by")?;
            let by = tokens.word()?;
            if !pattern.has_name(&by) {
                return Err(Wrong);
            }
            tokens.expect("into")?;
            let known = |name: &str| name != by && pattern.has_name(name);
            let into = Template::parse(&tokens.text()?, known)?;
            Action::Stack { pattern, by, into }
        }
        "unstack" => {
            if pattern.has_name("index") {
                return Err(Wrong);
            }
            tokens.expect("into")?;
            let known = |name: &str| name == "index" || pattern.has_name(name);
            let into = Template::parse(&tokens.text()?, known)?;
            Action::Unstack { pattern, into }
        }
        "rotary" => {
            tokens.expect("heads")?;
            let heads = amount(tokens)?;
            let undo = tokens.accept("undo");
            Action::Rotary {
                pattern,
                heads,
                undo,
            }
        }
        "type" => Action::Type {
            pattern,
            kind: tokens.kind()?,
        },
        _ => return Err(Wrong),
    })
}
