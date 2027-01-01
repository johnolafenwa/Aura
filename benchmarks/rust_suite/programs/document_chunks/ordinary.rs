//! Cuts Markdown documents into overlapping chunks for a search index. A chunk stays in
//! one section, keeps to a number of tokens and starts with the headings above it.
//!
//! Long paragraphs are cut between sentences and long code between lines. The first
//! sentences of a chunk repeat the end of the one before.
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Items,
    Code,
}

/// Lines that belong together.
struct Block<'a> {
    kind: Kind,
    lines: Vec<&'a str>,
}

struct Section<'a> {
    /// The headings above the text, from the highest to the lowest.
    path: String,
    blocks: Vec<Block<'a>>,
}

/// The smallest part that a chunk takes, such as a sentence.
#[derive(Clone)]
struct Piece {
    /// What stands between this piece and the one before it in the same chunk.
    gap: &'static str,
    text: String,
    tokens: usize,
    can_repeat: bool,
}

impl Piece {
    fn new(gap: &'static str, text: String, can_repeat: bool) -> Self {
        let tokens = count_tokens(&text);
        Self {
            gap,
            text,
            tokens,
            can_repeat,
        }
    }
}

struct Chunk {
    text: String,
    tokens: usize,
}

/// Reads headings, paragraphs, lists and code. A # in code is not a heading.
fn parse(text: &str) -> Vec<Section<'_>> {
    let mut sections = Vec::new();
    let mut path: Vec<&str> = Vec::new();
    let mut blocks = Vec::new();
    let mut lines = Vec::new();
    let mut kind = Kind::Text;
    for line in text.split('\n') {
        if kind == Kind::Code {
            lines.push(line);
            if line == "```" {
                blocks.push(Block {
                    kind,
                    lines: std::mem::take(&mut lines),
                });
                kind = Kind::Text;
            }
            continue;
        }
        let is_heading = line.starts_with('#');
        let is_code = line.starts_with("```");
        if (is_heading || is_code || line.is_empty()) && !lines.is_empty() {
            blocks.push(Block {
                kind,
                lines: std::mem::take(&mut lines),
            });
        }
        if is_heading {
            if !blocks.is_empty() {
                sections.push(Section {
                    path: path.join(" > "),
                    blocks: std::mem::take(&mut blocks),
                });
            }
            let title = line.trim_start_matches('#');
            path.truncate(line.len() - title.len() - 1);
            path.push(&title[1..]);
        } else if is_code {
            kind = Kind::Code;
            lines.push(line);
        } else if !line.is_empty() {
            kind = if line.starts_with("- ") {
                Kind::Items
            } else {
                Kind::Text
            };
            lines.push(line);
        }
    }
    if !lines.is_empty() {
        blocks.push(Block { kind, lines });
    }
    if !blocks.is_empty() {
        sections.push(Section {
            path: path.join(" > "),
            blocks,
        });
    }
    sections
}

/// Four letters of a word are about one token. Every other mark is one.
fn count_tokens(text: &str) -> usize {
    let mut tokens = 0;
    let mut letters = 0;
    for byte in text.bytes() {
        if byte.is_ascii_alphabetic() {
            tokens += usize::from(letters % 4 == 0);
            letters += 1;
        } else {
            letters = 0;
            tokens += usize::from(byte != b' ' && byte != b'\n');
        }
    }
    tokens
}

/// Cuts code between lines when it is too long. Each part gets its own marks.
fn split_code(lines: &[&str], budget: usize) -> Vec<Piece> {
    let whole = Piece::new("\n\n", lines.join("\n"), false);
    if whole.tokens <= budget {
        return vec![whole];
    }
    let marks = count_tokens(lines[0]) + 3;
    let mut pieces = Vec::new();
    let mut part = vec![lines[0]];
    let mut tokens = marks;
    for line in &lines[1..lines.len() - 1] {
        let more = count_tokens(line);
        if tokens + more > budget && part.len() > 1 {
            part.push("```");
            pieces.push(Piece::new("\n\n", part.join("\n"), false));
            part = vec![lines[0]];
            tokens = marks;
        }
        part.push(line);
        tokens += more;
    }
    part.push("```");
    pieces.push(Piece::new("\n\n", part.join("\n"), false));
    pieces
}

fn split_block(block: &Block, budget: usize) -> Vec<Piece> {
    match block.kind {
        Kind::Code => split_code(&block.lines, budget),
        Kind::Items => block
            .lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let gap = if i == 0 { "\n\n" } else { "\n" };
                Piece::new(gap, line.to_string(), true)
            })
            .collect(),
        Kind::Text => {
            let text = block.lines.join(" ");
            let mut pieces = Vec::new();
            let mut start = 0;
            while start < text.len() {
                let end = text[start..]
                    .find(". ")
                    .map_or(text.len(), |place| start + place + 1);
                let gap = if start == 0 { "\n\n" } else { " " };
                pieces.push(Piece::new(gap, text[start..end].to_string(), true));
                start = end + 1;
            }
            pieces
        }
    }
}

/// Puts the headings and pieces together.
fn make_chunk(path: &str, pieces: &[Piece]) -> Chunk {
    let mut text = path.to_string();
    let mut tokens = count_tokens(path);
    for (i, piece) in pieces.iter().enumerate() {
        text += if i == 0 { "\n\n" } else { piece.gap };
        text += &piece.text;
        tokens += piece.tokens;
    }
    Chunk { text, tokens }
}

/// Fills chunks with the pieces of one section.
fn split_section(section: &Section, budget: usize, overlap: usize, chunks: &mut Vec<Chunk>) {
    let limit = budget - count_tokens(&section.path);
    let mut held: Vec<Piece> = Vec::new();
    let mut tokens = 0;
    for block in &section.blocks {
        for piece in split_block(block, limit) {
            if tokens + piece.tokens > limit && !held.is_empty() {
                chunks.push(make_chunk(&section.path, &held));
                // The last pieces come again if there is room for them.
                let room = overlap.min(limit.saturating_sub(piece.tokens));
                let mut first = held.len();
                tokens = 0;
                while first > 0
                    && held[first - 1].can_repeat
                    && tokens + held[first - 1].tokens <= room
                {
                    first -= 1;
                    tokens += held[first].tokens;
                }
                held.drain(..first);
            }
            tokens += piece.tokens;
            held.push(piece);
        }
    }
    if !held.is_empty() {
        chunks.push(make_chunk(&section.path, &held));
    }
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
    let mut chunk_count = 0;
    let mut tokens = 0;
    let mut longest = 0;
    let mut checksum = 0;
    for _ in 0..count {
        let document = make_document(sections, &mut rng);
        bytes += document.len();
        let mut chunks = Vec::new();
        for section in parse(&document) {
            split_section(&section, budget, budget / 5, &mut chunks);
        }
        for chunk in &chunks {
            chunk_count += 1;
            tokens += chunk.tokens;
            longest = longest.max(chunk.tokens);
            for byte in chunk.text.bytes() {
                checksum = (checksum * 31 + byte as usize) % 1000000007;
            }
        }
    }
    println!(
        "document_chunks documents={count} bytes={bytes} chunks={chunk_count} tokens={tokens} longest={longest} checksum={checksum}"
    );
}
