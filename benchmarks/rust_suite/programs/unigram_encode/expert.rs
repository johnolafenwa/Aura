//! Splits sentences into the pieces with the best total score, as SentencePiece does.
//!
//! No piece has the space mark anywhere but at its start, so each word can be split alone.
//! The ids of every word seen are kept. The trie is one flat table with a column for each
//! byte that occurs in a piece, and scores are whole numbers.
use hashbrown::HashMap;
use std::collections::HashSet;
use std::time::Instant;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "é"];
const ENDS: [&str; 8] = ["", "n", "r", "s", "ng", "ck", "ly", "tion"];
/// Pieces show a space as this mark.
const SPACE: &str = "▁";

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

fn make_sentence(words: &[String], rng: &mut Rng) -> String {
    let mut text = String::new();
    for i in 0..10 + rng.next() % 40 {
        let style = rng.next() % 24;
        let id = rng.next();
        let word = &words[id % (1 + rng.next() % words.len())];
        if i > 0 {
            text.push(' ');
        }
        match style {
            // Digits are not in the vocabulary.
            0 => text += &(rng.next() % 5000).to_string(),
            2 => {
                text += &make_word(rng);
                text += &make_word(rng);
            }
            _ => text += word,
        }
        match style {
            1 => text.push(','),
            3 => text += "世界",
            _ => {}
        }
    }
    text
}

struct Piece {
    text: String,
    score: f64,
}

/// Common pieces have scores near zero. Every score is a whole number of 256ths.
fn make_pieces(words: &[String], rng: &mut Rng) -> Vec<Piece> {
    let mut texts: Vec<String> = ["<unk>", SPACE, ",", ".", "世"].map(String::from).into();
    texts.extend("abcdefghijklmnopqrstuvwxyé".chars().map(String::from));
    let singles = texts.len();
    for start in STARTS {
        for middle in MIDDLES {
            texts.push(format!("{start}{middle}"));
            texts.push(format!("{SPACE}{start}{middle}"));
        }
    }
    texts.extend(ENDS.map(String::from));
    for (i, word) in words[..words.len() / 3].iter().enumerate() {
        texts.push(format!("{SPACE}{word}"));
        if i % 4 == 0 {
            texts.push(word.clone());
        }
    }
    let mut seen = HashSet::from([String::new()]);
    let mut pieces = Vec::new();
    for (i, text) in texts.into_iter().enumerate() {
        if seen.insert(text.clone()) {
            let lowest = if i < singles { 2400 } else { 1000 };
            let score = -((lowest + rng.next() % 1200) as f64) / 256.0;
            pieces.push(Piece { text, score });
        }
    }
    pieces
}

const UNKNOWN: u32 = 0;
const NONE: u32 = u32::MAX;

struct Model {
    len: usize,
    columns: [u8; 256],
    width: usize,
    /// The next node for each node and column. Column 0 is for bytes in no piece.
    next: Vec<u32>,
    /// The piece that ends at each node and its score in 256ths.
    ends: Vec<(u32, i32)>,
    /// The node after the space mark, where every word starts.
    root: usize,
    space: (u32, i32),
    unknown_score: i32,
}

#[derive(Clone, Copy)]
struct Step {
    score: i32,
    start: u32,
    piece: u32,
}
const FAR: Step = Step {
    score: i32::MIN,
    start: 0,
    piece: UNKNOWN,
};

impl Model {
    fn new(pieces: Vec<Piece>) -> Model {
        let mut columns = [0; 256];
        let mut width = 1;
        for byte in pieces.iter().flat_map(|piece| piece.text.bytes()) {
            if columns[byte as usize] == 0 {
                columns[byte as usize] = width as u8;
                width += 1;
            }
        }
        let mut model = Model {
            len: pieces.len(),
            columns,
            width,
            next: vec![0; width],
            ends: vec![(NONE, 0)],
            root: 0,
            space: (NONE, 0),
            unknown_score: 0,
        };
        for (id, piece) in pieces.iter().enumerate() {
            let score = (piece.score * 256.0) as i32;
            let node = model.insert(piece.text.as_bytes());
            model.ends[node] = (id as u32, score);
            model.unknown_score = model.unknown_score.min(score);
        }
        model.unknown_score -= 2560;
        model.root = model.insert(SPACE.as_bytes());
        model.space = model.ends[model.root];
        model
    }

