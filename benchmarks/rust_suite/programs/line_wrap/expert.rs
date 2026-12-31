//! Lays out paragraphs in lines of equal width in one reused line buffer, from word
//! positions instead of copied words.
const WIDTH: usize = 64;
const WORDS: [&str; 24] = [
    "a",
    "the",
    "of",
    "and",
    "river",
    "mountain",
    "quiet",
    "village",
    "walked",
    "under",
    "bright",
    "morning",
    "nobody",
    "remembered",
    "lantern",
    "between",
    "stories",
    "old",
    "extraordinary",
    "is",
    "we",
    "crossing",
    "bridge",
    "slowly",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Writes the words of `text`, which are one space apart, spread over the whole width.
fn spread_words(line: &mut Vec<u8>, text: &[u8], words: usize) {
    let gaps = words - 1;
    if gaps == 0 {
        line.extend_from_slice(text);
        return;
    }
    let spaces = WIDTH - (text.len() - gaps);
    let (each, extra) = (spaces / gaps, spaces % gaps);
    let mut gap = 0;
    for &byte in text {
        if byte == b' ' {
            gap += 1;
            line.resize(line.len() + each + (gap <= extra) as usize, b' ');
        } else {
            line.push(byte);
        }
    }
}

struct Totals {
    lines: usize,
    checksum: usize,
}

impl Totals {
    fn add(&mut self, line: &[u8], index: usize) {
        let middle = line[line.len() / 2] as usize;
        self.checksum = (self.checksum * 31 + middle * (index + 1) + line.len()) % 1000000007;
        self.lines += 1;
    }
}

fn main() {
    let paragraphs: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 163 };
    let mut totals = Totals {
        lines: 0,
        checksum: 0,
    };
    let mut text: Vec<u8> = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    for number in 0..paragraphs {
        text.clear();
        let quote: &[u8] = if number % 5 == 0 { b"> " } else { b"" };
        // Where the current line starts, and how many words it has.
        let (mut start, mut words, mut index) = (0, 0, 0);
        let count = 40 + rng.next() % 160;
        for at in 0..count {
            let word = WORDS[(rng.next() % 24) as usize].as_bytes();
            let length = word.len() + (at + 1 == count) as usize;
            // `text` ends with a space here, which stands for the gap before this word.
            if text.len() - start + length > WIDTH {
                line.clear();
                line.extend_from_slice(quote);
                spread_words(&mut line, &text[start..text.len() - 1], words);
                totals.add(&line, index);
                index += 1;
                start = text.len();
                words = 0;
            }
            text.extend_from_slice(word);
            text.push(if at + 1 == count { b'.' } else { b' ' });
            words += 1;
        }
        line.clear();
        line.extend_from_slice(quote);
        line.extend_from_slice(&text[start..]);
        totals.add(&line, index);
    }
    println!(
        "line_wrap paragraphs={paragraphs} lines={} checksum={} last={}",
        totals.lines,
        totals.checksum,
        String::from_utf8_lossy(&line)
    );
}
