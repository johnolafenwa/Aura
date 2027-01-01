//! Turns documents into token ids the way BERT models read them.
//!
//! Words are found as runs of bytes in the source text, and the ids of every run seen are
//! kept. Only a new run is lowercased, stripped of accents and looked up piece by piece.
use hashbrown::hash_map::{Entry, HashMap};
use std::time::Instant;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const ENDS: [&str; 8] = ["", "n", "r", "s", "ng", "ck", "ly", "tion"];
const MARKS: [&str; 8] = [",", ".", "!", "?", "-", "(", ")", "'"];
const CHINESE: [&str; 8] = ["你", "好", "世", "界", "中", "文", "模", "型"];
const DOCUMENT_WORDS: usize = 200;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    for _ in 0..1 + rng.next() % 4 {
        let r = rng.next();
        word += STARTS[r % 16];
        word += MIDDLES[r / 16 % 8];
    }
    word + ENDS[rng.next() % 8]
}

fn make_document(words: &[String], rng: &mut Rng) -> String {
    let mut text = String::new();
    for i in 0..DOCUMENT_WORDS {
        let style = rng.next() % 32;
        if i > 0 {
            text.push(if style == 0 { '\n' } else { ' ' });
        }
        let id = rng.next();
        let word = &words[id % (1 + rng.next() % words.len())];
        match style {
            1 => text += &(rng.next() % 100000).to_string(),
            2 => text += &word.to_uppercase(),
            3 => {
                text += &word[..1].to_uppercase();
                text += &word[1..];
            }
            4 => text += &word.replace('e', "é").replace('u', "ü"),
            5 => {
                let accented = word.replace('a', "à").replace('o', "ö").replace('i', "î");
                text += &accented.to_uppercase();
            }
            6 => {
                for _ in 0..1 + rng.next() % 6 {
                    text += CHINESE[rng.next() % 8];
                }
            }
            7 => {
                // No piece holds a "z", so the whole word is unknown.
                text += word;
                text.push('z');
            }
            _ => text += word,
        }
        match style {
            26.. => text += MARKS[style - 26],
            25 => text += "'s",
            _ => {}
        }
    }
    text
}

fn make_tokens(words: &[String]) -> Vec<String> {
    let mut tokens: Vec<String> = ["[PAD]", "[UNK]", "[CLS]", "[SEP]"]
        .map(String::from)
        .into();
    let mut pieces: Vec<String> = "abcdefghijklmnopqrstuvwxy0123456789"
        .chars()
        .map(String::from)
        .collect();
    pieces.extend((10..100).map(|number| number.to_string()));
    for start in STARTS {
        pieces.extend(MIDDLES.map(|middle| format!("{start}{middle}")));
    }
    pieces.extend(
        ENDS.iter()
            .filter(|end| end.len() > 1)
            .map(|end| end.to_string()),
    );
    tokens.extend(MARKS.map(String::from));
    tokens.extend(CHINESE[..6].iter().map(|letter| letter.to_string()));
    for piece in pieces {
        let inside = format!("##{piece}");
        tokens.push(piece);
        tokens.push(inside);
    }
    tokens.extend_from_slice(&words[..words.len() / 3]);
    tokens
}

const UNKNOWN: u32 = 1;
const FIRST: u32 = 2;
const LAST: u32 = 3;

struct Vocabulary {
    /// Pieces that start a word, and pieces that continue one, without their "##".
    starts: HashMap<Box<[u8]>, u32>,
    inner: HashMap<Box<[u8]>, u32>,
    len: usize,
    longest: usize,
}

fn make_vocabulary(words: &[String]) -> Vocabulary {
    let mut vocabulary = Vocabulary {
        starts: HashMap::new(),
        inner: HashMap::new(),
        len: 0,
        longest: 0,
    };
    for token in make_tokens(words) {
        let (map, piece) = match token.strip_prefix("##") {
            Some(piece) => (&mut vocabulary.inner, piece),
            None => (&mut vocabulary.starts, &token[..]),
        };
        if let Entry::Vacant(entry) = map.entry(piece.as_bytes().into()) {
            entry.insert(vocabulary.len as u32);
            vocabulary.len += 1;
            vocabulary.longest = vocabulary.longest.max(piece.len());
        }
    }
    vocabulary
}

