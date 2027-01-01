//! Writes a source tree, then searches it for words with one thread per CPU.
//! Skips the directories that the tree's .ignore file names.
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{fs, io, thread};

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
struct Found {
    files: usize,
    lines: usize,
    line_numbers: usize,
}

fn list_files(directory: &Path, ignored: &[String], found: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().into_string().unwrap();
        if entry.file_type()?.is_dir() {
            if !ignored.contains(&name) {
                list_files(&entry.path(), ignored, found)?;
            }
        } else if !name.starts_with('.') {
            found.push(entry.path());
        }
    }
    Ok(())
}

fn search_files(paths: &[PathBuf], word: &str) -> io::Result<Found> {
    let mut found = Found::default();
    for path in paths {
        let text = fs::read_to_string(path)?;
        if text.contains(word) {
            found.files += 1;
            for (number, line) in text.lines().enumerate() {
                if line.contains(word) {
                    found.lines += 1;
                    found.line_numbers += number + 1;
                }
            }
        }
    }
    Ok(found)
}

fn search_tree(root: &Path, word: &str) -> io::Result<Found> {
    let ignored: Vec<String> = fs::read_to_string(root.join(".ignore"))?
        .lines()
        .filter_map(|line| line.strip_suffix('/'))
        .map(str::to_string)
        .collect();
    let mut paths = Vec::new();
    list_files(root, &ignored, &mut paths)?;
    let threads = thread::available_parallelism()?.get();
    let mut total = Found::default();
    thread::scope(|scope| {
        let workers: Vec<_> = paths
            .chunks(paths.len().div_ceil(threads).max(1))
            .map(|chunk| scope.spawn(move || search_files(chunk, word)))
            .collect();
        for worker in workers {
            let found = worker.join().unwrap()?;
            total.files += found.files;
            total.lines += found.lines;
            total.line_numbers += found.line_numbers;
        }
        Ok(total)
    })
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let files: usize = args[1].parse().unwrap();
    let root = Path::new(&args[2]);
    write_tree(root, files)?;
    let mut total = Found::default();
    for _ in 0..ROUNDS {
        for word in WORDS {
            let found = search_tree(root, word)?;
            total.files += found.files;
            total.lines += found.lines;
            total.line_numbers += found.line_numbers;
        }
    }
    println!(
        "grep_tree files={files} hits={} lines={} line_numbers={}",
        total.files, total.lines, total.line_numbers
    );
    Ok(())
}
