//! Pulls fields out of many short lines with a compiled pattern.
use regex::Regex;

struct Finder {
    pattern: Regex,
    hits: i64,
}

impl Finder {
    fn look(&mut self, line: &str) -> usize {
        let mut total = 0;
        let matches: Vec<String> = self
            .pattern
            .find_iter(line)
            .map(|found| found.as_str().to_string())
            .collect();
        for found in matches {
            self.hits += 1;
            total += found.len();
        }
        total
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut finder = Finder {
        pattern: Regex::new("[a-z]+=[0-9]+").unwrap(),
        hits: 0,
    };
    let lines: Vec<String> = (0..n)
        .map(|i| format!("job{i} took={} ms retry={} state=ok", i % 300, i % 4))
        .collect();
    let mut letters = 0;
    let mut slow = 0;
    let slow_pattern = Regex::new("took=2[0-9][0-9]").unwrap();
    for line in &lines {
        letters += finder.look(line);
        if slow_pattern.is_match(line) {
            slow += 1;
        }
    }
    println!(
        "regex_over_lines n={n} hits={} letters={letters} slow={slow}",
        finder.hits
    );
}
