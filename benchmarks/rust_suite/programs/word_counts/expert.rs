//! Counts the words of a long text in one pass over its bytes, lowered in place, with
//! hashbrown. Only the five first places are sorted.
use hashbrown::HashMap;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn push_word(text: &mut Vec<u8>, id: i64) {
    let mut left = id as usize;
    loop {
        text.extend_from_slice(STARTS[left % 16].as_bytes());
        text.extend_from_slice(MIDDLES[left / 16 % 8].as_bytes());
        left /= 128;
        if left == 0 {
            return;
        }
    }
}

fn make_text(count: usize, rng: &mut Rng) -> Vec<u8> {
    let mut text = Vec::with_capacity(count * 8);
    for _ in 0..count {
        let id = rng.next();
        let id = id % (1 + rng.next() % 20000);
        let start = text.len();
        let style = rng.next() % 12;
        if style == 2 {
            text.push(b'(');
        }
        push_word(&mut text, id);
        match style {
            0 => text[start..].make_ascii_uppercase(),
            1 => text.push(b','),
            2 => text.push(b')'),
            3 => text.push(b'.'),
            _ => {}
        }
        text.push(if style == 3 { b'\n' } else { b' ' });
    }
    // The last line has no space after it, and is empty when a full stop came last.
    if text.last() == Some(&b' ') {
        text.pop();
    }
    text
}

fn main() {
    let words: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 131 };
    let mut text = make_text(words, &mut rng);
    let bytes = text.len();
    text.make_ascii_lowercase();
    let mut counts: HashMap<&[u8], i64> = HashMap::with_capacity(20000);
    for word in text.split(|byte| !byte.is_ascii_lowercase()) {
        if !word.is_empty() {
            *counts.entry(word).or_insert(0) += 1;
        }
    }
    let once = counts.values().filter(|&&count| count == 1).count();
    let mut ranking: Vec<(i64, &[u8])> =
        counts.iter().map(|(word, count)| (-count, *word)).collect();
    let places = ranking.len().min(5);
    if ranking.len() > 5 {
        ranking.select_nth_unstable(4);
    }
    ranking[..places].sort_unstable();
    let top: Vec<String> = ranking[..places]
        .iter()
        .map(|(count, word)| format!("{}:{}", std::str::from_utf8(word).unwrap(), -count))
        .collect();
    println!(
        "word_counts words={words} bytes={bytes} different={} once={once} top={}",
        ranking.len(),
        top.join(",")
    );
}
