//! Picks the web pages worth training a language model on, with the rules of Gopher and C4.
//!
//! Pages are dropped when they are too short, repeat themselves, or look like lists,
//! code or tables. Menus and notices are then cut from the pages that are kept.
use std::collections::{BTreeMap, HashMap, HashSet};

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
    let mut text = String::with_capacity(count * 6);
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

/// Whether more than `limit` of `total` things are so.
fn share_above(part: usize, total: usize, limit: f64) -> bool {
    part as f64 > total as f64 * limit
}

/// Gopher's rules about words and lines. Returns the first one that fails.
fn failed_rule(page: &str, words: &[&str], lines: &[&str]) -> Option<&'static str> {
    let count = words.len();
    if count < 50 {
        return Some("short");
    }
    let letters: usize = words.iter().map(|word| word.chars().count()).sum();
    if letters < count * 3 || letters > count * 10 {
        return Some("word_length");
    }
    let symbols =
        page.matches('#').count() + page.matches("...").count() + page.matches('…').count();
    if share_above(symbols, count, 0.1) {
        return Some("symbols");
    }
    let bullets = (lines.iter())
        .filter(|line| line.starts_with("- ") || line.starts_with("* "))
        .count();
    if share_above(bullets, lines.len(), 0.9) {
        return Some("bullets");
    }
    let cut_off = (lines.iter())
        .filter(|line| line.ends_with("...") || line.ends_with('…'))
        .count();
    if share_above(cut_off, lines.len(), 0.3) {
        return Some("ellipsis");
    }
    let with_letter = (words.iter())
        .filter(|word| word.bytes().any(|byte| byte.is_ascii_alphabetic()))
        .count();
    if !share_above(with_letter, count, 0.8) {
        return Some("numbers");
    }
    let stop_words = (words.iter())
        .filter(|word| STOP_WORDS.contains(&word.to_lowercase().as_str()))
        .count();
    if stop_words < 2 {
        return Some("stop_words");
    }
    None
}

/// Gopher's rules about text that repeats itself.
fn failed_repetition(words: &[&str], lines: &[&str]) -> Option<&'static str> {
    let different: HashSet<&&str> = lines.iter().collect();
    if share_above(lines.len() - different.len(), lines.len(), 0.3) {
        return Some("repeated_lines");
    }
    let mut pairs: HashMap<&[&str], usize> = HashMap::new();
    for pair in words.windows(2) {
        *pairs.entry(pair).or_insert(0) += 1;
    }
    let most = pairs.values().max().copied().unwrap_or(0);
    if share_above(most, words.len(), 0.05) {
        return Some("repeated_words");
    }
    let runs: HashSet<&[&str]> = words.windows(5).collect();
    if share_above(words.len() - 4 - runs.len(), words.len(), 0.3) {
        return Some("repeated_runs");
    }
    None
}

/// C4's rules for lines: keep whole sentences, and drop menus and notices.
fn clean(lines: &[&str]) -> String {
    let kept: Vec<&str> = (lines.iter().copied())
        .filter(|line| {
            let lower = line.to_lowercase();
            line.ends_with(['.', '?', '!'])
                && !line.ends_with("...")
                && line.split_whitespace().count() >= 5
                && !lower.contains("javascript")
                && !lower.contains("terms of use")
        })
        .collect();
    kept.join("\n")
}

/// Returns the cleaned text, or the rule that dropped the page.
fn judge(page: &str) -> Result<String, &'static str> {
    let words: Vec<&str> = page.split_whitespace().collect();
    let lines: Vec<&str> = (page.lines().map(str::trim))
        .filter(|line| !line.is_empty())
        .collect();
    if let Some(reason) = failed_rule(page, &words, &lines) {
        return Err(reason);
    }
    if let Some(reason) = failed_repetition(&words, &lines) {
        return Err(reason);
    }
    if page.contains('{') {
        return Err("code");
    }
    let text = clean(&lines);
    if text.matches(['.', '?', '!']).count() < 5 {
        return Err("few_sentences");
    }
    Ok(text)
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 349 };
    let words = make_words(&mut rng);
    let pages: Vec<String> = (0..count).map(|_| make_page(&words, &mut rng)).collect();
    let size: usize = pages.iter().map(String::len).sum();
    let (mut kept, mut kept_size, mut checksum) = (0, 0, 0);
    let mut dropped: BTreeMap<&str, usize> = BTreeMap::new();
    for page in &pages {
        match judge(page) {
            Ok(text) => {
                kept += 1;
                kept_size += text.len();
                for byte in text.bytes() {
                    checksum = (checksum * 31 + byte as u64) % 1000000007;
                }
            }
            Err(reason) => *dropped.entry(reason).or_insert(0) += 1,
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
