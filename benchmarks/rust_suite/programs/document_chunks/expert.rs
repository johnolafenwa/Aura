//! Cuts Markdown documents into overlapping chunks for a search index. A chunk stays in
//! one section, keeps to a number of tokens and starts with the headings above it.
//!
//! Long paragraphs are cut between sentences and long code between lines. The first
//! sentences of a chunk repeat the end of the one before. Pieces are places in the
//! document or in one list of joined lines, and every chunk is written to the same text.
use std::ops::Range;

const WORDS: [&str; 16] = [
    "model",
    "token",
    "the",
    "a",
    "server",
    "batch",
    "memory",
    "of",
    "gradient",
    "is",
    "configuration",
    "layer",
    "and",
    "request",
    "to",
    "throughput",
];

struct Rng {
    state: usize,
}

impl Rng {
    /// A number from zero up to a limit.
    fn below(&mut self, limit: usize) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state % limit
    }
}

/// The smallest part that a chunk takes, such as a sentence.
#[derive(Clone)]
struct Piece {
    /// What stands between this piece and the one before it in the same chunk.
    gap: &'static [u8],
    /// The place of the text in the list of texts.
    text: Range<usize>,
    tokens: usize,
    can_repeat: bool,
}

/// The totals that the program prints.
#[derive(Default)]
struct Totals {
    chunks: usize,
    tokens: usize,
    longest: usize,
    checksum: u64,
}

/// Reads one document and writes its chunks. The lists are used again for the next one.
struct Chunker {
    budget: usize,
    /// What is left of the budget below the headings of this section.
    limit: usize,
    /// The headings above the text and where each of them ends.
    path: Vec<u8>,
    ends: Vec<usize>,
    path_tokens: usize,
    /// The texts of the pieces in this section.
    texts: Vec<u8>,
    /// The pieces from this one on are in the open chunk.
    first: usize,
    pieces: Vec<Piece>,
    tokens: usize,
    chunk: Vec<u8>,
    totals: Totals,
}

impl Chunker {
    fn read(&mut self, document: &str) {
        let mut rest = document.as_bytes();
        self.path.clear();
        self.ends.clear();
        self.start_section();
        while !rest.is_empty() {
            let line = take_line(&mut rest);
            match line {
                [] => {}
                [b'#', ..] => {
                    self.end_section();
                    let level = line.iter().take_while(|byte| **byte == b'#').count();
                    self.ends.truncate(level - 1);
                    self.path.truncate(self.ends.last().copied().unwrap_or(0));
                    if !self.ends.is_empty() {
                        self.path.extend_from_slice(b" > ");
                    }
                    self.path.extend_from_slice(&line[level + 1..]);
                    self.ends.push(self.path.len());
                    self.start_section();
                }
                [b'`', b'`', b'`', ..] => self.read_code(line, &mut rest),
                [b'-', b' ', ..] => {
                    self.add_text(b"\n\n", line);
                    while rest.first().is_some_and(|byte| *byte != b'\n') {
                        let line = take_line(&mut rest);
                        self.add_text(b"\n", line);
                    }
                }
                _ => self.read_paragraph(line, &mut rest),
            }
        }
        self.end_section();
    }

    /// Joins the lines of a paragraph and cuts it after each sentence.
    fn read_paragraph(&mut self, line: &[u8], rest: &mut &[u8]) {
        let start = self.texts.len();
        self.texts.extend_from_slice(line);
        while rest.first().is_some_and(|byte| *byte != b'\n') {
            self.texts.push(b' ');
            self.texts.extend_from_slice(take_line(rest));
        }
        let mut from = start;
        let end = self.texts.len();
        while from < end {
            let mut stops = memchr::memchr_iter(b'.', &self.texts[from..end - 1]);
            let stop = stops.find(|place| self.texts[from + place + 1] == b' ');
            let to = stop.map_or(end, |place| from + place + 1);
            let gap: &[u8] = if from == start { b"\n\n" } else { b" " };
            let tokens = count_tokens(&self.texts[from..to]);
            self.add_piece(gap, from..to, tokens, true);
            from = to + 1;
        }
    }

    /// Cuts code between lines when it is too long. Each part gets its own marks.
    fn read_code(&mut self, opening: &[u8], rest: &mut &[u8]) {
        let marks = count_tokens(opening) + 3;
        let code = *rest;
        let mut whole = marks;
        loop {
            let line = take_line(rest);
            if line == b"```" {
                break;
            }
            whole += count_tokens(line);
        }
        let mut code = &code[..code.len() - rest.len() - 4];
        let mut start = self.texts.len();
        self.texts.extend_from_slice(opening);
        let mut tokens = marks;
        let mut has_lines = false;
        while !code.is_empty() {
            let line = take_line(&mut code);
            let more = count_tokens(line);
            if whole > self.limit && tokens + more > self.limit && has_lines {
                self.texts.extend_from_slice(b"\n```");
                self.add_piece(b"\n\n", start..self.texts.len(), tokens, false);
                start = self.texts.len();
                self.texts.extend_from_slice(opening);
                tokens = marks;
            }
            self.texts.push(b'\n');
            self.texts.extend_from_slice(line);
            tokens += more;
            has_lines = true;
        }
        self.texts.extend_from_slice(b"\n```");
        self.add_piece(b"\n\n", start..self.texts.len(), tokens, false);
    }

    fn add_text(&mut self, gap: &'static [u8], text: &[u8]) {
        let start = self.texts.len();
        self.texts.extend_from_slice(text);
        self.add_piece(gap, start..self.texts.len(), count_tokens(text), true);
    }

