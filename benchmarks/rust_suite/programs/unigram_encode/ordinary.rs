//! Splits sentences into the pieces with the best total score, as SentencePiece does.
//!
//! A trie holds the pieces. For each place in the sentence the program keeps the
//! best way to get there, then walks back from the end. Only the encoding is
//! timed as work.
use std::collections::{HashMap, HashSet};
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

const UNKNOWN: usize = 0;

#[derive(Default)]
struct Node {
    children: HashMap<u8, usize>,
    /// The piece that ends here.
    piece: Option<usize>,
}

struct Model {
    pieces: Vec<Piece>,
    nodes: Vec<Node>,
    unknown_score: f64,
}

#[derive(Clone, Copy)]
struct Step {
    score: f64,
    start: usize,
    piece: usize,
}

fn improve(best: &mut Option<Step>, step: Step) {
    if best.is_none_or(|old| step.score > old.score) {
        *best = Some(step);
    }
}

fn letter_size(first: u8) -> usize {
    match first {
        0..0x80 => 1,
        0x80..0xE0 => 2,
        0xE0..0xF0 => 3,
        _ => 4,
    }
}

impl Model {
    fn new(pieces: Vec<Piece>) -> Model {
        let lowest = pieces.iter().map(|piece| piece.score).fold(0.0, f64::min);
        let mut nodes = vec![Node::default()];
        for (id, piece) in pieces.iter().enumerate() {
            let mut at = 0;
            for byte in piece.text.bytes() {
                let next = nodes.len();
                let child = *nodes[at].children.entry(byte).or_insert(next);
                if child == next {
                    nodes.push(Node::default());
                }
                at = child;
            }
            nodes[at].piece = Some(id);
        }
        Model {
            pieces,
            nodes,
            unknown_score: lowest - 10.0,
        }
    }

    fn encode(&self, sentence: &str) -> Vec<usize> {
        let text = format!("{SPACE}{}", sentence.replace(' ', SPACE)).into_bytes();
        // The best way to reach each place: its score, where its last piece starts, and that piece.
        let mut best: Vec<Option<Step>> = vec![None; text.len() + 1];
        let mut start = 0;
        while start < text.len() {
            let here = best[start].map_or(0.0, |step| step.score);
            let next = start + letter_size(text[start]);
            let mut whole_letter = false;
            let mut node = &self.nodes[0];
            for at in start..text.len() {
                match node.children.get(&text[at]) {
                    Some(child) => node = &self.nodes[*child],
                    None => break,
                }
                if let Some(piece) = node.piece {
                    let score = here + self.pieces[piece].score;
                    improve(
                        &mut best[at + 1],
                        Step {
                            score,
                            start,
                            piece,
                        },
                    );
                    whole_letter |= at + 1 == next;
                }
            }
            if !whole_letter {
                let score = here + self.unknown_score;
                improve(
                    &mut best[next],
                    Step {
                        score,
                        start,
                        piece: UNKNOWN,
                    },
                );
            }
            start = next;
        }
        let mut ids = Vec::new();
        let mut at = text.len();
        while let Some(step) = best[at] {
            // Unknown letters in a row are one piece.
            if step.piece != UNKNOWN || ids.last() != Some(&UNKNOWN) {
                ids.push(step.piece);
            }
            at = step.start;
        }
        ids.reverse();
        ids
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
    let encoded: Vec<Vec<usize>> = (sentences.iter())
        .map(|sentence| model.encode(sentence))
        .collect();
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
        model.pieces.len()
    );
}
