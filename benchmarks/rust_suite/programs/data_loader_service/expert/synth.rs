//! Made-up text, vocabularies and datasets.

use std::collections::HashSet;
use std::fmt::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::dataset::{write_manifest, Builder, Layout, Written};
use crate::fault::Result;
use crate::hash::Rng;
use crate::manifest::Shard;
use crate::samples::Key;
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

/// A word of the lexicon with room behind it, so that all words are copied in the same way.
#[derive(Clone, Copy)]
struct Word {
    bytes: [u8; 16],
    size: usize,
}

struct Author {
    generator: Rng,
    lexicon: Vec<Word>,
}

impl Author {
    fn new() -> Author {
        let lexicon = lexicon(LEXICON_SEED).into_iter().map(|word| {
            // Three syllables of 4 bytes and a coda of 2 are the most.
            let mut bytes = [0; 16];
            bytes[..word.len()].copy_from_slice(word.as_bytes());
            Word {
                bytes,
                size: word.len(),
            }
        });
        Author {
            generator: Rng::new(1),
            lexicon: lexicon.collect(),
        }
    }

    fn word(&mut self, out: &mut Vec<u8>) {
        let first = self.generator.next() as u32 % LEXICON_WORDS as u32;
        let second = self.generator.next() as u32 % LEXICON_WORDS as u32;
        let word = self.lexicon[first.min(second) as usize];
        let size = out.len() + word.size;
        out.extend_from_slice(&word.bytes);
        out.truncate(size);
    }

    fn sentence(&mut self, out: &mut Vec<u8>) {
        let start = out.len();
        for i in 0..self.generator.below(8) + 3 {
            if i > 0 {
                out.push(b' ');
            }
            self.word(out);
        }
        out[start].make_ascii_uppercase();
        out.extend_from_slice(MARKS[self.generator.below(4)].as_bytes());
    }

    fn paragraph(&mut self, out: &mut Vec<u8>) {
        for i in 0..self.generator.below(5) + 1 {
            if i > 0 {
                out.push(b' ');
            }
            self.sentence(out);
        }
    }

    fn prose(&mut self, out: &mut Vec<u8>) {
        for i in 0..self.generator.below(3) + 1 {
            if i > 0 {
                out.push(b'\n');
            }
            self.paragraph(out);
        }
    }

    fn code(&mut self, out: &mut Vec<u8>) {
        for _ in 0..self.generator.below(6) + 2 {
            for _ in 0..self.generator.below(3) {
                out.extend_from_slice(b"    ");
            }
            self.word(out);
            out.push(b'(');
            self.word(out);
            out.extend_from_slice(b", \"");
            self.word(out);
            out.extend_from_slice(b"\")\n");
        }
    }
}

/// A dataset to make, with `samples` in each shard.
pub struct Plan<'a> {
    pub name: &'a str,
    pub layout: &'a Layout,
    pub style: Style,
    pub seed: u64,
    pub shards: u64,
    pub samples: u64,
}

impl Plan<'_> {
    /// The generator's state at the start of each shard. This runs through the
    /// samples without their words, whose random numbers it only skips.
    fn starts(&self) -> Vec<u64> {
        let mut generator = Rng::new(self.seed);
        let sentence = |generator: &mut Rng| {
            let words = generator.below(8) + 3;
            generator.skip(2 * words + 1);
        };
        let paragraph = |generator: &mut Rng| {
            for _ in 0..generator.below(5) + 1 {
                sentence(generator);
            }
        };
        let shard = |_| {
            let start = generator.state;
            for _ in 0..self.samples {
                match self.style {
                    Style::Prose => {
                        for _ in 0..generator.below(3) + 1 {
                            paragraph(&mut generator);
                        }
                    }
                    Style::Chat => {
                        sentence(&mut generator);
                        paragraph(&mut generator);
                    }
                    Style::Code => {
                        // A line takes one number for its indent and two for each word.
                        let lines = generator.below(6) + 2;
                        generator.skip(7 * lines);
                    }
                }
            }
            start
        };
        (0..self.shards).map(shard).collect()
    }

    fn write_shard(
        &self,
        dir: &Path,
        author: &mut Author,
        number: usize,
        start: u64,
    ) -> Result<Shard> {
        author.generator = Rng::new(start);
        let mut builder = Builder::new(self.layout);
        let (mut prompt, mut text) = (Vec::new(), Vec::new());
        let mut key = String::new();
        for i in 0..self.samples {
            prompt.clear();
            text.clear();
            match self.style {
                Style::Prose => author.prose(&mut text),
                Style::Chat => {
                    author.sentence(&mut prompt);
                    author.paragraph(&mut text);
                }
                Style::Code => author.code(&mut text),
            }
            key.clear();
            write!(key, "{}-{:06}", self.name, number as u64 * self.samples + i).unwrap();
            let as_text = |bytes| std::str::from_utf8(bytes).expect("words are text");
            let prompt = matches!(self.style, Style::Chat).then(|| as_text(&prompt));
            builder.add(Key::Text(&key), prompt, as_text(&text), b"");
        }
        builder.write(dir, self.name, number)
    }
}

/// Makes datasets. All processors take shards from one list.
pub fn make(dir: &Path, plans: &[Plan]) -> Vec<Result<Written>> {
    let starts = plans.iter().enumerate().flat_map(|(place, plan)| {
        plan.starts()
            .into_iter()
            .enumerate()
            .map(move |(number, start)| (place, number, start))
    });
    let work: Vec<(usize, usize, u64)> = starts.collect();
    let next = AtomicUsize::new(0);
    let made: Vec<Mutex<Option<Result<Shard>>>> = work.iter().map(|_| Mutex::new(None)).collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(work.len());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut author = Author::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(place, number, start)) = work.get(i) else {
                        break;
                    };
                    let shard = plans[place].write_shard(dir, &mut author, number, start);
                    *made[i].lock().unwrap() = Some(shard);
                }
            });
        }
    });
    let mut made = made
        .into_iter()
        .map(|shard| shard.into_inner().unwrap().expect("all shards are made"));
    let finish = |plan: &Plan| {
        // All shards of the dataset are taken, also after a fault.
        let shards: Vec<Result<Shard>> = made.by_ref().take(plan.shards as usize).collect();
        write_manifest(
            dir,
            plan.name,
            plan.layout,
            shards.into_iter().collect::<Result<_>>()?,
        )
    };
    plans.iter().map(finish).collect()
}
