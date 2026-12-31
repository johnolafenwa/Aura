//! Removes passages of 50 tokens or more that appeared earlier in a training set.
//!
//! All tokens lie in one list of u16. The hash wraps at 64 bits, windows are kept in a flat
//! table of places, and a match is followed token by token without looking windows up again.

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

fn make_tokens(count: usize, rng: &mut Rng) -> Vec<u16> {
    (0..count)
        .map(|_| {
            let token = rng.next();
            (token % (1 + rng.next() % 32000)) as u16
        })
        .collect()
}

/// Some documents hold a notice that many share, and some quote an earlier document.
fn make_documents(count: usize, rng: &mut Rng) -> Vec<Vec<u16>> {
    let notices: Vec<Vec<u16>> = (0..24)
        .map(|_| make_tokens(40 + rng.next() % 160, rng))
        .collect();
    let mut documents: Vec<Vec<u16>> = Vec::with_capacity(count);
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

const BASE: u64 = 0x9E3779B97F4A7C15;
const EMPTY: u32 = u32::MAX;
const END: u16 = u16::MAX;

/// A window's place and 32 more bits of its hash, in an open table.
struct Windows {
    slots: Vec<(u32, u32)>,
    shift: u32,
    len: usize,
}

impl Windows {
    fn new(most: usize) -> Windows {
        let size = (most * 2).next_power_of_two();
        Windows {
            slots: vec![(0, EMPTY); size],
            shift: 64 - size.trailing_zeros(),
            len: 0,
        }
    }

    /// Returns where the window at `start` was seen before, or records it.
    fn find(&mut self, hash: u64, tokens: &[u16], start: usize) -> Option<usize> {
        let mixed = (hash ^ hash >> 32).wrapping_mul(BASE);
        let tag = mixed as u32;
        let mut slot = (mixed >> self.shift) as usize;
        loop {
            let (known, place) = self.slots[slot];
            if place == EMPTY {
                self.slots[slot] = (tag, start as u32);
                self.len += 1;
                return None;
            }
            let earlier = place as usize;
            if known == tag && tokens[earlier..earlier + WINDOW] == tokens[start..start + WINDOW] {
                return Some(earlier);
            }
            slot = (slot + 1) & (self.slots.len() - 1);
        }
    }
}

fn hash_of(window: &[u16]) -> u64 {
    (window.iter()).fold(0, |hash: u64, token| {
        hash.wrapping_mul(BASE).wrapping_add(*token as u64)
    })
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let documents = make_documents(count, &mut Rng { state: 347 });
    // A mark after each document stops matches there.
    let tokens = documents.join(&END);
    let top = BASE.wrapping_pow(WINDOW as u32 - 1);
    let mut seen = Windows::new(tokens.len());
    let (mut spans, mut removed, mut kept, mut checksum) = (0, 0, 0, 0);
    let mut from = 0;
    let mut rest: Vec<u16> = Vec::new();
    for document in &documents {
        let to = from + document.len();
        rest.clear();
        // The end of the last repeated span, and of what is copied.
        let mut copied = from;
        let mut start = from;
        let mut hash = None;
        while start + WINDOW <= to {
            let value = match hash {
                None => hash_of(&tokens[start..start + WINDOW]),
                Some(value) => {
                    let left = (tokens[start - 1] as u64).wrapping_mul(top);
                    u64::wrapping_sub(value, left)
                        .wrapping_mul(BASE)
                        .wrapping_add(tokens[start + WINDOW - 1] as u64)
                }
            };
            hash = Some(value);
            if let Some(mut earlier) = seen.find(value, &tokens, start) {
                // Every window up to the first difference is known as well.
                let mut end = start + WINDOW;
                earlier += WINDOW;
                while end < to && tokens[earlier] == tokens[end] {
                    earlier += 1;
                    end += 1;
                }
                if start > copied || copied == from {
                    rest.extend_from_slice(&tokens[copied..start]);
                    spans += 1;
                }
                removed += end - start.max(copied);
                copied = end;
                start = end - WINDOW + 1;
                hash = None;
            } else {
                start += 1;
            }
        }
        rest.extend_from_slice(&tokens[copied..to]);
        if rest.len() >= SHORTEST {
            kept += 1;
            for token in &rest {
                checksum = (checksum * 31 + *token as u64) % 1000000007;
            }
            checksum = (checksum * 31 + rest.len() as u64) % 1000000007;
        }
        from = to + 1;
    }
    println!(
        "exact_substring_dedup documents={count} tokens={} windows={} spans={spans} removed={removed} kept={kept} checksum={checksum}",
        tokens.len() + 1 - count,
        seen.len
    );
}
