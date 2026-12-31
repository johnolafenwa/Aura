use std::io::{BufRead, BufReader, BufWriter, Write};
use std::{fs, io};
fn generate(path: &std::path::Path, n: usize) -> io::Result<()> {
    let mut seed = 31u64;
    let mut log = BufWriter::with_capacity(65536, fs::File::create(path)?);
    for i in 0..=n {
        writeln!(log, "BEGIN {i}")?;
        for _ in 0..2 + i % 5 {
            seed = seed * 48271 % 2147483647;
            writeln!(
                log,
                "MOVE {} {} {}",
                seed % 2048,
                seed / 2048 % 2048,
                1 + seed % 999
            )?;
        }
        if i < n {
            log.write_all(if i % 7 == 0 { b"ABORT\n" } else { b"COMMIT\n" })?;
        }
    }
    log.flush()
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    assert!((1..=10_000_000).contains(&n));
    let root = std::path::PathBuf::from(args.next().unwrap()).join("journal_replay");
    fs::create_dir(&root)?;

    let path = root.join("ledger");
    generate(&path, n)?;
    let mut balances = vec![0i64; 2048];
    let mut committed = 0;
    let mut aborted = 0;
    let mut active = false;
    let input = BufReader::new(fs::File::open(&path)?);

    let mut pending = Vec::<(usize, usize, i64)>::new();
    for row in input.lines() {
        let line = row?;
        match line.as_str() {
            "COMMIT" if active => {
                for (src, dst, amount) in pending.drain(..) {
                    balances[src] -= amount;
                    balances[dst] += amount;
                }
                committed += 1;
                active = false;
            }
            "ABORT" if active => {
                pending.clear();
                aborted += 1;
                active = false;
            }
            _ if line.starts_with("BEGIN ") && !active => active = true,
            _ if active => {
                let parts: Vec<_> = line.split(' ').collect();
                assert_eq!(parts[0], "MOVE");
                pending.push((
                    parts[1].parse().unwrap(),
                    parts[2].parse().unwrap(),
                    parts[3].parse().unwrap(),
                ));
            }
            _ => panic!("invalid transaction sequence"),
        }
    }

    let unfinished = usize::from(active);
    let debt: i64 = balances.iter().filter(|&&x| x < 0).map(|x| -x).sum();
    let weight: i64 = balances
        .iter()
        .enumerate()
        .map(|(i, &x)| i as i64 * x)
        .sum();
    println!("journal_replay committed={committed} aborted={aborted} unfinished={unfinished} debt={debt} weight={weight}");

    Ok(())
}
