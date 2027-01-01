//! Picks the web pages worth training a language model on, with the rules of Gopher and C4.
//!
//! One pass over the bytes finds words and lines and counts what the rules ask for. Words
//! and lines become 64-bit hashes, and repeats are counted in flat tables that are reused.
use std::collections::BTreeMap;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const STOP_WORDS: [&str; 8] = ["the", "of", "and", "to", "that", "with", "have", "be"];

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_words(rng: &mut Rng) -> Vec<String> {
    let mut words: Vec<String> = STOP_WORDS.map(String::from).into();
    for _ in 0..3000 {
        let mut word = String::new();
        for _ in 0..1 + rng.next() % 3 {
            let r = rng.next();
            word += STARTS[r % 16];
            word += MIDDLES[r / 16 % 8];
        }
        words.push(word);
    }
    words
}

/// One word in four is a stop word. Early words of the rest are common.
fn phrase(words: &[String], count: usize, rng: &mut Rng) -> String {
    let mut text = String::with_capacity(count * 8);
    for i in 0..count {
        if i > 0 {
            text.push(' ');
        }
        let among = if rng.next().is_multiple_of(4) {
            8
        } else {
            1 + rng.next() % words.len()
        };
        text += &words[rng.next() % among];
    }
    text
}

fn make_prose(words: &[String], rng: &mut Rng) -> String {
    let mut lines = Vec::new();
    for _ in 0..3 + rng.next() % 12 {
        let style = rng.next() % 12;
        let text = phrase(words, 6 + rng.next() % 20, rng);
        let line = text[..1].to_uppercase() + &text[1..];
        lines.push(match style {
            0 => "Home - About - Contact".to_string(),
            1 => "Please enable JavaScript to use this page.".to_string(),
            2 => "Read our Terms of Use before you post here.".to_string(),
            3 => line,
            4 => format!("  {line}?"),
            5 => String::new(),
            _ => format!("{line}. {}.", phrase(words, 8, rng)),
        });
    }
    lines.join("\n")
}

fn make_page(words: &[String], rng: &mut Rng) -> String {
    let style = rng.next() % 16;
    if style == 0 {
        return phrase(words, 20, rng) + ".";
    }
    if style > 8 {
        return make_prose(words, rng);
    }
    let repeated = phrase(words, 7, rng);
    let mut lines = Vec::new();
    for i in 0..20 + rng.next() % 20 {
        let text = phrase(words, 5, rng);
        lines.push(match style {
            1 => format!("- {text}"),
            2 => format!("if ({text}) {{ return {i}; }}"),
            3 => {
                let (first, second) = (rng.next() % 1000, rng.next() % 1000);
                format!("{first} {second} 17.5 total {}", rng.next() % 100)
            }
            4 => format!("{repeated} {}.", i % 7),
            5 if i % 2 == 0 => format!("{repeated}."),
            6 if i % 2 == 0 => format!("{text}..."),
            5 | 6 => format!("{text}."),
            7 => format!("#{text} #new"),
            _ => format!("buy now {text} buy now."),
        });
    }
    lines.join("\n")
}

const MIX: u64 = 0x9E3779B97F4A7C15;

fn mix(hash: u64, value: u64) -> u64 {
    let mixed = (hash.rotate_left(23) ^ value) as u128 * MIX as u128;
    mixed as u64 ^ (mixed >> 64) as u64
}

fn hash(text: &[u8]) -> u64 {
    let (blocks, rest) = text.as_chunks::<8>();
    let mut hash = text.len() as u64;
    for block in blocks {
        hash = mix(hash, u64::from_le_bytes(*block));
    }
    let last = rest.iter().fold(0, |last, byte| last << 8 | *byte as u64);
    mix(hash ^ MIX, last)
}

/// Counts equal hashes. A slot belongs to the page that wrote it last.
struct Counter {
    slots: Vec<(u64, u32, u32)>,
    page: u32,
}

impl Counter {
    fn new() -> Counter {
        Counter {
            slots: vec![(0, 0, 0); 1024],
            page: 0,
        }
    }

    fn start(&mut self, most: usize) {
        self.page += 1;
        if self.slots.len() < most * 2 {
            self.slots = vec![(0, 0, 0); (most * 2).next_power_of_two()];
        }
    }

    /// Returns how often the hash has come up on this page.
    fn add(&mut self, hash: u64) -> u32 {
        let mask = self.slots.len() - 1;
        let mut at = hash as usize & mask;
        loop {
            let slot = &mut self.slots[at];
            if slot.1 != self.page {
                *slot = (hash, self.page, 1);
                return 1;
            }
            if slot.0 == hash {
                slot.2 += 1;
                return slot.2;
            }
            at = (at + 1) & mask;
        }
    }
}

struct Line {
    start: usize,
    end: usize,
    words: u32,
    cut_off: bool,
}

struct Judge {
    counter: Counter,
    words: Vec<u64>,
    lines: Vec<Line>,
    text: Vec<u8>,
}

fn share_above(part: usize, total: usize, limit: f64) -> bool {
    part as f64 > total as f64 * limit
}

fn contains_ignoring_case(line: &[u8], first: u8, word: &[u8]) -> bool {
    memchr::memchr2_iter(first, first.to_ascii_uppercase(), line).any(|at| {
        line.get(at..at + word.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(word))
    })
}

fn is_stop_word(word: &[u8]) -> bool {
    word.len() <= 4 && (STOP_WORDS.iter()).any(|stop| stop.as_bytes().eq_ignore_ascii_case(word))
}

