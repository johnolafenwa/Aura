//! Writes a source tree, then searches it with ripgrep's own crates: a parallel
//! walk that honours .ignore, and one searcher per thread.
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::{WalkBuilder, WalkState};
use std::fmt::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::{fs, io};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Search more than once, so that writing the tree is a small part of the time.
const ROUNDS: usize = 5;

const WORDS: [&str; 6] = [
    "TODO(packet)",
    "retry_ticket",
    "limit=76",
    "flush the shard",
    "unwrap",
    "cursor.drop",
];

fn source_file(rng: &mut Rng) -> String {
    let verbs = [
        "load", "store", "merge", "parse", "encode", "drop", "retry", "flush",
    ];
    let nouns = [
        "buffer", "index", "session", "packet", "table", "cursor", "ticket", "shard",
    ];
    let mut text = String::new();
    for number in 0..100 + rng.next() % 300 {
        let r = rng.next();
        let verb = verbs[(r % 8) as usize];
        let noun = nouns[(r / 8 % 8) as usize];
        if r / 64 % 50 == 0 {
            writeln!(
                text,
                "    # TODO({noun}): {verb} the {noun} before the next release"
            )
        } else if r / 64 % 5 == 0 {
            writeln!(text, "def {verb}_{noun}_{number}(value: int64) -> int64:")
        } else if r / 64 % 5 == 1 {
            writeln!(text)
        } else {
            writeln!(
                text,
                "    {noun}.{verb}(value + {}, limit={})",
                r % 1000,
                r % 77
            )
        }
        .unwrap();
    }
    text
}

fn write_tree(root: &Path, files: usize) -> io::Result<()> {
    let mut rng = Rng { state: 53 };
    fs::write(root.join(".ignore"), "target/\nvendor/\n")?;
    let parts = ["core", "net", "target", "ui", "vendor", "tools"];
    for directory in 0..files.div_ceil(20) {
        let path = root.join(format!("pkg{}/{}/src", directory / 6, parts[directory % 6]));
        fs::create_dir_all(&path)?;
        for file in 0..20 {
            fs::write(path.join(format!("mod{file}.txt")), source_file(&mut rng))?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Totals {
    files: AtomicU64,
    lines: AtomicU64,
    line_numbers: AtomicU64,
}

/// The matches of one file.
#[derive(Default)]
struct Found {
    lines: u64,
    line_numbers: u64,
}

impl Sink for &mut Found {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> io::Result<bool> {
        self.lines += 1;
        self.line_numbers += found.line_number().unwrap();
        Ok(true)
    }
}

fn search_tree(root: &Path, word: &str, totals: &Totals) {
    let matcher = RegexMatcherBuilder::new()
        .fixed_strings(true)
        .line_terminator(Some(b'\n'))
        .build(word)
        .unwrap();
    let threads = std::thread::available_parallelism().unwrap().get();
    WalkBuilder::new(root)
        .threads(threads)
        .build_parallel()
        .run(|| {
            let matcher = matcher.clone();
            let mut searcher = SearcherBuilder::new().line_number(true).build();
            Box::new(move |entry| {
                let entry = entry.unwrap();
                if entry.file_type().is_some_and(|kind| kind.is_file()) {
                    let mut found = Found::default();
                    searcher
                        .search_path(&matcher, entry.path(), &mut found)
                        .unwrap();
                    if found.lines > 0 {
                        totals.files.fetch_add(1, Relaxed);
                        totals.lines.fetch_add(found.lines, Relaxed);
                        totals.line_numbers.fetch_add(found.line_numbers, Relaxed);
                    }
                }
                WalkState::Continue
            })
        });
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let files: usize = args[1].parse().unwrap();
    let root = Path::new(&args[2]);
    write_tree(root, files)?;
    let totals = Totals::default();
    for _ in 0..ROUNDS {
        for word in WORDS {
            search_tree(root, word, &totals);
        }
    }
    println!(
        "grep_tree files={files} hits={} lines={} line_numbers={}",
        totals.files.into_inner(),
        totals.lines.into_inner(),
        totals.line_numbers.into_inner()
    );
    Ok(())
}
