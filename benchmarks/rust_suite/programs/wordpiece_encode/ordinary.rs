//! Turns documents into token ids the way BERT models read them.
//!
//! It lowercases the text, strips accents, splits off punctuation, and writes each
//! word as the longest pieces in the vocabulary. Pieces inside a word start with
//! "##". Only the encoding is timed as work.
use std::collections::HashMap;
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

const UNKNOWN: i64 = 1;
const FIRST: i64 = 2;
const LAST: i64 = 3;

fn make_vocabulary(words: &[String]) -> HashMap<String, i64> {
    let mut ids = HashMap::new();
    for token in make_tokens(words) {
        let next = ids.len() as i64;
        ids.entry(token).or_insert(next);
    }
    ids
}

fn strip_accent(letter: char) -> char {
    match letter {
        'à' => 'a',
        'é' => 'e',
        'î' => 'i',
        'ö' => 'o',
        'ü' => 'u',
        _ => letter,
    }
}

/// Splits a text into lowercase words without accents. Every mark is its own word.
fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    for letter in text.to_lowercase().chars() {
        let is_space = letter == ' ' || letter == '\n';
        let is_alone = ",.!?-()'".contains(letter) || ('\u{4E00}'..='\u{9FFF}').contains(&letter);
        if !is_space && !is_alone {
            word.push(strip_accent(letter));
            continue;
        }
        if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if is_alone {
            words.push(letter.to_string());
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Takes the longest piece in the vocabulary, then the longest that continues it.
fn encode_word(vocabulary: &HashMap<String, i64>, word: &str, out: &mut Vec<i64>) {
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < word.len() {
        let mut end = word.len();
        let id = loop {
            if end == start {
                out.push(UNKNOWN);
                return;
            }
            if word.is_char_boundary(end) {
                let piece = if start == 0 {
                    word[..end].to_string()
                } else {
                    format!("##{}", &word[start..end])
                };
                if let Some(id) = vocabulary.get(&piece) {
                    break *id;
                }
            }
            end -= 1;
        };
        pieces.push(id);
        start = end;
    }
    out.extend(pieces);
}

fn encode(vocabulary: &HashMap<String, i64>, text: &str) -> Vec<i64> {
    let mut ids = vec![FIRST];
    for word in split_words(text) {
        encode_word(vocabulary, &word, &mut ids);
    }
    ids.push(LAST);
    ids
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
    let encoded: Vec<Vec<i64>> = (documents.iter())
        .map(|document| encode(&vocabulary, document))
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
        vocabulary.len()
    );
}
