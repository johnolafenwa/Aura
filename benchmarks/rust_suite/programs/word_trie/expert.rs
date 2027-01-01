//! Suggests words for what someone has typed so far from one sorted list of words, where
//! the words with the same start lie side by side.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Eight bytes of a word in a number that orders as the word does. Words have at most ten
/// letters, so sixteen bytes hold them all.
fn pack(word: &[u8]) -> u128 {
    let mut bytes = [0; 16];
    bytes[..word.len()].copy_from_slice(word);
    u128::from_be_bytes(bytes)
}

fn letter(word: u128, at: usize) -> u8 {
    (word >> (120 - 8 * at)) as u8
}

/// The end of the words from `start` on that have the same letter as it at `at`.
fn run_end(words: &[u128], start: usize, end: usize, at: usize) -> usize {
    let wanted = letter(words[start], at);
    let mut step = 1;
    while start + step < end && letter(words[start + step], at) == wanted {
        step *= 2;
    }
    let low = start + step / 2;
    let high = end.min(start + step);
    low + words[low..high].partition_point(|&word| letter(word, at) == wanted)
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 229 };
    let mut words = Vec::with_capacity(count);
    for _ in 0..count {
        let length = 3 + rng.next() % 8;
        let mut word = [0; 16];
        for slot in &mut word[..length as usize] {
            let letter = rng.next();
            *slot = (97 + letter % (1 + rng.next() % 26)) as u8;
        }
        words.push(pack(&word));
    }
    let mut sorted = words.clone();
    sorted.sort_unstable();
    // The answer for every start of three letters, worked out when first asked for.
    let mut known: Vec<Option<(usize, Vec<u8>)>> = vec![None; 26 * 26 * 26];
    let mut matches = 0;
    let mut letters = 0;
    let mut checksum = 0;
    for _ in 0..count {
        let word = words[rng.next() as usize % count];
        let place = (0..3).fold(0, |place, at| {
            place * 26 + (letter(word, at) - b'a') as usize
        });
        let (words, found) = known[place].get_or_insert_with(|| {
            let prefix = word >> 104 << 104;
            let mut start = sorted.partition_point(|&word| word < prefix);
            let mut end = sorted.partition_point(|&word| word >> 104 <= prefix >> 104);
            let words = end - start;
            let mut found: Vec<u8> = (0..3).map(|at| letter(word, at)).collect();
            // A shorter word sorts first, and a zero byte marks its end.
            while letter(sorted[start], found.len()) != 0 {
                let mut best = (0, 0);
                let mut next = start;
                while next < end {
                    let after = run_end(&sorted, next, end, found.len());
                    if after - next > best.1 - best.0 {
                        best = (next, after);
                    }
                    next = after;
                }
                (start, end) = best;
                found.push(letter(sorted[start], found.len()));
            }
            (words, found)
        });
        matches += *words;
        letters += found.len();
        for &letter in found.iter() {
            checksum = (checksum * 31 + letter as u64) % 1000000007;
        }
    }
    let left = count - count.div_ceil(2);
    println!("word_trie count={count} matches={matches} letters={letters} checksum={checksum} left={left}");
}
