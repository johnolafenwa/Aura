//! Suggests a spelling for each mistyped word with the rapidfuzz crate, which compares
//! whole words with bit operations and stops at the best distance so far.
use rapidfuzz::distance::levenshtein::{Args, BatchComparator};

const LETTERS: [char; 16] = [
    'a', 'e', 'i', 'o', 'u', 'é', 'ö', 'ş', 'n', 'r', 's', 't', 'l', 'd', 'm', 'k',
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

fn mistype(word: &[char], rng: &mut Rng) -> Vec<char> {
    let mut letters = word.to_vec();
    for _ in 0..2 {
        let at = rng.next() as usize % letters.len();
        let letter = LETTERS[(rng.next() % 16) as usize];
        match rng.next() % 3 {
            0 => {
                letters.remove(at);
            }
            1 => letters.insert(at, letter),
            _ => letters[at] = letter,
        }
    }
    letters
}

fn main() {
    let words: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let queries: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 137 };
    let mut dictionary: Vec<Vec<char>> = Vec::with_capacity(words);
    for _ in 0..words {
        let length = 5 + rng.next() % 6;
        dictionary.push(
            (0..length)
                .map(|_| LETTERS[(rng.next() % 16) as usize])
                .collect(),
        );
    }
    let mut total = 0;
    let mut restored = 0;
    let mut last = String::new();
    for _ in 0..queries {
        let right = rng.next() as usize % words;
        let typed = mistype(&dictionary[right], &mut rng);
        let scorer = BatchComparator::new(typed.iter().copied());
        let mut best = 0;
        let mut fewest = 1000;
        for (i, word) in dictionary.iter().enumerate() {
            // A length that differs by the best distance or more cannot win.
            if fewest == 0 || word.len().abs_diff(typed.len()) >= fewest {
                continue;
            }
            let args = Args::default().score_cutoff(fewest - 1);
            if let Some(edits) = scorer.distance_with_args(word.iter().copied(), &args) {
                fewest = edits;
                best = i;
            }
        }
        total += fewest;
        restored += (best == right) as usize;
        last = typed
            .iter()
            .chain(&['>'])
            .chain(&dictionary[best])
            .collect();
    }
    println!("edit_distance words={words} queries={queries} restored={restored} total={total} last={last}");
}
