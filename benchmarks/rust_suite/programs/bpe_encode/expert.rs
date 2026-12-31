//! Turns text into token ids with byte-pair encoding, as GPT-style tokenizers do.
//!
//! Remembers the ids of every piece it has seen, looks up pairs of bytes in a flat
//! table, and merges in place.
use hashbrown::hash_map::{Entry, HashMap};
use std::time::Instant;

const MERGES: usize = 1000;
const NONE: u32 = u32::MAX;
const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const ENDS: [&str; 8] = ["", "n", "r", "s", "ng", "ck", "ly", "tion"];

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    for _ in 0..1 + rng.next() % 3 {
        let r = rng.next();
        word += STARTS[r % 16];
        word += MIDDLES[r / 16 % 8];
    }
    word + ENDS[rng.next() % 8]
}

fn make_text(count: usize, words: &[String], rng: &mut Rng) -> String {
    let mut text = String::with_capacity(count * 9);
    let mut digits = itoa::Buffer::new();
    for i in 0..count {
        let style = rng.next() % 40;
        if i > 0 {
            text.push(if style == 0 { '\n' } else { ' ' });
        }
        match style {
            1 => text += digits.format(rng.next() % 100000),
            2 => text += &make_word(rng),
            _ => {
                let id = rng.next();
                text += &words[id % (1 + rng.next() % words.len())];
            }
        }
        match style {
            3 | 4 => text.push(','),
            5 => text += "...",
            _ => {}
        }
    }
    text
}

struct Tokenizer {
    /// The rank of each pair of bytes.
    bytes: Vec<u32>,
    ranks: HashMap<(u32, u32), u32>,
}

impl Tokenizer {
    fn rank(&self, left: u32, right: u32) -> u32 {
        if (left | right) < 256 {
            self.bytes[(left << 8 | right) as usize]
        } else {
            self.ranks.get(&(left, right)).map_or(NONE, |rank| *rank)
        }
    }

    fn encode_piece(&self, piece: &[u8], symbols: &mut Vec<u32>, ranks: &mut Vec<u32>) {
        symbols.clear();
        symbols.extend(piece.iter().map(|&byte| byte as u32));
        ranks.clear();
        ranks.extend(symbols.windows(2).map(|pair| self.rank(pair[0], pair[1])));
        while let Some((at, &rank)) = ranks.iter().enumerate().min_by_key(|(_, rank)| **rank) {
            if rank == NONE {
                break;
            }
            symbols[at] = 256 + rank;
            symbols.remove(at + 1);
            ranks.remove(at);
            if at > 0 {
                ranks[at - 1] = self.rank(symbols[at - 1], symbols[at]);
            }
            if at < ranks.len() {
                ranks[at] = self.rank(symbols[at], symbols[at + 1]);
            }
        }
    }

    fn encode(&self, text: &[u8]) -> Vec<u32> {
        let mut out = Vec::with_capacity(text.len() / 4);
        let mut known: HashMap<&[u8], (u32, u32)> = HashMap::new();
        let mut ids = Vec::new();
        let (mut symbols, mut ranks) = (Vec::new(), Vec::new());
        let mut start = 0;
        while start < text.len() {
            let piece = &text[start..piece_end(text, start)];
            start += piece.len();
            let (from, to) = match known.entry(piece) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    self.encode_piece(piece, &mut symbols, &mut ranks);
                    let from = ids.len() as u32;
                    ids.extend_from_slice(&symbols);
                    *entry.insert((from, ids.len() as u32))
                }
            };
            for id in &ids[from as usize..to as usize] {
                out.push(*id);
            }
        }
        out
    }
}

const fn kinds() -> [u8; 256] {
    let mut table = [3; 256];
    let mut byte = 0;
    while byte < 256 {
        table[byte] = match byte as u8 {
            b'a'..=b'z' => 0,
            b'0'..=b'9' => 1,
            b' ' | b'\n' => 2,
            _ => 3,
        };
        byte += 1;
    }
    table
}
static KINDS: [u8; 256] = kinds();

fn piece_end(text: &[u8], start: usize) -> usize {
    if text[start] == b'\n' {
        return start + 1;
    }
    let first = start + (text[start] == b' ') as usize;
    let wanted = KINDS[text[first] as usize];
    let rest = &text[first..];
    first
        + rest
            .iter()
            .position(|&byte| KINDS[byte as usize] != wanted)
            .unwrap_or(rest.len())
}

fn learn(words: &[String]) -> Tokenizer {
    let mut tokenizer = Tokenizer {
        bytes: vec![NONE; 1 << 16],
        ranks: HashMap::new(),
    };
    let mut pieces: Vec<Vec<u32>> = words
        .iter()
        .map(|word| {
            std::iter::once(32)
                .chain(word.bytes().map(|byte| byte as u32))
                .collect()
        })
        .collect();
    let mut counts = vec![0u32; (256 + MERGES) * (256 + MERGES)];
    for rank in 0..MERGES {
        let slot = |pair: &[u32]| pair[0] as usize * (256 + MERGES) + pair[1] as usize;
        let mut best = (0, usize::MAX);
        for pair in pieces.iter().flat_map(|piece| piece.windows(2)) {
            counts[slot(pair)] += 1;
        }
        for pair in pieces.iter().flat_map(|piece| piece.windows(2)) {
            let count = counts[slot(pair)];
            if count > best.0 || count == best.0 && slot(pair) < best.1 {
                best = (count, slot(pair));
            }
        }
        for pair in pieces.iter().flat_map(|piece| piece.windows(2)) {
            counts[slot(pair)] = 0;
        }
        if best.0 == 0 {
            break;
        }
        let (left, right) = (
            (best.1 / (256 + MERGES)) as u32,
            (best.1 % (256 + MERGES)) as u32,
        );
        if (left | right) < 256 {
            tokenizer.bytes[(left << 8 | right) as usize] = rank as u32;
        } else {
            tokenizer.ranks.insert((left, right), rank as u32);
        }
        for piece in &mut pieces {
            let mut at = 0;
            while at + 1 < piece.len() {
                if piece[at] == left && piece[at + 1] == right {
                    piece[at] = 256 + rank as u32;
                    piece.remove(at + 1);
                }
                at += 1;
            }
        }
    }
    tokenizer
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 211 };
    let words: Vec<String> = (0..400).map(|_| make_word(&mut rng)).collect();
    let tokenizer = learn(&words);
    let text = make_text(count, &words, &mut rng);
    let started = Instant::now();
    let ids = tokenizer.encode(text.as_bytes());
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let checksum = ids
        .iter()
        .fold(0, |sum, id| (sum * 31 + *id as u64) % 1000000007);
    println!(
        "bpe_encode words={count} bytes={} tokens={} checksum={checksum}",
        text.len(),
        ids.len()
    );
}