impl Judge {
    /// Returns the rule that drops the page, or leaves the cleaned text in `text`.
    fn judge(&mut self, page: &str) -> Option<&'static str> {
        let bytes = page.as_bytes();
        self.words.clear();
        self.lines.clear();
        let (mut letters, mut with_letter, mut stop_words) = (0, 0, 0);
        let (mut symbols, mut bullets, mut cut_off) = (0, 0, 0);
        let mut from = 0;
        for to in memchr::memchr_iter(b'\n', bytes).chain([bytes.len()]) {
            let (mut start, mut end, mut words) = (usize::MAX, 0, 0);
            let mut at = from;
            while at < to {
                if bytes[at] == b' ' {
                    at += 1;
                    continue;
                }
                let first = at;
                let mut has_letter = false;
                let mut points = 0;
                while at < to && bytes[at] != b' ' {
                    let byte = bytes[at];
                    has_letter |= byte.is_ascii_alphabetic();
                    letters += (byte & 0xC0 != 0x80) as usize;
                    symbols += (byte == b'#') as usize;
                    symbols += (byte == 0xE2 && bytes[at..].starts_with("…".as_bytes())) as usize;
                    points = if byte == b'.' { points + 1 } else { 0 };
                    if points == 3 {
                        symbols += 1;
                        points = 0;
                    }
                    at += 1;
                }
                let word = &bytes[first..at];
                self.words.push(hash(word));
                with_letter += has_letter as usize;
                stop_words += is_stop_word(word) as usize;
                words += 1;
                start = start.min(first);
                end = at;
            }
            from = to + 1;
            if words == 0 {
                continue;
            }
            let line = &bytes[start..end];
            let is_cut_off = line.ends_with(b"...") || line.ends_with("…".as_bytes());
            bullets += (line.starts_with(b"- ") || line.starts_with(b"* ")) as usize;
            cut_off += is_cut_off as usize;
            self.lines.push(Line {
                start,
                end,
                words,
                cut_off: is_cut_off,
            });
        }
        let (words, lines) = (self.words.len(), self.lines.len());
        if words < 50 {
            return Some("short");
        }
        if letters < words * 3 || letters > words * 10 {
            return Some("word_length");
        }
        if share_above(symbols, words, 0.1) {
            return Some("symbols");
        }
        if share_above(bullets, lines, 0.9) {
            return Some("bullets");
        }
        if share_above(cut_off, lines, 0.3) {
            return Some("ellipsis");
        }
        if !share_above(with_letter, words, 0.8) {
            return Some("numbers");
        }
        if stop_words < 2 {
            return Some("stop_words");
        }
        if let Some(reason) = self.failed_repetition(bytes) {
            return Some(reason);
        }
        if memchr::memchr(b'{', bytes).is_some() {
            return Some("code");
        }
        self.clean(bytes);
        let sentences = memchr::memchr3_iter(b'.', b'?', b'!', &self.text).count();
        (sentences < 5).then_some("few_sentences")
    }

    fn failed_repetition(&mut self, bytes: &[u8]) -> Option<&'static str> {
        let (words, lines) = (self.words.len(), self.lines.len());
        self.counter.start(words);
        let repeated = (self.lines.iter())
            .filter(|line| self.counter.add(hash(&bytes[line.start..line.end])) > 1)
            .count();
        if share_above(repeated, lines, 0.3) {
            return Some("repeated_lines");
        }
        self.counter.start(words);
        let most = (self.words.windows(2))
            .map(|pair| self.counter.add(mix(pair[0], pair[1])))
            .max();
        let most = most.unwrap_or(0) as usize;
        if share_above(most, words, 0.05) {
            return Some("repeated_words");
        }
        self.counter.start(words);
        let repeated = (self.words.windows(5))
            .filter(|run| {
                self.counter
                    .add(run.iter().fold(0, |hash, word| mix(hash, *word)))
                    > 1
            })
            .count();
        share_above(repeated, words, 0.3).then_some("repeated_runs")
    }

    fn clean(&mut self, bytes: &[u8]) {
        self.text.clear();
        for line in &self.lines {
            let text = &bytes[line.start..line.end];
            if line.words >= 5
                && !line.cut_off
                && matches!(text[text.len() - 1], b'.' | b'?' | b'!')
                && !contains_ignoring_case(text, b'j', b"javascript")
                && !contains_ignoring_case(text, b't', b"terms of use")
            {
                if !self.text.is_empty() {
                    self.text.push(b'\n');
                }
                self.text.extend_from_slice(text);
            }
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 349 };
    let words = make_words(&mut rng);
    let pages: Vec<String> = (0..count).map(|_| make_page(&words, &mut rng)).collect();
    let size: usize = pages.iter().map(String::len).sum();
    let (mut kept, mut kept_size, mut checksum) = (0, 0, 0);
    let mut dropped: BTreeMap<&str, usize> = BTreeMap::new();
    let mut judge = Judge {
        counter: Counter::new(),
        words: Vec::new(),
        lines: Vec::new(),
        text: Vec::new(),
    };
    for page in &pages {
        if let Some(reason) = judge.judge(page) {
            *dropped.entry(reason).or_insert(0) += 1;
            continue;
        }
        kept += 1;
        kept_size += judge.text.len();
        for byte in &judge.text {
            checksum = (checksum * 31 + *byte as u64) % 1000000007;
        }
    }
    let reasons: Vec<String> = (dropped.iter())
        .map(|(reason, times)| format!("{reason}:{times}"))
        .collect();
    println!(
        "quality_filter pages={count} bytes={size} kept={kept} kept_bytes={kept_size} dropped={} checksum={checksum}",
        reasons.join(",")
    );
}
