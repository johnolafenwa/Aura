//! Messages between a user, a model and tools, and how old ones are summed up.

use crate::text::{start_of, tokens, trim, Fnv};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
    Summary,
}

impl Role {
    pub fn word(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
            Role::Summary => "summary",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Message {
    pub role: Role,
    /// The name of a tool, else empty.
    pub name: String,
    pub text: String,
    pub ok: bool,
    pub cost: i64,
    /// How many messages a summary stands for.
    replaced: usize,
}

impl Message {
    pub fn new(role: Role, name: &str, text: String, ok: bool) -> Message {
        Message {
            role,
            name: name.to_string(),
            cost: 4 + tokens(&text),
            text,
            ok,
            replaced: 1,
        }
    }
}

pub fn cost(messages: &[Message]) -> i64 {
    messages.iter().map(|message| message.cost).sum()
}

pub fn fingerprint(messages: &[Message]) -> u64 {
    let mut hash = Fnv::new();
    for message in messages {
        for part in [message.role.word(), &message.name, &message.text] {
            hash.add(part.as_bytes());
            hash.add(b"\n");
        }
    }
    hash.finish()
}

/// What a compaction did, for its record.
pub struct Compaction {
    pub dropped: usize,
    pub before: i64,
    pub after: i64,
}

/// Puts a summary in the place of old messages when all cost more than `memory`.
pub fn compact(
    messages: &mut Vec<Message>,
    memory: i64,
    keep: usize,
    longest: usize,
) -> Option<Compaction> {
    let before = cost(messages);
    if before <= memory {
        return None;
    }
    let first = usize::from(messages.first().is_some_and(|m| m.role == Role::System));
    let mut end = messages.len().saturating_sub(keep);
    while end > first && messages[end].role == Role::Tool {
        end -= 1;
    }
    if end < first + 2 {
        return None;
    }
    let summary = summarize(&messages[first..end], longest);
    messages.splice(first..end, [summary]);
    Some(Compaction {
        dropped: end - first,
        before,
        after: cost(messages),
    })
}

/// The sentences of messages, without those that came before.
fn candidates(messages: &[Message]) -> Vec<&str> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut add =
        |sentence: &str| -> bool { !sentence.is_empty() && seen.insert(sentence.to_string()) };
    for message in messages {
        let is_summary = message.role == Role::Summary;
        for line in trim(&message.text)
            .split('\n')
            .skip(usize::from(is_summary))
        {
            let mut rest = if is_summary {
                line.strip_prefix("- ").unwrap_or(line)
            } else {
                line
            };
            while !rest.is_empty() {
                let end = if is_summary {
                    rest.len()
                } else {
                    rest.as_bytes()
                        .windows(2)
                        .position(|pair| matches!(pair, [b'.' | b'!' | b'?', b' ']))
                        .map_or(rest.len(), |at| at + 1)
                };
                let sentence = start_of(trim(&rest[..end]), 120);
                if add(sentence) {
                    found.push(sentence);
                }
                rest = &rest[end..];
            }
        }
    }
    found
}

/// The words of a sentence that count: of three letters and digits or more, in lower case.
fn words(sentence: &str) -> impl Iterator<Item = String> + '_ {
    sentence
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() >= 3)
        .map(str::to_ascii_lowercase)
}

fn summarize(messages: &[Message], longest: usize) -> Message {
    let candidates = candidates(messages);
    let mut counts: HashMap<String, usize> = HashMap::new();
    for word in candidates.iter().flat_map(|sentence| words(sentence)) {
        *counts.entry(word).or_default() += 1;
    }
    let mut scored: Vec<(usize, usize)> = candidates
        .iter()
        .enumerate()
        .map(|(index, sentence)| {
            let (mut sum, mut count) = (0, 0);
            for word in words(sentence) {
                sum += counts[&word];
                count += 1;
            }
            (1000 * sum / (count + 3), index)
        })
        .collect();
    scored.sort_by_key(|&(score, index)| (std::cmp::Reverse(score), index));
    scored.truncate(longest);
    let mut chosen: Vec<usize> = scored.into_iter().map(|(_, index)| index).collect();
    chosen.sort_unstable();

    let replaced = messages.iter().map(|message| message.replaced).sum();
    let mut text = format!("Summary of {replaced} messages:");
    for index in chosen {
        text.push_str("\n- ");
        text.push_str(candidates[index]);
    }
    let mut summary = Message::new(Role::Summary, "", text, true);
    summary.replaced = replaced;
    summary
}
