//! Collects text for each key of a dictionary inside an object.
use std::collections::HashMap;

struct Notes {
    pages: HashMap<i64, String>,
}

impl Notes {
    fn add(&mut self, page: i64, text: &str) {
        if let Some(old) = self.pages.get_mut(&page) {
            *old += text;
        } else {
            self.pages.insert(page, text.to_string());
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut notes = Notes {
        pages: HashMap::new(),
    };
    let mut seed = 7;
    for _ in 0..n {
        seed = step(seed);
        notes.add(seed % 64, "note,");
    }
    let most = notes
        .pages
        .values()
        .map(|page| page.len())
        .max()
        .unwrap_or(0);
    let total: usize = notes.pages.values().map(|page| page.len()).sum();
    println!(
        "text_dict_append n={n} pages={} most={most} total={total}",
        notes.pages.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
