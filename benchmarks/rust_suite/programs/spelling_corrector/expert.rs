// Corrects misspelt words by trying every single edit against a vocabulary.
// A word is packed into one integer, five bits for each letter, so an edit is a
// few shifts. A bit table turns away most edits before the real lookup.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Letters are 1 to 26 and the first is lowest. Words have at most 12.
type Word = u64;

fn length(word: Word) -> usize {
    (64 - word.leading_zeros() as usize).div_ceil(5)
}

/// The first `count` letters.
fn head(word: Word, count: usize) -> Word {
    word & ((1 << (5 * count)) - 1)
}

/// The letters from `from` on, moved to start at `to`.
fn tail(word: Word, from: usize, to: usize) -> Word {
    word >> (5 * from) << (5 * to)
}

fn letter(word: Word, i: usize) -> Word {
    word >> (5 * i) & 31
}

const FILTER_BITS: u32 = 19;
const TABLE_BITS: u32 = 16;

/// Words and their counts, by open addressing. No word is 0.
struct Vocabulary {
    filter: Vec<u64>,
    table: Vec<(Word, i64)>,
    size: usize,
}

impl Vocabulary {
    fn new() -> Vocabulary {
        Vocabulary {
            filter: vec![0; 1 << (FILTER_BITS - 6)],
            table: vec![(0, 0); 1 << TABLE_BITS],
            size: 0,
        }
    }

    fn hash(word: Word) -> u64 {
        let mixed = word.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (mixed ^ mixed >> 32).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    fn slot(&self, word: Word, hash: u64) -> usize {
        let mut i = (hash >> (64 - TABLE_BITS)) as usize;
        while self.table[i].0 != word && self.table[i].0 != 0 {
            i = (i + 1) % self.table.len();
        }
        i
    }

    /// Returns whether the word is new.
    fn insert(&mut self, word: Word, count: i64) -> bool {
        assert!(self.size * 2 < self.table.len());
        let hash = Vocabulary::hash(word);
        let bit = hash >> (64 - FILTER_BITS);
        self.filter[bit as usize / 64] |= 1 << (bit % 64);
        let slot = self.slot(word, hash);
        let new = self.table[slot].0 == 0;
        self.table[slot] = (word, count);
        self.size += new as usize;
        new
    }

    /// The word's count, or 0.
    fn count(&self, word: Word) -> i64 {
        let hash = Vocabulary::hash(word);
        let bit = hash >> (64 - FILTER_BITS);
        if self.filter[bit as usize / 64] >> (bit % 64) & 1 == 0 {
            return 0;
        }
        self.table[self.slot(word, hash)].1
    }
}

fn make_word(rng: &mut Rng) -> Word {
    let consonants = b"bcdfghjklmnprstvwz";
    let vowels = b"aeiou";
    let mut word = 0;
    for i in 0..4 + rng.next() % 6 {
        let c = if i % 2 == 0 {
            consonants[rng.next() as usize % 18]
        } else {
            vowels[rng.next() as usize % 5]
        };
        word |= ((c - b'a' + 1) as Word) << (5 * i);
    }
    word
}

fn replace(word: Word, i: usize, letter: Word) -> Word {
    head(word, i) | letter << (5 * i) | tail(word, i + 1, i + 1)
}

fn insert(word: Word, i: usize, letter: Word) -> Word {
    head(word, i) | letter << (5 * i) | tail(word, i, i + 1)
}

fn delete(word: Word, i: usize) -> Word {
    head(word, i) | tail(word, i + 1, i)
}

fn swap(word: Word, i: usize) -> Word {
    let change = letter(word, i) ^ letter(word, i + 1);
    word ^ change << (5 * i) ^ change << (5 * i + 5)
}

fn misspell(rng: &mut Rng, word: Word) -> Word {
    let letter = (1 + rng.next() % 26) as Word;
    let i = rng.next() as usize % (length(word) - 1);
    match rng.next() % 4 {
        0 => delete(word, i),
        1 => swap(word, i),
        2 => replace(word, i, letter),
        _ => insert(word, i, letter),
    }
}

/// The most common word one edit away, the first of them if several are level, or 0.
fn correct(word: Word, vocabulary: &Vocabulary) -> Word {
    if vocabulary.count(word) > 0 {
        return word;
    }
    let length = length(word);
    let mut best = 0;
    let mut most = 0;
    let mut consider = |candidate: Word| {
        let count = vocabulary.count(candidate);
        if count > most {
            most = count;
            best = candidate;
        }
    };
    for i in 0..length {
        consider(delete(word, i));
    }
    for i in 0..length - 1 {
        consider(swap(word, i));
    }
    for i in 0..length {
        let rest = replace(word, i, 0);
        for letter in 1..=26 {
            consider(rest | letter << (5 * i));
        }
    }
    for i in 0..=length {
        let rest = insert(word, i, 0);
        for letter in 1..=26 {
            consider(rest | letter << (5 * i));
        }
    }
    best
}

fn main() {
    let queries: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 47 };
    let mut vocabulary = Vocabulary::new();
    let mut words = Vec::with_capacity(20000);
    while words.len() < 20000 {
        let word = make_word(&mut rng);
        if vocabulary.insert(word, 1 + rng.next() % 10000) {
            words.push(word);
        }
    }
    let mut corrected = 0;
    let mut matching = 0;
    let mut letters = 0;
    for _ in 0..queries {
        let original = words[rng.next() as usize % words.len()];
        let typed = misspell(&mut rng, original);
        let answer = correct(typed, &vocabulary);
        letters += length(answer);
        corrected += (answer != 0 && answer != typed) as i64;
        matching += (answer == original) as i64;
    }
    println!(
        "spelling_corrector queries={queries} corrected={corrected} matching={matching} length={letters}"
    );
}
