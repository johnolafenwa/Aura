//! Finds the ten texts that fit a few search words best, as the keyword half of a search
//! engine does: it lists the texts of each word, and rare words count more (BM25).
//!
//! A word with a minus in front must not be in the text. Words are read in place, the
//! part of a score that a text and its length decide is worked out once, and the scores
//! of a question go to one list with a place for each text.
use hashbrown::HashMap;

const TOP: usize = 10;
const SYLLABLES: [&str; 10] = [
    "ka", "lo", "mi", "ter", "su", "ne", "vol", "ri", "da", "phe",
];
/// How fast more of the same word stops to help, and how much long texts lose.
const REPEAT: f64 = 1.2;
const LENGTH: f64 = 0.75;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Posting {
    text: u32,
    count: u32,
}

/// A text and its score for a word, without the part that is the same for all texts.
struct Share {
    text: u32,
    score: f64,
}

struct Index {
    words: HashMap<String, u32>,
    /// The first share of each word. One more number ends the last word.
    starts: Vec<u32>,
    shares: Vec<Share>,
    /// The part of a score that depends on the word alone.
    rarities: Vec<f64>,
    word_count: usize,
}

/// Lists with a place for each text that every question uses again.
struct Scores {
    scores: Vec<f64>,
    touched: Vec<u32>,
    banned: Vec<bool>,
}

impl Index {
    fn new(texts: &[String]) -> Self {
        let mut words: HashMap<String, u32> = HashMap::new();
        let mut postings: Vec<Vec<Posting>> = Vec::new();
        let mut lengths = Vec::with_capacity(texts.len());
        let mut buffer = String::new();
        for (text, content) in texts.iter().enumerate() {
            let text = text as u32;
            let mut length = 0;
            for word in split_words(content, &mut buffer) {
                length += 1;
                let id = match words.get(word) {
                    Some(id) => *id as usize,
                    None => {
                        words.insert(word.to_string(), postings.len() as u32);
                        postings.push(Vec::new());
                        postings.len() - 1
                    }
                };
                match postings[id].last_mut() {
                    Some(last) if last.text == text => last.count += 1,
                    _ => postings[id].push(Posting { text, count: 1 }),
                }
            }
            lengths.push(length);
        }
        let word_count: usize = lengths.iter().sum();
        let count = texts.len() as f64;
        let average = word_count as f64 / count;
        let limits: Vec<f64> = lengths
            .iter()
            .map(|length| REPEAT * (1.0 - LENGTH + LENGTH * (*length as f64 / average)))
            .collect();
        let mut starts = vec![0];
        let mut shares = Vec::with_capacity(postings.iter().map(Vec::len).sum());
        let mut rarities = Vec::with_capacity(postings.len());
        for postings in &postings {
            shares.extend(postings.iter().map(|posting| {
                let times = posting.count as f64;
                let score = times * (REPEAT + 1.0) / (times + limits[posting.text as usize]);
                Share {
                    text: posting.text,
                    score,
                }
            }));
            starts.push(shares.len() as u32);
            let texts = postings.len() as f64;
            rarities.push((1.0 + (count - texts + 0.5) / (texts + 0.5)).ln());
        }
        Self {
            words,
            starts,
            shares,
            rarities,
            word_count,
        }
    }

    fn shares(&self, id: usize) -> &[Share] {
        &self.shares[self.starts[id] as usize..self.starts[id + 1] as usize]
    }

    /// Leaves the best texts with their scores in best, best first.
    fn search(
        &self,
        question: &str,
        buffer: &mut String,
        lists: &mut Scores,
        best: &mut Vec<(f64, usize)>,
    ) {
        let Scores {
            scores,
            touched,
            banned,
        } = lists;
        let mut banned_words = Vec::new();
        for word in split_words(question, buffer) {
            if let Some(name) = word.strip_prefix('-') {
                if let Some(id) = self.words.get(name) {
                    let shares = self.shares(*id as usize);
                    shares
                        .iter()
                        .for_each(|share| banned[share.text as usize] = true);
                    banned_words.push(shares);
                }
                continue;
            }
            let Some(id) = self.words.get(word) else {
                continue;
            };
            let rarity = self.rarities[*id as usize];
            for share in self.shares(*id as usize) {
                let score = &mut scores[share.text as usize];
                if *score == 0.0 {
                    touched.push(share.text);
                }
                *score += rarity * share.score;
            }
        }
        best.clear();
        for text in touched.drain(..) {
            let text = text as usize;
            let score = std::mem::take(&mut scores[text]);
            let can_win = best.len() < TOP || score >= best[TOP - 1].0;
            if can_win && !banned[text] {
                offer(best, score, text);
            }
        }
        for share in banned_words.into_iter().flatten() {
            banned[share.text as usize] = false;
        }
    }
}

