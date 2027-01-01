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

    fn decimal(bytes: &[u8]) -> usize {
        bytes
            .iter()
            .fold(0usize, |n, &b| n * 10 + usize::from(b - b'0'))
    }
    let mut batch = [(0, 0, 0); 6];
    let mut count = 0;
    let mut input = input;
    let mut line = Vec::with_capacity(32);
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        line.pop();
        match line.as_slice() {
            b"COMMIT" if active => {
                for &(src, dst, amount) in &batch[..count] {
                    balances[src] -= amount;
                    balances[dst] += amount;
                }
                committed += 1;
                active = false;
            }
            b"ABORT" if active => {
                aborted += 1;
                active = false;
            }
            _ if !active && line.starts_with(b"BEGIN ") => {
                active = true;
                count = 0;
            }
            _ if active && line.starts_with(b"MOVE ") => {
                let mut fields = line[5..].split(|&b| b == b' ').map(decimal);
                batch[count] = (
                    fields.next().unwrap(),
                    fields.next().unwrap(),
                    fields.next().unwrap() as i64,
                );
                count += 1;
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
