use std::fs::File;
use std::io::BufRead;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use std::{fs, io};

const RUN: usize = 8192;

fn keys(path: &Path) -> io::Result<impl Iterator<Item = io::Result<u32>>> {
    Ok(BufReader::new(File::open(path)?)
        .lines()
        .map(|s| Ok(s?.parse().unwrap())))
}

fn merge(left: &Path, right: &Path, destination: &Path) -> io::Result<()> {
    let mut a = keys(left)?;
    let mut b = keys(right)?;
    let mut x = a.next().transpose()?;
    let mut y = b.next().transpose()?;
    let mut out = BufWriter::new(File::create(destination)?);
    while x.is_some() || y.is_some() {
        if y.is_none() || (x.is_some() && x <= y) {
            writeln!(out, "{}", x.unwrap())?;
            x = a.next().transpose()?;
        } else {
            writeln!(out, "{}", y.unwrap())?;
            y = b.next().transpose()?;
        }
    }
    out.flush()
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    assert!((1..=10_000_000).contains(&n));
    let root = std::path::PathBuf::from(args.next().unwrap()).join("external_sort");
    fs::create_dir(&root)?;

    let mut paths = Vec::new();
    let mut seed = 71u64;
    for start in (0..n).step_by(RUN) {
        let mut keys = Vec::with_capacity(RUN);
        for _ in 0..RUN.min(n - start) {
            seed = seed * 48271 % 2147483647;
            keys.push((seed % 1000000) as u32);
        }
        let path = root.join(format!("run{}", paths.len()));
        let mut out = BufWriter::new(File::create(&path)?);
        keys.sort();
        for key in keys {
            writeln!(out, "{key}")?;
        }
        out.flush()?;
        paths.push(path);
    }

    let mut level = 0;
    while paths.len() > 1 {
        let mut merged = Vec::new();
        for (i, pair) in paths.chunks(2).enumerate() {
            if let [a, b] = pair {
                let dest = root.join(format!("merge{level}-{i}"));
                merge(a, b, &dest)?;
                fs::remove_file(a)?;
                fs::remove_file(b)?;
                merged.push(dest);
            } else {
                merged.push(pair[0].clone());
            }
        }
        paths = merged;
        level += 1;
    }
    let path = root.join("sorted");
    fs::rename(&paths[0], &path)?;

    let mut rows = 0u64;
    let mut distinct = 0;
    let mut first = None;
    let mut last = None;
    let mut checksum = 0;
    for key in keys(&path)? {
        let x = key?;

        rows += 1;
        first.get_or_insert(x);
        if last != Some(x) {
            distinct += 1;
        }
        assert!(last.is_none_or(|old| old <= x));
        last = Some(x);
        checksum = (checksum + rows * u64::from(x)) % 1000000007;
    }

    println!(
        "external_sort rows={rows} distinct={distinct} first={} last={} checksum={checksum}",
        first.unwrap(),
        last.unwrap()
    );

    Ok(())
}
