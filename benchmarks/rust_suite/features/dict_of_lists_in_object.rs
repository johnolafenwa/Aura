//! An index object maps words to the lines that hold them.
use std::collections::HashMap;

struct Index {
    lines_by_word: HashMap<String, Vec<i64>>,
}

impl Index {
    fn add(&mut self, word: &str, line: i64) {
        if let Some(lines) = self.lines_by_word.get_mut(word) {
            lines.push(line);
        } else {
            self.lines_by_word.insert(word.to_string(), vec![line]);
        }
    }

    fn last(&self, word: &str) -> i64 {
        match self.lines_by_word.get(word) {
            Some(lines) => lines[lines.len() - 1],
            None => -1,
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let words = n / 20 + 1;
    let mut seed = 53;
    let mut index = Index {
        lines_by_word: HashMap::new(),
    };
    for line in 0..n {
        seed = step(seed);
        index.add(&format!("word{}", seed % words), line);
    }
    let mut total = 0;
    for i in 0..words {
        total += index.last(&format!("word{i}"));
    }
    println!(
        "dict_of_lists_in_object n={n} words={} total={total}",
        index.lines_by_word.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