/// What a byte does: 0 is part of a word, 1 a space, 2 a mark, 3 starts a Chinese letter.
const fn kinds() -> [u8; 256] {
    let mut table = [0; 256];
    let mut byte = 0;
    while byte < 256 {
        table[byte] = match byte as u8 {
            b' ' | b'\n' => 1,
            b',' | b'.' | b'!' | b'?' | b'-' | b'(' | b')' | b'\'' => 2,
            // Accented Latin letters take two bytes, and U+4E00 to U+9FFF take three.
            0xE4..=0xE9 => 3,
            _ => 0,
        };
        byte += 1;
    }
    table
}
static KINDS: [u8; 256] = kinds();

fn plain(run: &str, out: &mut Vec<u8>) {
    out.clear();
    for letter in run.chars() {
        let letter = match letter {
            'à' | 'À' => 'a',
            'é' | 'É' => 'e',
            'î' | 'Î' => 'i',
            'ö' | 'Ö' => 'o',
            'ü' | 'Ü' => 'u',
            _ => letter,
        };
        if letter.is_ascii() {
            out.push(letter.to_ascii_lowercase() as u8);
        } else {
            for lower in letter.to_lowercase() {
                out.extend_from_slice(lower.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
    }
}

struct Encoder<'a> {
    vocabulary: &'a Vocabulary,
    known: HashMap<&'a [u8], (u32, u32)>,
    ids: Vec<u32>,
    word: Vec<u8>,
}

impl<'a> Encoder<'a> {
    fn look_up(&mut self, run: &'a str) {
        plain(run, &mut self.word);
        let first = self.ids.len();
        let mut start = 0;
        while start < self.word.len() {
            let map = if start == 0 {
                &self.vocabulary.starts
            } else {
                &self.vocabulary.inner
            };
            let limit = self.word.len().min(start + self.vocabulary.longest);
            let found = (start + 1..=limit)
                .rev()
                .find_map(|end| map.get(&self.word[start..end]).map(|id| (*id, end)));
            let Some((id, end)) = found else {
                self.ids.truncate(first);
                self.ids.push(UNKNOWN);
                break;
            };
            self.ids.push(id);
            start = end;
        }
    }

    fn encode(&mut self, text: &'a str) -> Vec<u32> {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2 + 2);
        out.push(FIRST);
        let mut at = 0;
        while at < bytes.len() {
            let start = at;
            match KINDS[bytes[at] as usize] {
                0 => {
                    while at < bytes.len() && KINDS[bytes[at] as usize] == 0 {
                        at += 1
                    }
                }
                1 => {
                    at += 1;
                    continue;
                }
                2 => at += 1,
                _ => at += 3,
            }
            let run = &text[start..at];
            let (from, to) = match self.known.get(run.as_bytes()) {
                Some(range) => *range,
                None => {
                    let from = self.ids.len() as u32;
                    self.look_up(run);
                    let range = (from, self.ids.len() as u32);
                    self.known.insert(run.as_bytes(), range);
                    range
                }
            };
            for id in &self.ids[from as usize..to as usize] {
                out.push(*id);
            }
        }
        out.push(LAST);
        out
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 313 };
    let words: Vec<String> = (0..6000).map(|_| make_word(&mut rng)).collect();
    let vocabulary = make_vocabulary(&words);
    let documents: Vec<String> = (0..count)
        .map(|_| make_document(&words, &mut rng))
        .collect();
    let started = Instant::now();
    let mut encoder = Encoder {
        vocabulary: &vocabulary,
        known: HashMap::new(),
        ids: Vec::new(),
        word: Vec::new(),
    };
    let encoded: Vec<Vec<u32>> = (documents.iter())
        .map(|document| encoder.encode(document))
        .collect();
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size: usize = documents.iter().map(String::len).sum();
    let tokens: usize = encoded.iter().map(Vec::len).sum();
    let unknown = encoded
        .iter()
        .flatten()
        .filter(|id| **id == UNKNOWN)
        .count();
    let checksum =
        (encoded.iter().flatten()).fold(0, |sum, id| (sum * 31 + *id as u64) % 1000000007);
    println!(
        "wordpiece_encode documents={count} bytes={size} vocabulary={} tokens={tokens} unknown={unknown} checksum={checksum}",
        vocabulary.len
    );
}