    fn insert(&mut self, text: &[u8]) -> usize {
        let mut at = 0;
        for &byte in text {
            let slot = at * self.width + self.columns[byte as usize] as usize;
            if self.next[slot] == 0 {
                self.next[slot] = self.ends.len() as u32;
                self.ends.push((NONE, 0));
                self.next.resize(self.next.len() + self.width, 0);
            }
            at = self.next[slot] as usize;
        }
        at
    }

    /// Tries every piece that continues `node` at `start`, and returns whether one is a letter.
    fn extend(
        &self,
        word: &[u8],
        start: usize,
        from: Step,
        mut node: usize,
        next: usize,
        best: &mut [Step],
    ) -> bool {
        let mut whole_letter = false;
        for at in start..word.len() {
            node = self.next[node * self.width + self.columns[word[at] as usize] as usize] as usize;
            if node == 0 {
                break;
            }
            let (piece, score) = self.ends[node];
            if piece != NONE {
                let score = from.score + score;
                if score > best[at + 1].score {
                    best[at + 1] = Step {
                        score,
                        piece,
                        ..from
                    };
                }
                whole_letter |= at + 1 == next;
            }
        }
        whole_letter
    }

    /// Splits the mark and the word after it. Place 0 is before the letters.
    fn split(&self, word: &[u8], best: &mut Vec<Step>, ids: &mut Vec<u32>) {
        best.clear();
        best.resize(word.len() + 1, FAR);
        // A piece that starts with the mark starts at `NONE`.
        let mark = Step {
            score: 0,
            start: NONE,
            piece: UNKNOWN,
        };
        self.extend(word, 0, mark, self.root, 0, best);
        best[0] = Step {
            score: self.space.1,
            start: NONE,
            piece: self.space.0,
        };
        let mut start = 0;
        while start < word.len() {
            let next = start
                + match word[start] {
                    0..0x80 => 1,
                    0x80..0xE0 => 2,
                    0xE0..0xF0 => 3,
                    _ => 4,
                };
            let from = Step {
                score: best[start].score,
                start: start as u32,
                piece: UNKNOWN,
            };
            if !self.extend(word, start, from, 0, next, best) {
                let score = from.score + self.unknown_score;
                if score > best[next].score {
                    best[next] = Step { score, ..from };
                }
            }
            start = next;
        }
        let first = ids.len();
        let mut at = word.len() as u32;
        while at != NONE {
            let step = best[at as usize];
            if step.piece != UNKNOWN || ids.len() == first || ids[ids.len() - 1] != UNKNOWN {
                ids.push(step.piece);
            }
            at = step.start;
        }
        ids[first..].reverse();
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 317 };
    let words: Vec<String> = (0..6000).map(|_| make_word(&mut rng)).collect();
    let model = Model::new(make_pieces(&words, &mut rng));
    let sentences: Vec<String> = (0..count)
        .map(|_| make_sentence(&words, &mut rng))
        .collect();
    let started = Instant::now();
    let mut known: HashMap<&[u8], (u32, u32)> = HashMap::new();
    let (mut ids, mut best) = (Vec::new(), Vec::new());
    let mut encoded: Vec<Vec<u32>> = Vec::with_capacity(count);
    for sentence in &sentences {
        let text = sentence.as_bytes();
        let mut out = Vec::with_capacity(text.len() / 2 + 1);
        let mut start = 0;
        while start <= text.len() {
            let len = memchr::memchr(b' ', &text[start..]).unwrap_or(text.len() - start);
            let word = &text[start..start + len];
            let (from, to) = *known.entry(word).or_insert_with(|| {
                let from = ids.len() as u32;
                model.split(word, &mut best, &mut ids);
                (from, ids.len() as u32)
            });
            for id in &ids[from as usize..to as usize] {
                out.push(*id);
            }
            start += len + 1;
        }
        encoded.push(out);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size: usize = sentences.iter().map(String::len).sum();
    let tokens: usize = encoded.iter().map(Vec::len).sum();
    let unknown = encoded
        .iter()
        .flatten()
        .filter(|id| **id == UNKNOWN)
        .count();
    let checksum =
        (encoded.iter().flatten()).fold(0, |sum, id| (sum * 31 + *id as u64) % 1000000007);
    println!(
        "unigram_encode sentences={count} bytes={size} vocabulary={} tokens={tokens} unknown={unknown} checksum={checksum}",
        model.len
    );
}
