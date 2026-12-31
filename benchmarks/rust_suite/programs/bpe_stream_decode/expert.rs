//! Turns token ids into text one at a time, as a chat server does while a model writes.
//!
//! What a token does to the count of missing bytes is worked out once for each token. Its
//! bytes go straight to the reply's text as one block of fixed size, and a piece is a pair
//! of places in it.
use hashbrown::HashMap;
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

const BLOCK: usize = 24;

/// A token's bytes, and how many bytes the last character still misses after it.
#[derive(Clone, Copy)]
struct Token {
    bytes: [u8; BLOCK],
    len: u8,
    /// The bytes of a character that began before this token.
    continued: u8,
    missing: u8,
}

impl Token {
    fn new(token: &[u8]) -> Token {
        let mut bytes = [0; BLOCK];
        bytes[..token.len()].copy_from_slice(token);
        let is_first = |byte: &u8| byte & 0xC0 != 0x80;
        let (continued, missing) = match token.iter().rposition(is_first) {
            None => (token.len(), 0),
            Some(at) => {
                let size = match token[at] {
                    0xF0.. => 4,
                    0xE0.. => 3,
                    0xC0.. => 2,
                    _ => 1,
                };
                // Everything missing before belongs to an earlier character.
                (4, size - (token.len() - at))
            }
        };
        Token {
            bytes,
            len: token.len() as u8,
            continued: continued as u8,
            missing: missing as u8,
        }
    }
}

struct Stream {
    text: Vec<u8>,
    len: usize,
    missing: u8,
    ends: Vec<u32>,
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

    let started = Instant::now();
    let table: Vec<Token> = vocabulary.tokens.iter().map(|t| Token::new(t)).collect();
    let mut streams: Vec<Stream> = (replies.iter())
        .map(|reply| Stream {
            text: vec![0; reply.len() * 8 + BLOCK],
            len: 0,
            missing: 0,
            ends: Vec::with_capacity(reply.len()),
        })
        .collect();
    let mut held = 0;
    for at in 0..replies.iter().map(Vec::len).max().unwrap_or(0) {
        for (reply, stream) in replies.iter().zip(&mut streams) {
            let Some(&id) = reply.get(at) else {
                continue;
            };
            let token = &table[id];
            if stream.len + BLOCK > stream.text.len() {
                stream.text.resize(stream.text.len() * 2, 0);
            }
            stream.text[stream.len..stream.len + BLOCK].copy_from_slice(&token.bytes);
            stream.len += token.len as usize;
            stream.missing = stream.missing.saturating_sub(token.continued) + token.missing;
            if stream.missing == 0 {
                stream.ends.push(stream.len as u32);
            } else {
                held += 1;
            }
        }
    }
    for stream in &mut streams {
        stream.text.truncate(stream.len);
        std::str::from_utf8(&stream.text).unwrap();
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());

    let tokens: usize = replies.iter().map(Vec::len).sum();
    let (mut pieces, mut size, mut checksum) = (0, 0, 0);
    for stream in &streams {
        let mut start = 0;
        for &end in &stream.ends {
            for &byte in &stream.text[start..end as usize] {
                checksum = (checksum * 31 + byte as u64) % 1000000007;
            }
            checksum = (checksum * 31 + 256) % 1000000007;
            start = end as usize;
        }
        pieces += stream.ends.len();
        size += start;
    }
    println!(
        "bpe_stream_decode streams={count} tokens={tokens} vocabulary={} pieces={pieces} held={held} bytes={size} checksum={checksum}",
        vocabulary.tokens.len()
    );
}
