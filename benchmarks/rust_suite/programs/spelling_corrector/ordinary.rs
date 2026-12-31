// Corrects misspelt words by trying every single edit against a vocabulary.
use std::collections::HashMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Best {
    word: String,
    count: i64,
}

impl Best {
    fn consider(&mut self, candidate: String, vocabulary: &HashMap<String, i64>) {
        if let Some(&count) = vocabulary.get(&candidate) {
            if count > self.count {
                self.count = count;
                self.word = candidate;
            }
        }
    }
}

fn make_word(rng: &mut Rng) -> String {
    let consonants = b"bcdfghjklmnprstvwz";
    let vowels = b"aeiou";
    let mut word = String::new();
    for i in 0..4 + rng.next() % 6 {
        if i % 2 == 0 {
            word.push(consonants[rng.next() as usize % 18] as char);
        } else {
            word.push(vowels[rng.next() as usize % 5] as char);
        }
    }
    word
}

fn misspell(rng: &mut Rng, word: &str) -> String {
    let letter = (b'a' + (rng.next() % 26) as u8) as char;
    let i = rng.next() as usize % (word.len() - 1);
    match rng.next() % 4 {
        0 => format!("{}{}", &word[..i], &word[i + 1..]),
        1 => format!(
            "{}{}{}{}",
            &word[..i],
            &word[i + 1..i + 2],
            &word[i..i + 1],
            &word[i + 2..]
        ),
        2 => format!("{}{letter}{}", &word[..i], &word[i + 1..]),
        _ => format!("{}{letter}{}", &word[..i], &word[i..]),
    }
}

fn correct(word: &str, vocabulary: &HashMap<String, i64>) -> String {
    if vocabulary.contains_key(word) {
        return word.to_string();
    }
    let letters: Vec<char> = ('a'..='z').collect();
    let length = word.len();
    let mut best = Best {
        word: String::new(),
        count: 0,
    };
    for i in 0..length {
        best.consider(word[..i].to_string() + &word[i + 1..], vocabulary);
    }
    for i in 0..length - 1 {
        let swapped =
            word[..i].to_string() + &word[i + 1..i + 2] + &word[i..i + 1] + &word[i + 2..];
        best.consider(swapped, vocabulary);
    }
    for i in 0..length {
        for letter in &letters {
            best.consider(
                format!("{}{letter}{}", &word[..i], &word[i + 1..]),
                vocabulary,
            );
        }
    }
    for i in 0..=length {
        for letter in &letters {
            best.consider(format!("{}{letter}{}", &word[..i], &word[i..]), vocabulary);
        }
    }
    best.word
}

fn main() {
    let queries: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 47 };
    let mut vocabulary: HashMap<String, i64> = HashMap::new();
    let mut words = Vec::new();
    while vocabulary.len() < 20000 {
        let word = make_word(&mut rng);
        if vocabulary
            .insert(word.clone(), 1 + rng.next() % 10000)
            .is_none()
        {
            words.push(word);
        }
    }
    let mut corrected = 0;
    let mut matching = 0;
    let mut length = 0;
    for _ in 0..queries {
        let original = &words[rng.next() as usize % words.len()];
        let typed = misspell(&mut rng, original);
        let answer = correct(&typed, &vocabulary);
        length += answer.len();
        if !answer.is_empty() && answer != typed {
            corrected += 1;
        }
        if answer == *original {
            matching += 1;
        }
    }
    println!(
        "spelling_corrector queries={queries} corrected={corrected} matching={matching} length={length}"
    );
}
