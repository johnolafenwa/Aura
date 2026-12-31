//! Makes the corpus of the benchmark from a seed.
//!
//! The lines are made as the file holds them, in blocks. Nothing but a few
//! known pieces needs an escape, so texts are only ever kept escaped, and a
//! copy of an earlier text is a copy of a part of the file.

use crate::corpus::BLOCK_BYTES;
use crate::files::Piece;

const ONSETS: [&str; 27] = [
    "", "b", "br", "c", "ch", "d", "f", "g", "gr", "h", "j", "k", "l", "m", "n", "p", "pl", "r",
    "s", "sh", "st", "t", "th", "tr", "v", "w", "z",
];
const VOWELS: [&str; 12] = [
    "a", "e", "i", "o", "u", "ai", "ea", "ou", "y", "é", "ö", "ü",
];
const CODAS: [&str; 12] = ["", "", "n", "r", "s", "t", "l", "nd", "ng", "st", "ck", "x"];
const FOREIGN: [&str; 7] = [
    "東京",
    "日本語",
    "москва",
    "привет",
    "Ελλάδα",
    "naïve",
    "😀",
];
/// These are escaped.
const SEPARATORS: [&str; 6] = [" ", "  ", "\\t", "\u{a0}", "\\r\\n", " \\n\\n\\n "];
const JUNK: [&str; 8] = ["#", "$", "%", "--", "==", "|", "+", "@"];
const POOL: u32 = 4000;
const MODULUS: u64 = 2_147_483_647;

/// Lanes of random numbers that are made at once.
const LANES: usize = 16;
const DRAWN: usize = 256 * LANES;

/// `left * right` modulo 2^31 - 1, for factors below that.
const fn times(left: u32, right: u32) -> u32 {
    // 2^31 is 1 modulo 2^31 - 1, so the high bits fold onto the low ones.
    let product = left as u64 * right as u64;
    let folded = ((product & MODULUS) + (product >> 31)) as u32;
    let reduced = folded.wrapping_sub(MODULUS as u32);
    if folded < reduced {
        folded
    } else {
        reduced
    }
}

/// 48271 to the power of `LANES`: what takes a state that many steps on.
const LEAP: u32 = {
    let mut power = 1;
    let mut step = 0;
    while step < LANES {
        power = times(power, 48271);
        step += 1;
    }
    power
};

/// The MINSTD random number generator. It draws many numbers ahead, which the
/// compiler turns into vector code.
struct Random {
    drawn: Box<[u32; DRAWN]>,
    at: usize,
}

#[multiversion::multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn draw(drawn: &mut [u32; DRAWN]) {
    let (lanes, _) = drawn.as_chunks_mut::<LANES>();
    let mut last = lanes[lanes.len() - 1];
    for lane in lanes {
        for (state, last) in lane.iter_mut().zip(&mut last) {
            *last = times(*last, LEAP);
            *state = *last;
        }
    }
}

impl Random {
    fn new(seed: u32) -> Self {
        let mut drawn = Box::new([0; DRAWN]);
        let mut state = seed;
        for number in drawn.iter_mut() {
            state = times(state, 48271);
            *number = state;
        }
        Random { drawn, at: 0 }
    }

    #[inline(always)]
    fn next(&mut self) -> u32 {
        if self.at == DRAWN {
            draw(&mut self.drawn);
            self.at = 0;
        }
        let number = self.drawn[self.at];
        self.at += 1;
        number
    }

    #[inline(always)]
    fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    #[inline(always)]
    fn choose<'a>(&mut self, items: &[&'a str]) -> &'a [u8] {
        items[self.below(items.len() as u32) as usize].as_bytes()
    }
}

fn push_decimal(out: &mut Vec<u8>, value: u32) {
    let mut digits = [0u8; 10];
    let mut at = digits.len();
    let mut rest = value;
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    out.extend_from_slice(&digits[at..]);
}

/// A short piece of text, which is copied as a whole block.
#[derive(Clone, Copy)]
struct Word {
    bytes: [u8; 16],
    length: usize,
}

impl Word {
    const fn new(text: &[u8]) -> Self {
        let mut bytes = [0; 16];
        let mut at = 0;
        while at < text.len() {
            bytes[at] = text[at];
            at += 1;
        }
        Word {
            bytes,
            length: text.len(),
        }
    }

    #[inline(always)]
    fn append_to(&self, out: &mut Vec<u8>) {
        let end = out.len() + self.length;
        out.extend_from_slice(&self.bytes);
        out.truncate(end);
    }
}

/// What stands between two words of a sentence.
const GAPS: [Word; 2] = [Word::new(b" "), Word::new(b", ")];

/// Where the inside of the JSON string of an earlier text is.
#[derive(Clone, Copy)]
struct Place {
    block: u32,
    start: u32,
    end: u32,
}

struct Generator {
    random: Random,
    pool: Vec<Word>,
    blocks: Vec<Piece>,
    texts: Vec<Place>,
    /// The block that is being made.
    out: Vec<u8>,
}

