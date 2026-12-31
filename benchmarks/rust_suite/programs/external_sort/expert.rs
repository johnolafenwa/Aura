use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::File;
use std::io::{BufRead, Read};
use std::io::{BufReader, BufWriter, Write};
use std::{fs, io};

const RUN: usize = 8192;

fn read_key(file: &mut BufReader<File>) -> io::Result<Option<u32>> {
    if file.fill_buf()?.is_empty() {
        return Ok(None);
    }
    let mut bytes = [0; 4];
    file.read_exact(&mut bytes)?;
    Ok(Some(u32::from_le_bytes(bytes)))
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
        keys.sort_unstable();
        for key in keys {
            out.write_all(&key.to_le_bytes())?;
        }
        out.flush()?;
        paths.push(path);
    }

    // One buffered binary stream per run. Admit the next key only when its
    // predecessor has been emitted, keeping the heap bounded by the run count.
    let mut heap = BinaryHeap::new();
    let mut runs = Vec::new();
    for path in &paths {
        let mut file = BufReader::new(File::open(path)?);
        if let Some(key) = read_key(&mut file)? {
            heap.push(Reverse((key, runs.len())));
        }
        runs.push(file);
    }
    let mut out = BufWriter::with_capacity(65536, File::create(root.join("sorted"))?);
    let merged = std::iter::from_fn(|| -> Option<io::Result<u32>> {
        let Reverse((key, i)) = heap.pop()?;
        match read_key(&mut runs[i]) {
            Ok(Some(next)) => heap.push(Reverse((next, i))),
            Ok(None) => (),
            Err(e) => return Some(Err(e)),
        }
        Some(Ok(key))
    });

    let mut rows = 0u64;
    let mut distinct = 0;
    let mut first = None;
    let mut last = None;
    let mut checksum = 0;
    for key in merged {
        let x = key?;
        writeln!(out, "{x}")?;
        rows += 1;
        first.get_or_insert(x);
        if last != Some(x) {
            distinct += 1;
        }
        assert!(last.is_none_or(|old| old <= x));
        last = Some(x);
        checksum = (checksum + rows * u64::from(x)) % 1000000007;
    }
    drop(runs);
    out.flush()?;
    for p in paths {
        fs::remove_file(p)?;
    }
    println!(
        "external_sort rows={rows} distinct={distinct} first={} last={} checksum={checksum}",
        first.unwrap(),
        last.unwrap()
    );

    Ok(())
}
