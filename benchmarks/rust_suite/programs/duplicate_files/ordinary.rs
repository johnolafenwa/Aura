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

    let mut buckets = HashMap::<u64, Vec<_>>::new();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        files += 1;
        buckets
            .entry(entry.metadata()?.len())
            .or_default()
            .push(entry.path());
    }
    for (size, paths) in buckets {
        if paths.len() < 2 {
            continue;
        }
        let mut seen = Vec::<(Vec<u8>, bool)>::new();
        for path in paths {
            let data = fs::read(path)?;
            if let Some((_, duplicated)) = seen.iter_mut().find(|(prev, _)| prev == &data) {
                if !*duplicated {
                    groups += 1;
                    *duplicated = true;
                }
                copies += 1;
                saved += size;
            } else {
                seen.push((data, false));
            }
        }
    }

    println!("duplicate_files files={files} groups={groups} copies={copies} saved={saved}");

    Ok(())
}
