//! Made-up text, vocabularies and datasets.

use std::collections::HashSet;

use crate::hash::Rng;
use crate::json::{object, Value};
use crate::vocabulary::to_base64;

const ONSETS: [&str; 16] = [
    "b", "c", "d", "f", "g", "l", "m", "n", "p", "r", "s", "t", "v", "w", "st", "tr",
];
const VOWELS: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "é", "ou"];
const CODAS: [&str; 8] = ["", "n", "r", "s", "l", "ng", "t", "m"];
const MARKS: [&str; 4] = [".", "?", "!", "..."];
const LEXICON_SEED: u64 = 4242;
const LEXICON_WORDS: usize = 600;

#[derive(Clone, Copy)]
pub enum Style {
    Prose,
    Chat,
    Code,
}

impl Style {
    pub fn parse(name: &str) -> Option<Style> {
        match name {
            "prose" => Some(Style::Prose),
            "chat" => Some(Style::Chat),
            "code" => Some(Style::Code),
            _ => None,
        }
    }
}

/// `count` new words.
fn lexicon(seed: u64) -> Vec<String> {
    let mut generator = Rng::new(seed);
    let mut word = || {
        let mut word = String::new();
        for _ in 0..generator.below(3) + 1 {
            let choice = generator.next() as usize;
            word += ONSETS[choice % 16];
            word += VOWELS[choice / 16 % 8];
        }
        word + CODAS[generator.below(8)]
    };
    (0..LEXICON_WORDS).map(|_| word()).collect()
}

/// The text of a vocabulary file, and how many tokens it has.
pub fn vocabulary(seed: u64, count: usize) -> (Vec<u8>, usize) {
    let singles = (0..=255u8).map(|byte| vec![byte]);
    let syllables = ONSETS.iter().flat_map(|onset| {
        VOWELS
            .iter()
            .map(move |vowel| [*onset, *vowel].concat().into_bytes())
    });
    let words = lexicon(seed)
        .into_iter()
        .flat_map(|word| [format!(" {word}").into_bytes(), word.into_bytes()]);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for token in singles.chain(syllables).chain(words) {
        if seen.len() == count {
            break;
        }
        if !seen.contains(&token) {
            to_base64(&token, &mut out);
            out.push(b'\n');
            seen.insert(token);
        }
    }
    (out, seen.len())
}

struct Writer {
    generator: Rng,
    lexicon: Vec<String>,
}

impl Writer {
    fn word(&mut self, out: &mut String) {
        let (first, second) = (
            self.generator.below(LEXICON_WORDS),
            self.generator.below(LEXICON_WORDS),
        );
        out.push_str(&self.lexicon[first.min(second)]);
    }

    fn sentence(&mut self, out: &mut String) {
        let start = out.len();
        for i in 0..self.generator.below(8) + 3 {
            if i > 0 {
                out.push(' ');
            }
            self.word(out);
        }
        out[start..=start].make_ascii_uppercase();
        out.push_str(MARKS[self.generator.below(4)]);
    }

    fn paragraph(&mut self, out: &mut String) {
        for i in 0..self.generator.below(5) + 1 {
            if i > 0 {
                out.push(' ');
            }
            self.sentence(out);
        }
    }

    fn prose(&mut self, out: &mut String) {
        for i in 0..self.generator.below(3) + 1 {
            if i > 0 {
                out.push('\n');
            }
            self.paragraph(out);
        }
    }

    fn code(&mut self, out: &mut String) {
        for _ in 0..self.generator.below(6) + 2 {
            for _ in 0..self.generator.below(3) {
                out.push_str("    ");
            }
            self.word(out);
            out.push('(');
            self.word(out);
            out.push_str(", \"");
            self.word(out);
            out.push_str("\")\n");
        }
    }
}

/// The lines of a dataset's source.
pub fn dataset(name: &str, style: Style, seed: u64, count: u64) -> String {
    let mut writer = Writer {
        generator: Rng::new(seed),
        lexicon: lexicon(LEXICON_SEED),
    };
    let mut lines = String::new();
    for i in 0..count {
        let (mut prompt, mut text) = (None, String::new());
        match style {
            Style::Prose => writer.prose(&mut text),
            Style::Chat => {
                writer.sentence(prompt.insert(String::new()));
                writer.paragraph(&mut text);
            }
            Style::Code => writer.code(&mut text),
        }
        let mut line = object([
            ("id", format!("{name}-{i:06}").into()),
            ("text", text.into()),
        ]);
        if let (Value::Object(fields), Some(prompt)) = (&mut line, prompt) {
            fields.insert("prompt".to_string(), prompt.into());
        }
        line.write(&mut lines);
        lines.push('\n');
    }
    lines
}