    fn add_piece(
        &mut self,
        gap: &'static [u8],
        text: Range<usize>,
        tokens: usize,
        can_repeat: bool,
    ) {
        if self.tokens + tokens > self.limit && self.first < self.pieces.len() {
            self.write_chunk();
            // The last pieces come again if there is room for them.
            let room = (self.budget / 5).min(self.limit.saturating_sub(tokens));
            let held = &self.pieces[self.first..];
            self.tokens = 0;
            let mut repeated = 0;
            for piece in held.iter().rev() {
                if !piece.can_repeat || self.tokens + piece.tokens > room {
                    break;
                }
                repeated += 1;
                self.tokens += piece.tokens;
            }
            self.first = self.pieces.len() - repeated;
        }
        self.tokens += tokens;
        self.pieces.push(Piece {
            gap,
            text,
            tokens,
            can_repeat,
        });
    }

    fn start_section(&mut self) {
        self.path_tokens = count_tokens(&self.path);
        self.limit = self.budget - self.path_tokens;
        self.texts.clear();
        self.pieces.clear();
        self.first = 0;
        self.tokens = 0;
    }

    fn end_section(&mut self) {
        if self.first < self.pieces.len() {
            self.write_chunk();
        }
    }

    fn write_chunk(&mut self) {
        self.chunk.clear();
        self.chunk.extend_from_slice(&self.path);
        let mut gap: &[u8] = b"\n\n";
        for piece in &self.pieces[self.first..] {
            if self.chunk.len() > self.path.len() {
                gap = piece.gap;
            }
            self.chunk.extend_from_slice(gap);
            self.chunk
                .extend_from_slice(&self.texts[piece.text.clone()]);
        }
        let tokens = self.path_tokens + self.tokens;
        self.totals.chunks += 1;
        self.totals.tokens += tokens;
        self.totals.longest = self.totals.longest.max(tokens);
        self.totals.checksum = add_bytes(self.totals.checksum, &self.chunk);
    }
}

/// Takes the next line off the front of a text.
fn take_line<'a>(rest: &mut &'a [u8]) -> &'a [u8] {
    let end = memchr::memchr(b'\n', rest).unwrap_or(rest.len());
    let line = &rest[..end];
    *rest = rest.get(end + 1..).unwrap_or(&[]);
    line
}

/// Four letters of a word are about one token. Every other mark is one.
fn count_tokens(text: &[u8]) -> usize {
    let mut tokens = 0;
    let mut letters = 0u32;
    for byte in text {
        let is_letter = byte.is_ascii_alphabetic();
        let is_mark = !is_letter & (*byte != b' ') & (*byte != b'\n');
        tokens += usize::from((is_letter & (letters & 3 == 0)) | is_mark);
        letters = if is_letter { letters + 1 } else { 0 };
    }
    tokens
}

/// Six bytes fit before a remainder is needed.
fn add_bytes(mut checksum: u64, text: &[u8]) -> u64 {
    let (sixes, rest) = text.as_chunks::<6>();
    for [a, b, c, d, e, f] in sixes {
        let [a, b, c, d, e, f] = [a, b, c, d, e, f].map(|byte| *byte as u64);
        let left = (a * 31 + b) * 31 + c;
        let right = (d * 31 + e) * 31 + f;
        checksum = (checksum * 887503681 + left * 29791 + right) % 1000000007;
    }
    for byte in rest {
        checksum = (checksum * 31 + *byte as u64) % 1000000007;
    }
    checksum
}

fn make_words(count: usize, rng: &mut Rng) -> String {
    let words: Vec<&str> = (0..count).map(|_| WORDS[rng.below(16)]).collect();
    words.join(" ")
}

fn make_document(sections: usize, rng: &mut Rng) -> String {
    let mut text = format!("# {}\n\n", make_words(3, rng));
    for _ in 0..sections {
        let level = 1 + rng.below(3);
        text += &"#".repeat(level);
        text += &format!(" {}\n\n", make_words(2, rng));
        for _ in 0..1 + rng.below(5) {
            match rng.below(6) {
                0 => {
                    text += "```python\n";
                    for line in 0..2 + rng.below(12) {
                        text += &if line % 4 == 0 {
                            format!("# {}\n", make_words(4, rng))
                        } else {
                            let name = make_words(1, rng);
                            format!("{name}_{line} = load({})\n", rng.below(1000))
                        };
                    }
                    text += "```\n\n";
                }
                1 => {
                    for _ in 0..2 + rng.below(6) {
                        let words = 3 + rng.below(9);
                        text += &format!("- {}\n", make_words(words, rng));
                    }
                    text += "\n";
                }
                _ => {
                    for sentence in 0..1 + rng.below(9) {
                        if sentence > 0 {
                            // Long paragraphs go over several lines.
                            text += if sentence % 3 == 0 { "\n" } else { " " };
                        }
                        let words = 5 + rng.below(14);
                        text += &make_words(words, rng);
                        text += ".";
                    }
                    text += "\n\n";
                }
            }
        }
    }
    text
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let sections: usize = args.next().unwrap();
    let budget: usize = args.next().unwrap();
    let mut rng = Rng { state: 8801 };
    let mut bytes = 0;
    let mut chunker = Chunker {
        budget,
        limit: 0,
        path: Vec::new(),
        ends: Vec::new(),
        path_tokens: 0,
        texts: Vec::new(),
        first: 0,
        pieces: Vec::new(),
        tokens: 0,
        chunk: Vec::new(),
        totals: Totals::default(),
    };
    for _ in 0..count {
        let document = make_document(sections, &mut rng);
        bytes += document.len();
        chunker.read(&document);
    }
    let Totals {
        chunks,
        tokens,
        longest,
        checksum,
    } = chunker.totals;
    println!(
        "document_chunks documents={count} bytes={bytes} chunks={chunks} tokens={tokens} longest={longest} checksum={checksum}"
    );
}
