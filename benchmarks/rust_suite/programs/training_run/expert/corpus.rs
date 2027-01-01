//! Making a corpus, reading one, and the vocabulary of its characters.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use crate::error::{read, Error, Result};
use crate::json::{quote, Json};
use crate::random::Rng;

const WORDS: usize = 120;
const STARTS: [&str; 16] = [
    "b", "c", "d", "f", "g", "h", "k", "l", "m", "n", "p", "r", "s", "t", "v", "w",
];
const MIDDLES: [&str; 6] = ["a", "e", "i", "o", "u", "é"];
const ENDS: [&str; 6] = ["", "n", "r", "s", "l", "th"];

/// The lines of a corpus of made-up sentences.
pub fn make(documents: usize, seed: u64) -> String {
    let mut rng = Rng::stream(seed, 1, 0);
    let mut words = Vec::new();
    for _ in 0..WORDS {
        let mut word = String::new();
        for _ in 0..rng.below(2) + 1 {
            let r = rng.next() as usize;
            word += STARTS[r % 16];
            word += MIDDLES[r / 16 % 6];
        }
        word += ENDS[rng.below(6)];
        words.push(word);
    }
    let followers: Vec<[usize; 4]> = (0..WORDS)
        .map(|_| std::array::from_fn(|_| rng.below(WORDS)))
        .collect();
    let mut text = String::new();
    for _ in 0..documents {
        text += "{\"text\":\"";
        for i in 0..rng.below(5) + 2 {
            if i > 0 {
                text.push(' ');
            }
            add_sentence(&mut text, &words, &followers, &mut rng);
        }
        text += "\"}\n";
    }
    text
}

fn add_sentence(text: &mut String, words: &[String], followers: &[[usize; 4]], rng: &mut Rng) {
    let size = rng.below(6) + 3;
    let mut word = rng.below(WORDS);
    // Every word starts with one of STARTS, which are ASCII letters.
    text.push(words[word].as_bytes()[0].to_ascii_uppercase().into());
    text.push_str(&words[word][1..]);
    for _ in 1..size {
        let r = rng.next() as usize;
        word = if r % 5 < 4 {
            followers[word][r / 5 % 4]
        } else {
            r / 5 % WORDS
        };
        text.push(' ');
        text.push_str(&words[word]);
    }
    text.push(match rng.below(8) {
        0 => '?',
        1 => '!',
        _ => '.',
    });
}

/// The documents of a corpus file.
pub fn read_documents(path: &Path) -> Result<Vec<String>> {
    let data = read(path)?;
    let text = std::str::from_utf8(&data).map_err(|_| Error::new("corpus", "line 0"))?;
    let mut documents = Vec::new();
    for (number, line) in text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let document = Json::parse(line)
            .and_then(|value| Some(value.as_object()?.get("text")?.as_text()?.to_string()));
        documents
            .push(document.ok_or_else(|| Error::new("corpus", format!("line {}", number + 1)))?);
    }
    if documents.is_empty() {
        return Err(Error::new("corpus", "empty"));
    }
    Ok(documents)
}

/// Characters and their tokens. The token `end` follows the last character.
#[derive(Debug)]
pub struct Vocabulary {
    characters: Vec<char>,
    tokens: HashMap<char, u16>,
}

impl Vocabulary {
    pub const LARGEST: usize = 65535;

    /// `characters` must be ascending, and fewer than `LARGEST`.
    pub fn new(characters: Vec<char>) -> Self {
        let tokens = characters
            .iter()
            .enumerate()
            .map(|(i, &c)| (c, i as u16))
            .collect();
        Vocabulary { characters, tokens }
    }

    pub fn of_documents(documents: &[String]) -> Result<Self> {
        let characters: BTreeSet<char> = documents
            .iter()
            .flat_map(|document| document.chars())
            .collect();
        if characters.len() + 1 > Self::LARGEST {
            return Err(Error::new("corpus", "vocabulary"));
        }
        Ok(Vocabulary::new(characters.into_iter().collect()))
    }

    /// The vocabulary of `vocabulary.json`, if that has the right form and size.
    pub fn from_json(data: &[u8], size: usize) -> Option<Self> {
        let value = Json::parse(std::str::from_utf8(data).ok()?)?;
        let fields = value.as_object().filter(|fields| fields.len() == 1)?;
        let mut characters = Vec::new();
        for item in fields.get("characters")?.as_list()? {
            let mut text = item.as_text()?.chars();
            characters.push(text.next()?);
            if text.next().is_some() {
                return None;
            }
        }
        let is_good = characters.len() + 1 == size && characters.is_sorted_by(|a, b| a < b);
        is_good.then(|| Vocabulary::new(characters))
    }

    pub fn to_json(&self) -> String {
        let items: Vec<String> = self
            .characters
            .iter()
            .map(|c| quote(&c.to_string()))
            .collect();
        format!("{{\"characters\":[{}]}}", items.join(","))
    }

    /// The number of tokens, with `end`.
    pub fn size(&self) -> usize {
        self.characters.len() + 1
    }

    pub fn end(&self) -> u16 {
        self.characters.len() as u16
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u16>> {
        let token = |c| self.tokens.get(&c).copied();
        text.chars()
            .map(|c| {
                token(c).ok_or_else(|| Error::new("character", format!("U+{:04X}", u32::from(c))))
            })
            .collect()
    }

    /// The text of tokens, which must not be `end`.
    pub fn decode(&self, tokens: &[u16]) -> String {
        tokens
            .iter()
            .map(|&token| self.characters[usize::from(token)])
            .collect()
    }
}
