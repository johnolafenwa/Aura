//! Counts words in four tasks and merges their dictionaries.
use std::collections::HashMap;

struct Counted {
    words: HashMap<String, i64>,
    letters: usize,
}

fn count(lines: Vec<String>) -> Counted {
    let mut counted = Counted {
        words: HashMap::new(),
        letters: 0,
    };
    for line in &lines {
        for word in line.split(' ') {
            *counted.words.entry(word.to_string()).or_insert(0) += 1;
            counted.letters += word.len();
        }
    }
    counted
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut merged: HashMap<String, i64> = HashMap::new();
    let mut letters = 0;
    let mut tasks = Vec::new();
    for part in 0..4 {
        let lines: Vec<String> = (0..n / 4)
            .map(|i| format!("w{} v{} end", i % 97, (i + part) % 31))
            .collect();
        tasks.push(std::thread::spawn(move || count(lines)));
    }
    for task in tasks {
        let part = task.join().unwrap();
        letters += part.letters;
        for (word, times) in part.words {
            *merged.entry(word).or_insert(0) += times;
        }
    }
    println!(
        "task_return_objects n={n} words={} letters={letters} end={}",
        merged.len(),
        merged["end"]
    );
}
