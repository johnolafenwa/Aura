//! Suggests words for what someone has typed so far, from a tree with one node for each
//! letter.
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

#[derive(Default)]
struct Trie {
    children: HashMap<u8, Trie>,
    /// How many words end here, and how many pass through or end here.
    ends: i64,
    words: i64,
}

fn insert(node: &mut Trie, word: &[u8], at: usize) {
    node.words += 1;
    if at == word.len() {
        node.ends += 1;
        return;
    }
    insert(node.children.entry(word[at]).or_default(), word, at + 1);
}

/// Takes out one copy of a word that is in the tree, and the nodes only it used.
fn remove(node: &mut Trie, word: &[u8], at: usize) {
    node.words -= 1;
    if at == word.len() {
        node.ends -= 1;
        return;
    }
    let child = node.children.get_mut(&word[at]).unwrap();
    remove(child, word, at + 1);
    if child.words == 0 {
        node.children.remove(&word[at]);
    }
}

fn count_prefix(node: &Trie, prefix: &[u8], at: usize) -> i64 {
    if at == prefix.len() {
        return node.words;
    }
    match node.children.get(&prefix[at]) {
        Some(child) => count_prefix(child, prefix, at + 1),
        None => 0,
    }
}

/// Follows the letter that most words take, down to the end of a word.
fn suggest(node: &Trie, prefix: &[u8], at: usize, found: &mut Vec<u8>) {
    if at < prefix.len() {
        if let Some(child) = node.children.get(&prefix[at]) {
            found.push(prefix[at]);
            suggest(child, prefix, at + 1, found);
        }
        return;
    }
    if node.ends > 0 {
        return;
    }
    let mut best = 0;
    let mut most = 0;
    for (&letter, child) in &node.children {
        if child.words > most || (child.words == most && letter < best) {
            most = child.words;
            best = letter;
        }
    }
    if most > 0 {
        found.push(best);
        suggest(&node.children[&best], prefix, at, found);
    }
}

fn make_word(rng: &mut Rng) -> Vec<u8> {
    let length = 3 + rng.next() % 8;
    (0..length)
        .map(|_| {
            let letter = rng.next();
            (97 + letter % (1 + rng.next() % 26)) as u8
        })
        .collect()
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 229 };
    let mut words = Vec::new();
    let mut trie = Trie::default();
    for _ in 0..count {
        let word = make_word(&mut rng);
        insert(&mut trie, &word, 0);
        words.push(word);
    }
    let mut matches = 0;
    let mut letters = 0;
    let mut checksum = 0;
    for _ in 0..count {
        let word = &words[rng.next() as usize % count][..3];
        matches += count_prefix(&trie, word, 0);
        let mut found = Vec::new();
        suggest(&trie, word, 0, &mut found);
        letters += found.len();
        for letter in found {
            checksum = (checksum * 31 + letter as u64) % 1000000007;
        }
    }
    for at in (0..count).step_by(2) {
        remove(&mut trie, &words[at], 0);
    }
    println!(
        "word_trie count={count} matches={matches} letters={letters} checksum={checksum} left={}",
        trie.words
    );
}
