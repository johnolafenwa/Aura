use std::collections::HashMap;
use std::{fs, io};

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    assert!((1..=10_000_000).contains(&n));
    let root = std::path::PathBuf::from(args.next().unwrap()).join("duplicate_files");
    fs::create_dir(&root)?;

    let mut seed = 83u64;
    for i in 0..n {
        seed = seed * 48271 % 2147483647;
        let key = seed as usize % (1 + n / 2);
        let body = format!("object:{key}:{}", "abcd".repeat(32 + key % 97));
        fs::write(root.join(format!("blob{i}")), body)?;
    }
    let mut files = 0;
    let mut copies = 0;
    let mut groups = 0;
    let mut saved = 0;

    // Keep the bytes as keys, so a hash collision still needs exact equality.
    let mut seen = HashMap::<Vec<u8>, usize>::with_capacity(n);
    for entry in fs::read_dir(&root)? {
        files += 1;
        let bytes = fs::read(entry?.path())?;
        let size = bytes.len();
        let count = seen.entry(bytes).or_default();
        *count += 1;
        if *count == 2 {
            groups += 1;
        }
        if *count > 1 {
            copies += 1;
            saved += size;
        }
    }

    println!("duplicate_files files={files} groups={groups} copies={copies} saved={saved}");

    Ok(())
}
