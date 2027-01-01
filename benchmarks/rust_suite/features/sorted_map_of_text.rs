//! Counts words in order inside an object.
use std::collections::BTreeMap;

struct Index {
    words: BTreeMap<String, i64>,
}

impl Index {
    fn add(&mut self, word: &str) {
        let count = self.words.get(word).copied().unwrap_or(0);
        self.words.insert(word.to_string(), count + 1);
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 17;
    let mut index = Index {
        words: BTreeMap::new(),
    };
    for _ in 0..n {
        seed = step(seed);
        index.add(&format!("word{}", seed % 3000));
    }
    let mut check = 0;
    let size = index.words.len();
    for (word, count) in index.words.range("word1".to_string().."word2".to_string()) {
        check = (check * 31 + word.len() as i64 * count) % 1000000007;
    }
    println!("sorted_map_of_text n={n} size={size} check={check}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
