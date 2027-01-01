//! Turns token ids into text one at a time, as a chat server does while a model writes.
//!
//! A token can end in the middle of a character. The text is held back until the
//! character is whole, so that every piece sent out is valid text. Only the
//! decoding is timed as work.
use std::collections::HashMap;
use std::time::Instant;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const LETTERS: [&str; 26] = [
    "é", "ü", "ñ", "ß", "д", "ж", "я", "λ", "π", "你", "好", "世", "界", "語", "の", "ん", "한",
    "국", "€", "…", "🎉", "🚀", "😀", "🌍", "👍", "🔥",
];
const WORDS: usize = 4000;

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
    let mut word = String::from(" ");
    for _ in 0..1 + rng.next() % 3 {
        let r = rng.next();
        word += STARTS[r % 16];
        word += MIDDLES[r / 16 % 8];
    }
    word
}

#[derive(Default)]
struct Vocabulary {
    tokens: Vec<Vec<u8>>,
    ids: HashMap<Vec<u8>, usize>,
}

impl Vocabulary {
    fn add(&mut self, token: &[u8]) -> usize {
        if let Some(id) = self.ids.get(token) {
            return *id;
        }
        let id = self.tokens.len();
        self.ids.insert(token.to_vec(), id);
        self.tokens.push(token.to_vec());
        id
    }
}

/// The ways to write one letter as tokens.
fn spellings(vocabulary: &mut Vocabulary, letter: &str) -> Vec<Vec<usize>> {
    let whole = letter.as_bytes();
    let mut ways = vec![
        vec![vocabulary.add(whole)],
        whole.iter().map(|byte| *byte as usize).collect(),
    ];
    for cut in 1..whole.len() {
        let rest = vocabulary.add(&whole[cut..]);
        ways.push(vec![vocabulary.add(&whole[..cut]), rest]);
        // A space often shares a token with the start of the next letter.
        ways.push(vec![vocabulary.add(&[b" ", &whole[..cut]].concat()), rest]);
    }
    ways
}

/// Ids for one reply: words, punctuation, and runs of letters cut in various ways.
fn make_reply(
    count: usize,
    words: &[usize],
    letters: &[Vec<Vec<usize>>],
    rng: &mut Rng,
) -> Vec<usize> {
    let mut ids = Vec::new();
    while ids.len() < count {
        let style = rng.next() % 8;
        if style < 5 {
            let id = rng.next();
            ids.push(words[id % (1 + rng.next() % words.len())]);
        } else if style == 5 {
            ids.push([44, 46, 33, 10][rng.next() % 4]);
        } else {
            for _ in 0..1 + rng.next() % 4 {
                let ways = &letters[rng.next() % letters.len()];
                ids.extend(&ways[rng.next() % ways.len()]);
            }
        }
    }
    ids
}

/// Whether the bytes stop between two characters.
fn is_whole(text: &[u8]) -> bool {
    let at = text
        .iter()
        .rposition(|byte| byte & 0xC0 != 0x80)
        .unwrap_or(0);
    let size = match text[at] {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    };
    text.len() - at >= size
}

#[derive(Default)]
struct Stream {
    held: Vec<u8>,
    pieces: Vec<String>,
}

impl Stream {
    /// Adds a token, and returns the new text if it ends with a whole character.
    fn step(&mut self, token: &[u8]) -> Option<String> {
        self.held.extend_from_slice(token);
        if !is_whole(&self.held) {
            return None;
        }
        Some(String::from_utf8(std::mem::take(&mut self.held)).unwrap_or("\u{fffd}".to_string()))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count: usize = args[1].parse().unwrap();
    let length: usize = args[2].parse().unwrap();
    let mut rng = Rng { state: 311 };
    let mut vocabulary = Vocabulary::default();
    for byte in 0..=255 {
        vocabulary.add(&[byte]);
    }
    let letters: Vec<_> = (LETTERS.iter())
        .map(|letter| spellings(&mut vocabulary, letter))
        .collect();
    let words: Vec<usize> = (0..WORDS)
        .map(|_| vocabulary.add(make_word(&mut rng).as_bytes()))
        .collect();
    let replies: Vec<Vec<usize>> = (0..count)
        .map(|_| make_reply(length, &words, &letters, &mut rng))
        .collect();

    // Every reply gets its next token in turn, as when a server runs them as one batch.
    let started = Instant::now();
    let mut streams: Vec<Stream> = (0..count).map(|_| Stream::default()).collect();
    let mut held = 0;
    for at in 0..replies.iter().map(Vec::len).max().unwrap_or(0) {
        for (reply, stream) in replies.iter().zip(&mut streams) {
            if let Some(&id) = reply.get(at) {
                match stream.step(&vocabulary.tokens[id]) {
                    Some(piece) => stream.pieces.push(piece),
                    None => held += 1,
                }
            }
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());

    let tokens: usize = replies.iter().map(Vec::len).sum();
    let (mut pieces, mut size, mut checksum) = (0, 0, 0);
    for piece in streams.iter().flat_map(|stream| &stream.pieces) {
        pieces += 1;
        size += piece.len();
        for byte in piece.bytes() {
            checksum = (checksum * 31 + byte as u64) % 1000000007;
        }
        checksum = (checksum * 31 + 256) % 1000000007;
    }
    println!(
        "bpe_stream_decode streams={count} tokens={tokens} vocabulary={} pieces={pieces} held={held} bytes={size} checksum={checksum}",
        vocabulary.tokens.len()
    );
}
