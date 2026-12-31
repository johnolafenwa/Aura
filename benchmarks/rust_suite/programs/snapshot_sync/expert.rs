use std::{fs, io};

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    assert!((1..=10_000_000).contains(&n));
    let root = std::path::PathBuf::from(args.next().unwrap()).join("snapshot_sync");
    fs::create_dir(&root)?;

    let live = root.join("live");
    let backup = root.join("backup");
    fs::create_dir(&live)?;
    fs::create_dir(&backup)?;
    let mut writes = 0;
    let mut removed = 0;
    let mut bytes = 0u64;
    for version in 0..4 {
        for i in 0..n {
            let path = live.join(format!("doc{i}"));
            if (i + version) % 11 == 0 {
                if path.try_exists()? {
                    fs::remove_file(path)?;
                }
            } else {
                let revision = (i % 5 + version) / 5;
                fs::write(path, format!("page:{i}:{revision}\n").repeat(1 + i % 19))?;
            }
        }

        let mut stale = std::collections::HashSet::with_capacity(n);
        for entry in fs::read_dir(&backup)? {
            stale.insert(entry?.file_name());
        }
        for entry in fs::read_dir(&live)? {
            let entry = entry?;
            let name = entry.file_name();
            let destination = backup.join(&name);
            let body = fs::read(entry.path())?;
            if stale.remove(&name) && body == fs::read(&destination)? {
                continue;
            }
            let temp = destination.with_extension("tmp");
            fs::write(&temp, &body)?;
            fs::rename(temp, destination)?;
            writes += 1;
            bytes += body.len() as u64;
        }
        for name in stale {
            fs::remove_file(backup.join(name))?;
            removed += 1;
        }
    }
    let files = fs::read_dir(backup)?.collect::<io::Result<Vec<_>>>()?.len();
    println!("snapshot_sync files={files} writes={writes} removed={removed} bytes={bytes}");

    Ok(())
}
