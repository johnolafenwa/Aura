//! Makes the corpus of the benchmark from a seed.

use crate::corpus::write_document;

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
const SEPARATORS: [&str; 6] = [" ", "  ", "\t", "\u{a0}", "\r\n", " \n\n\n "];
const JUNK: [&str; 8] = ["#", "$", "%", "--", "==", "|", "+", "@"];
const POOL: usize = 4000;

/// The MINSTD random number generator.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0 * 48271 % 2_147_483_647;
        (self.0 % limit as u64) as usize
    }

    fn choose<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

struct Generator {
    random: Random,
    pool: Vec<String>,
}

impl Generator {
    fn new() -> Self {
        let mut random = Random(20_261_231);
        let pool = (0..POOL)
            .map(|index| {
                if index % 97 == 0 {
                    FOREIGN[index / 97 % 7].to_string()
                } else {
                    word(&mut random)
                }
            })
            .collect();
        Generator { random, pool }
    }

    fn below(&mut self, limit: usize) -> usize {
        self.random.below(limit)
    }

    fn pick(&mut self) -> &str {
        let limit = 1 + self.below(POOL);
        let index = self.below(limit);
        &self.pool[index]
    }

    fn sentence(&mut self) -> String {
        let mut out = String::new();
        for place in 0..3 + self.below(12) {
            if place > 0 {
                out.push_str(if self.below(12) == 0 { ", " } else { " " });
            }
            let start = out.len();
            if self.below(30) == 0 {
                out.push_str(&self.below(100_000).to_string());
            } else {
                out.push_str(self.pick());
            }
            if place == 0 && out.is_char_boundary(start + 1) {
                out[start..start + 1].make_ascii_uppercase();
            }
        }
        out.push(match self.below(10) {
            0 => '?',
            1 => '!',
            _ => '.',
        });
        out
    }

    fn prose(&mut self) -> String {
        let mut out = String::new();
        for place in 0..1 + self.below(6) {
            if place > 0 {
                out.push_str(if self.below(4) == 0 { "\n\n" } else { " " });
            }
            out.push_str(&self.sentence());
        }
        out
    }

    fn messy(&mut self) -> String {
        let mut out = "  ".to_string();
        for place in 0..8 + self.below(20) {
            if place > 0 {
                out.push_str(self.random.choose(&SEPARATORS));
            }
            let start = out.len();
            out.push_str(self.pick());
            if self.below(5) == 0 {
                out[start..].make_ascii_uppercase();
            }
        }
        out + ". \n"
    }

    fn junk(&mut self) -> String {
        let mut out = String::new();
        for place in 0..10 + self.below(30) {
            if place > 0 {
                out.push(' ');
            }
            out.push_str(self.random.choose(&JUNK));
            out.push_str(&self.below(1000).to_string());
        }
        out
    }

    fn text(&mut self, kind: usize, texts: &[String]) -> String {
        match kind {
            70..=77 => self.messy(),
            78..=83 if !texts.is_empty() => texts[self.below(texts.len())].clone(),
            84..=88 if !texts.is_empty() => {
                let copied = &texts[self.below(texts.len())];
                format!("{copied} {}", self.pick())
            }
            89..=92 => {
                let count = 1 + self.below(3);
                let words: Vec<String> = (0..count).map(|_| self.pick().to_string()).collect();
                words.join(" ")
            }
            93..=95 => self.junk(),
            96 | 97 => [self.sentence(), self.sentence()].join("<|endoftext|>"),
            98 => {
                let first = self.sentence();
                format!("\u{7}\u{feff}{first}\u{200b}{}", self.sentence())
            }
            _ => self.prose(),
        }
    }
}

fn word(random: &mut Random) -> String {
    let mut out = String::new();
    for _ in 0..1 + random.below(3) {
        out.push_str(random.choose(&ONSETS));
        out.push_str(random.choose(&VOWELS));
    }
    out + random.choose(&CODAS)
}

/// A corpus file of `lines` lines, a few of them not documents.
pub fn corpus(lines: usize) -> String {
    let mut generator = Generator::new();
    let mut texts = Vec::new();
    let mut out = String::new();
    for _ in 0..lines {
        let kind = generator.below(100);
        if kind == 99 {
            if generator.below(2) == 0 {
                out.push_str(&format!("{{\"text\": \"{}\n", generator.sentence()));
            } else {
                out.push_str(&format!("{{\"title\": \"{}\"}}\n", generator.sentence()));
            }
            continue;
        }
        let text = generator.text(kind, &texts);
        write_document(&mut out, &text);
        texts.push(text);
    }
    out
}