/// Keeps the highest scores in order. The lower number wins when two are equal.
fn offer(best: &mut Vec<(f64, usize)>, score: f64, text: usize) {
    let is_before = |other: &(f64, usize)| (-other.0, other.1) < (-score, text);
    if best.len() == TOP && is_before(&best[TOP - 1]) {
        return;
    }
    let place = best.partition_point(is_before);
    best.insert(place, (score, text));
    best.truncate(TOP);
}

/// The words in small letters. The buffer holds the text without its marks.
fn split_words<'a>(text: &str, buffer: &'a mut String) -> impl Iterator<Item = &'a str> {
    buffer.clear();
    let letters = text.bytes().filter(|byte| !matches!(byte, b',' | b'.'));
    buffer.extend(letters.map(|byte| byte.to_ascii_lowercase() as char));
    buffer.split(' ')
}

/// Low numbers give short words.
fn make_word(number: usize) -> String {
    let mut word = SYLLABLES[number % 10].to_string();
    let mut rest = number / 10;
    while rest > 0 {
        word += SYLLABLES[rest % 10];
        rest /= 10;
    }
    word
}

/// Few words are common and most are rare.
fn pick_word(words: usize, rng: &mut Rng) -> String {
    let chance = rng.next() % 100000;
    make_word(chance * chance / 100000 * chance / 100000 * words / 100000)
}

fn make_text(words: usize, rng: &mut Rng) -> String {
    let mut text = String::new();
    for sentence in 0..2 + rng.next() % 8 {
        if sentence > 0 {
            text += " ";
        }
        for i in 0..4 + rng.next() % 12 {
            let word = pick_word(words, rng);
            if i == 0 {
                text += &word[..1].to_uppercase();
                text += &word[1..];
            } else {
                text += if rng.next().is_multiple_of(8) {
                    ", "
                } else {
                    " "
                };
                text += &word;
            }
        }
        text += ".";
    }
    text
}

/// Takes a few words from a text.
fn make_question(text: &str, words: usize, rng: &mut Rng) -> String {
    let mut buffer = String::new();
    let known: Vec<&str> = split_words(text, &mut buffer).collect();
    let mut parts: Vec<String> = (0..2 + rng.next() % 3)
        .map(|_| known[rng.next() % known.len()].to_string())
        .collect();
    if rng.next().is_multiple_of(3) {
        parts.push(format!("-{}", pick_word(words, rng)));
    }
    parts.join(" ")
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let words: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8501 };
    let texts: Vec<String> = (0..count).map(|_| make_text(words, &mut rng)).collect();
    let index = Index::new(&texts);
    let mut buffer = String::new();
    let mut lists = Scores {
        scores: vec![0.0; count],
        touched: Vec::new(),
        banned: vec![false; count],
    };
    let mut best = Vec::with_capacity(TOP + 1);
    let mut found = 0;
    let mut results = 0;
    let mut sum = 0.0;
    let mut checksum = 0;
    for _ in 0..question_count {
        let source = rng.next() % count;
        let question = make_question(&texts[source], words, &mut rng);
        index.search(&question, &mut buffer, &mut lists, &mut best);
        results += best.len();
        for (score, text) in &best {
            sum += score;
            checksum = (checksum * 31 + *text) % 1000000007;
            found += usize::from(*text == source);
        }
    }
    println!(
        "bm25_search texts={count} words={} different={} questions={question_count} found={found} results={results} sum={sum:.4} checksum={checksum}",
        index.word_count,
        index.words.len()
    );
}
