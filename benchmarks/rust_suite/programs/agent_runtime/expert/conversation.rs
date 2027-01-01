//! Messages between a user, a model and tools, and how old ones are summed up.

use crate::bytes::tokens;
use crate::text::{start_of, trim, Fnv};
use crate::value::{into_text, write_int, Value};
use hashbrown::{HashMap, HashSet};
use memchr::memchr3_iter;
use std::ops::Range;
use std::rc::Rc;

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
    /// The name of a tool, else nothing.
    pub name: Option<Rc<str>>,
    pub text: Rc<str>,
    pub ok: bool,
    pub cost: i64,
    /// How many messages a summary stands for.
    replaced: usize,
}

impl Message {
    pub fn new(role: Role, text: Rc<str>) -> Message {
        Message {
            role,
            name: None,
            cost: 4 + tokens(&text),
            text,
            ok: true,
            replaced: 1,
        }
    }

    pub fn of_tool(name: Rc<str>, text: Rc<str>, ok: bool) -> Message {
        Message {
            name: Some(name),
            ok,
            ..Message::new(Role::Tool, text)
        }
    }

    pub fn name(&self) -> Value {
        match &self.name {
            Some(name) => Value::Text(Rc::clone(name)),
            None => Value::text(""),
        }
    }
}

pub fn cost(messages: &[Message]) -> i64 {
    messages.iter().map(|message| message.cost).sum()
}

pub fn fingerprint(messages: &[Message]) -> u64 {
    let mut hash = Fnv::new();
    for message in messages {
        let name = message.name.as_deref().unwrap_or_default();
        for part in [message.role.word(), name, &message.text] {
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
    for message in messages {
        let mut take = |part| {
            let sentence = start_of(trim(part), 120);
            if !sentence.is_empty() && seen.insert(sentence) {
                found.push(sentence);
            }
        };
        let text = trim(&message.text);
        if message.role == Role::Summary {
            for line in text.split('\n').skip(1) {
                take(line.strip_prefix("- ").unwrap_or(line));
            }
            continue;
        }
        for line in text.split('\n') {
            let bytes = line.as_bytes();
            let mut start = 0;
            for at in memchr3_iter(b'.', b'!', b'?', bytes) {
                if bytes.get(at + 1) == Some(&b' ') {
                    take(&line[start..=at]);
                    start = at + 1;
                }
            }
            take(&line[start..]);
        }
    }
    found
}

fn summarize(messages: &[Message], longest: usize) -> Message {
    let candidates = candidates(messages);
    // All sentences in lower case, one after the other. A word is a run of three letters and
    // digits or more.
    let mut lowered = Vec::with_capacity(candidates.iter().map(|c| c.len() + 1).sum());
    for sentence in &candidates {
        lowered.extend(sentence.bytes().map(|byte| byte.to_ascii_lowercase()));
        lowered.push(b' ');
    }
    let mut numbers: HashMap<&[u8], u32> = HashMap::new();
    let mut counts: Vec<usize> = Vec::with_capacity(256);
    let mut words: Vec<u32> = Vec::with_capacity(256);
    let mut spans: Vec<Range<usize>> = Vec::with_capacity(candidates.len());
    let mut at = 0;
    for sentence in &candidates {
        let first = words.len();
        let end = at + sentence.len();
        let mut start = at;
        for place in at..=end {
            if lowered[place].is_ascii_alphanumeric() {
                continue;
            }
            if place - start >= 3 {
                let next = counts.len() as u32;
                let number = *numbers.entry(&lowered[start..place]).or_insert(next);
                if number == next {
                    counts.push(0);
                }
                counts[number as usize] += 1;
                words.push(number);
            }
            start = place + 1;
        }
        spans.push(first..words.len());
        at = end + 1;
    }
    let mut scored: Vec<(usize, usize)> = spans
        .into_iter()
        .enumerate()
        .map(|(index, span)| {
            let count = span.len();
            let sum: usize = words[span].iter().map(|&word| counts[word as usize]).sum();
            (1000 * sum / (count + 3), index)
        })
        .collect();
    scored.sort_unstable_by_key(|&(score, index)| (std::cmp::Reverse(score), index));
    scored.truncate(longest);
    let mut chosen: Vec<usize> = scored.into_iter().map(|(_, index)| index).collect();
    chosen.sort_unstable();

    let replaced = messages.iter().map(|message| message.replaced).sum();
    let mut text = b"Summary of ".to_vec();
    write_int(replaced as i64, &mut text);
    text.extend_from_slice(b" messages:");
    for index in chosen {
        text.extend_from_slice(b"\n- ");
        text.extend_from_slice(candidates[index].as_bytes());
    }
    Message {
        replaced,
        ..Message::new(Role::Summary, Rc::from(into_text(text)))
    }
}
