//! Removes passages of 50 tokens or more that appeared earlier in a training set.
//!
//! A rolling hash moves over every window of 50 tokens. A window whose hash is known
//! is compared with the place it was first seen, and its tokens are dropped if equal.
use std::collections::hash_map::{Entry, HashMap};

const WINDOW: usize = 50;
const SHORTEST: usize = 20;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_tokens(count: usize, rng: &mut Rng) -> Vec<i64> {
    (0..count)
        .map(|_| {
            let token = rng.next();
            (token % (1 + rng.next() % 32000)) as i64
        })
        .collect()
}

/// Some documents hold a notice that many share, and some quote an earlier document.
fn make_documents(count: usize, rng: &mut Rng) -> Vec<Vec<i64>> {
    let notices: Vec<Vec<i64>> = (0..24)
        .map(|_| make_tokens(40 + rng.next() % 160, rng))
        .collect();
    let mut documents: Vec<Vec<i64>> = Vec::with_capacity(count);
    for i in 0..count {
        let mut tokens = make_tokens(1 + rng.next() % 200, rng);
        let style = rng.next() % 10;
        if style < 2 {
            tokens.extend(&notices[rng.next() % 24]);
        } else if style < 5 && i > 0 {
            let source = &documents[rng.next() % i];
            let start = rng.next() % source.len();
            let end = source.len().min(start + rng.next() % 200);
            tokens.extend(&source[start..end]);
        }
        tokens.extend(make_tokens(1 + rng.next() % 200, rng));
        documents.push(tokens);
    }
    documents
}

const PRIME: i64 = 2147483647;
const FIRST_BASE: i64 = 1000003;
const SECOND_BASE: i64 = 754974721;

/// Hashes a window as a number in some base, modulo a prime.
struct RollingHash {
    base: i64,
    /// The weight of the token that leaves the window.
    top: i64,
    value: i64,
}

impl RollingHash {
    fn new(base: i64) -> RollingHash {
        RollingHash {
            base,
            top: (1..WINDOW).fold(1, |top, _| top * base % PRIME),
            value: 0,
        }
    }

    fn push(&mut self, token: i64) {
        self.value = (self.value * self.base + token) % PRIME;
    }

    fn roll(&mut self, leaving: i64, entering: i64) {
        let rest = (self.value - leaving * self.top).rem_euclid(PRIME);
        self.value = (rest * self.base + entering) % PRIME;
    }
}

struct Place {
    document: usize,
    start: usize,
}

/// Returns which tokens of a document belong to a window seen before, and records new windows.
fn find_repeats(
    documents: &[Vec<i64>],
    document: usize,
    seen: &mut HashMap<i64, Place>,
) -> Vec<bool> {
    let tokens = &documents[document];
    let mut repeated = vec![false; tokens.len()];
    if tokens.len() < WINDOW {
        return repeated;
    }
    let mut first = RollingHash::new(FIRST_BASE);
    let mut second = RollingHash::new(SECOND_BASE);
    for &token in &tokens[..WINDOW] {
        first.push(token);
        second.push(token);
    }
    // Everything before this place is marked already.
    let mut marked = 0;
    for start in 0..=tokens.len() - WINDOW {
        let end = start + WINDOW;
        if start > 0 {
            first.roll(tokens[start - 1], tokens[end - 1]);
            second.roll(tokens[start - 1], tokens[end - 1]);
        }
        match seen.entry(first.value * PRIME + second.value) {
            Entry::Occupied(entry) => {
                let place = entry.get();
                let earlier = &documents[place.document][place.start..place.start + WINDOW];
                if *earlier == tokens[start..end] {
                    repeated[marked.max(start)..end].fill(true);
                    marked = end;
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(Place { document, start });
            }
        }
    }
    repeated
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let documents = make_documents(count, &mut Rng { state: 347 });
    let mut seen = HashMap::new();
    let (mut tokens, mut spans, mut removed) = (0, 0, 0);
    let mut kept: Vec<Vec<i64>> = Vec::new();
    for (document, source) in documents.iter().enumerate() {
        let repeated = find_repeats(&documents, document, &mut seen);
        tokens += source.len();
        let mut rest = Vec::new();
        for (i, token) in source.iter().enumerate() {
            if !repeated[i] {
                rest.push(*token);
            } else if i == 0 || !repeated[i - 1] {
                spans += 1;
            }
        }
        removed += source.len() - rest.len();
        if rest.len() >= SHORTEST {
            kept.push(rest);
        }
    }
    let mut checksum = 0;
    for rest in &kept {
        for token in rest {
            checksum = (checksum * 31 + token) % 1000000007;
        }
        checksum = (checksum * 31 + rest.len() as i64) % 1000000007;
    }
    println!(
        "exact_substring_dedup documents={count} tokens={tokens} windows={} spans={spans} removed={removed} kept={} checksum={checksum}",
        seen.len(),
        kept.len()
    );
}
