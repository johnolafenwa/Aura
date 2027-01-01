use std::io::{BufReader, BufWriter, Read, Write};
use std::{fs, io};
fn pack(path: &std::path::Path, n: usize) -> io::Result<()> {
    let extensions = ["o", "txt", "dat"];
    let mut seed = 47u64;
    let mut out = BufWriter::new(fs::File::create(path)?);
    out.write_all(b"!<arch>\n")?;
    let patterns: Vec<_> = (b'A'..=b'Z').map(|c| [c; 512]).collect();
    for i in 0..n {
        seed = seed * 48271 % 2147483647;
        let ext = extensions[(seed % 3) as usize];
        let size = 1 + (seed % 511) as usize;

        let padding = 16 - (i.checked_ilog10().unwrap_or(0) as usize + 4 + ext.len());
        write!(
            out,
            "m{i}.{ext}/{:padding$}0           0     0     100644  {size:<10}`\n",
            ""
        )?;
        out.write_all(&patterns[(seed % 26) as usize][..size])?;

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
    let mut header = [0; 60];
    let mut payload = [0; 512];
    while !file.fill_buf()?.is_empty() {
        file.read_exact(&mut header)?;
        assert_eq!(&header[58..], b"`\n");
        let name = header[..16].split(|&b| b == b' ').next().unwrap();
        let size = header[48..58]
            .iter()
            .take_while(|&&b| b != b' ')
            .fold(0usize, |v, &b| v * 10 + usize::from(b - b'0'));
        file.read_exact(&mut payload[..size + size % 2])?;
        total += size;
        members += 1;
        if name.ends_with(b".o/") {
            objects += 1;
            object_sum += payload[..size].iter().map(|&b| u64::from(b)).sum::<u64>();
        } else if name.ends_with(b".txt/") {
            text += 1;
        }
    }

    println!("archive_catalog members={members} bytes={total} objects={objects} text={text} object_sum={object_sum}");

    Ok(())
}
