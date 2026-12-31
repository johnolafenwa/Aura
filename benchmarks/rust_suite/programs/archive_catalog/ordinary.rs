use std::io::{BufReader, BufWriter, Read, Write};
use std::{fs, io};
fn pack(path: &std::path::Path, n: usize) -> io::Result<()> {
    let extensions = ["o", "txt", "dat"];
    let mut seed = 47u64;
    let mut out = BufWriter::new(fs::File::create(path)?);
    out.write_all(b"!<arch>\n")?;

    for i in 0..n {
        seed = seed * 48271 % 2147483647;
        let ext = extensions[(seed % 3) as usize];
        let size = 1 + (seed % 511) as usize;

        let name = format!("m{i}.{ext}/");
        write!(
            out,
            "{name:<16}0           0     0     100644  {size:<10}`\n"
        )?;
        out.write_all(&vec![b'A' + (seed % 26) as u8; size])?;

        if size % 2 == 1 {
            out.write_all(b"\n")?;
        }
    }
    out.flush()
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    assert!((1..=10_000_000).contains(&n));
    let root = std::path::PathBuf::from(args.next().unwrap()).join("archive_catalog");
    fs::create_dir(&root)?;

    let path = root.join("lib.a");
    pack(&path, n)?;
    let mut file = BufReader::new(fs::File::open(path)?);
    let mut signature = [0; 8];
    file.read_exact(&mut signature)?;
    assert_eq!(&signature, b"!<arch>\n");
    let mut members = 0;
    let mut total = 0;
    let mut objects = 0;
    let mut text = 0;
    let mut object_sum = 0u64;

    use std::io::BufRead;
    loop {
        let mut header = String::new();
        if file.read_line(&mut header)? == 0 {
            break;
        }
        assert_eq!(header.len(), 60);
        assert!(header.ends_with("`\n"));
        let name = header[..16].trim_end();
        let size = header[48..58].trim_end().parse::<usize>().unwrap();
        let mut payload = vec![0; size + size % 2];
        file.read_exact(&mut payload)?;
        total += size;
        members += 1;
        if name.ends_with(".o/") {
            objects += 1;
            object_sum += payload[..size].iter().map(|&b| u64::from(b)).sum::<u64>();
        } else if name.ends_with(".txt/") {
            text += 1;
        }
    }

    println!("archive_catalog members={members} bytes={total} objects={objects} text={text} object_sum={object_sum}");

    Ok(())
}
