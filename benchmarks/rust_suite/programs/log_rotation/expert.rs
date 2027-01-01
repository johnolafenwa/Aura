use std::io::{BufWriter, Write};
use std::path::Path;
use std::{fs, io};

const LIMIT: usize = 65536;

fn rotate(root: &Path) -> io::Result<()> {
    let oldest = root.join("events.4");
    if oldest.try_exists()? {
        fs::remove_file(oldest)?;
    }
    for i in (0..4).rev() {
        let from = root.join(format!("events.{i}"));
        if from.try_exists()? {
            fs::rename(from, root.join(format!("events.{}", i + 1)))?;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    assert!((1..=10_000_000).contains(&n));
    let root = std::path::PathBuf::from(args.next().unwrap()).join("log_rotation");
    fs::create_dir(&root)?;

    let mut seed = 19u64;
    let mut rolls = 0;
    let mut index = 0;
    let mut row = Vec::with_capacity(64);
    while index < n {
        if index > 0 {
            rotate(&root)?;
            rolls += 1;
        }
        let mut out = BufWriter::with_capacity(LIMIT, fs::File::create(root.join("events.0"))?);
        let mut used = 0;
        while index < n {
            let r = seed * 48271 % 2147483647;
            let level = if r % 17 == 0 { "ERROR" } else { "INFO" };
            row.clear();
            writeln!(
                &mut row,
                "{index} {level} tenant={} duration={}",
                r % 113,
                r % 10000
            )?;
            if used + row.len() > LIMIT {
                break;
            }
            out.write_all(&row)?;
            used += row.len();
            seed = r;
            index += 1;
        }
        out.flush()?;
    }
    let mut kept = 0;
    let mut bytes = 0;
    let mut errors = 0;
    let mut duration = 0u64;
    for entry in fs::read_dir(&root)? {
        let data = fs::read(entry?.path())?;
        bytes += data.len();
        for line in data.split(|&b| b == b'\n').filter(|s| !s.is_empty()) {
            kept += 1;
            // The first space introduces the severity token.
            if line.split(|&b| b == b' ').nth(1) == Some(b"ERROR") {
                errors += 1;
            }
            duration += line
                .rsplit(|&b| b == b'=')
                .next()
                .unwrap()
                .iter()
                .fold(0u64, |v, &b| v * 10 + u64::from(b - b'0'));
        }
    }
    println!(
        "log_rotation rolls={rolls} kept={kept} bytes={bytes} errors={errors} duration={duration}"
    );

    Ok(())
}
