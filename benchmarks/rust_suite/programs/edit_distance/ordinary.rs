//! Suggests a spelling for each mistyped word: the dictionary word the fewest edits away.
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

fn make_word(rng: &mut Rng) -> Vec<char> {
    let length = 5 + rng.next() % 6;
    (0..length)
        .map(|_| LETTERS[(rng.next() % 16) as usize])
        .collect()
}

/// Drops, adds or changes a letter, twice.
fn mistype(word: &[char], rng: &mut Rng) -> String {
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
    letters.into_iter().collect()
}

fn distance(left: &str, right: &str) -> usize {
    let a: Vec<char> = left.chars().collect();
    let b: Vec<char> = right.chars().collect();
    let mut above: Vec<usize> = (0..=b.len()).collect();
    for i in 0..a.len() {
        let mut row = vec![i + 1];
        for j in 0..b.len() {
            let cost = if a[i] == b[j] { 0 } else { 1 };
            row.push((above[j] + cost).min(above[j + 1] + 1).min(row[j] + 1));
        }
        above = row;
    }
    above[b.len()]
}

fn main() {
    let words: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let queries: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 137 };
    let spelled: Vec<Vec<char>> = (0..words).map(|_| make_word(&mut rng)).collect();
    let dictionary: Vec<String> = spelled
        .iter()
        .map(|letters| letters.iter().collect())
        .collect();
    let mut total = 0;
    let mut restored = 0;
    let mut last = String::new();
    for _ in 0..queries {
        let right = rng.next() as usize % words;
        let typed = mistype(&spelled[right], &mut rng);
        let mut best = 0;
        let mut fewest = 1000;
        for (i, word) in dictionary.iter().enumerate() {
            let edits = distance(&typed, word);
            if edits < fewest {
                fewest = edits;
                best = i;
            }
        }
        total += fewest;
        if best == right {
            restored += 1;
        }
        last = format!("{typed}>{}", dictionary[best]);
    }
    println!("edit_distance words={words} queries={queries} restored={restored} total={total} last={last}");
}