impl Generator {
    fn new() -> Self {
        let mut random = Random::new(20_261_231);
        let pool = (0..POOL as usize)
            .map(|index| {
                if index % 97 == 0 {
                    return Word::new(FOREIGN[index / 97 % 7].as_bytes());
                }
                let mut word = Vec::new();
                for _ in 0..1 + random.below(3) {
                    word.extend_from_slice(random.choose(&ONSETS));
                    word.extend_from_slice(random.choose(&VOWELS));
                }
                word.extend_from_slice(random.choose(&CODAS));
                Word::new(&word)
            })
            .collect();
        Generator {
            random,
            pool,
            blocks: Vec::new(),
            texts: Vec::new(),
            out: Vec::new(),
        }
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.random.below(limit)
    }

    fn push(&mut self, piece: &str) {
        self.out.extend_from_slice(piece.as_bytes());
    }

    fn pick(&mut self) {
        let limit = 1 + self.below(POOL);
        let index = self.below(limit) as usize;
        self.pool[index].append_to(&mut self.out);
    }

    fn sentence(&mut self) {
        for place in 0..3 + self.below(12) {
            if place > 0 {
                let comma = usize::from(self.below(12) == 0);
                GAPS[comma].append_to(&mut self.out);
            }
            let start = self.out.len();
            if self.below(30) == 0 {
                let value = self.below(100_000);
                push_decimal(&mut self.out, value);
            } else {
                self.pick();
            }
            if place == 0 {
                self.out[start].make_ascii_uppercase();
            }
        }
        let end = match self.below(10) {
            0 => "?",
            1 => "!",
            _ => ".",
        };
        self.push(end);
    }

    fn prose(&mut self) {
        for place in 0..1 + self.below(6) {
            if place > 0 {
                let paragraph = self.below(4) == 0;
                self.push(if paragraph { "\\n\\n" } else { " " });
            }
            self.sentence();
        }
    }

    fn messy(&mut self) {
        self.push("  ");
        for place in 0..8 + self.below(20) {
            if place > 0 {
                let separator = self.random.choose(&SEPARATORS);
                self.out.extend_from_slice(separator);
            }
            let start = self.out.len();
            self.pick();
            if self.below(5) == 0 {
                self.out[start..].make_ascii_uppercase();
            }
        }
        self.push(". \\n");
    }

    fn junk(&mut self) {
        for place in 0..10 + self.below(30) {
            if place > 0 {
                self.push(" ");
            }
            let symbol = self.random.choose(&JUNK);
            self.out.extend_from_slice(symbol);
            let value = self.below(1000);
            push_decimal(&mut self.out, value);
        }
    }

    fn copy_earlier(&mut self) {
        let index = self.below(self.texts.len() as u32) as usize;
        let Place { block, start, end } = self.texts[index];
        let range = start as usize..end as usize;
        match self.blocks.get(block as usize) {
            Some(block) => self.out.extend_from_slice(&block[range]),
            None => self.out.extend_from_within(range),
        }
    }

    fn text(&mut self, kind: u32) {
        match kind {
            70..=77 => self.messy(),
            78..=83 if !self.texts.is_empty() => self.copy_earlier(),
            84..=88 if !self.texts.is_empty() => {
                self.copy_earlier();
                self.push(" ");
                self.pick();
            }
            89..=92 => {
                for place in 0..1 + self.below(3) {
                    if place > 0 {
                        self.push(" ");
                    }
                    self.pick();
                }
            }
            93..=95 => self.junk(),
            96 | 97 => {
                self.sentence();
                self.push("<|endoftext|>");
                self.sentence();
            }
            98 => {
                self.push("\\u0007\u{feff}");
                self.sentence();
                self.push("\u{200b}");
                self.sentence();
            }
            _ => self.prose(),
        }
    }

    fn line(&mut self) {
        let kind = self.below(100);
        if kind == 99 {
            if self.below(2) == 0 {
                self.push("{\"text\": \"");
                self.sentence();
                self.push("\n");
            } else {
                self.push("{\"title\": \"");
                self.sentence();
                self.push("\"}\n");
            }
            return;
        }
        self.push("{\"text\":\"");
        let start = self.out.len();
        self.text(kind);
        self.texts.push(Place {
            block: self.blocks.len() as u32,
            start: start as u32,
            end: self.out.len() as u32,
        });
        self.push("\"}\n");
    }
}

/// Makes a corpus file of `lines` lines, a few of them not documents. Its
/// blocks of whole lines go to `share`, which gives them back to read.
pub fn corpus(lines: usize, mut share: impl FnMut(Vec<u8>) -> Piece) {
    let mut generator = Generator::new();
    let room = BLOCK_BYTES + BLOCK_BYTES / 16;
    generator.out.reserve(room);
    for _ in 0..lines {
        generator.line();
        if generator.out.len() >= BLOCK_BYTES {
            let block = std::mem::replace(&mut generator.out, Vec::with_capacity(room));
            generator.blocks.push(share(block));
        }
    }
    if !generator.out.is_empty() {
        share(generator.out);
    }
}
