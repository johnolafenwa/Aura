//! Tar archives: walking one and writing one.

const BLOCK: usize = 512;

pub struct Entry<'a> {
    pub name: String,
    pub data: &'a [u8],
}

/// The files of an archive, or the fault of the first bad header.
pub fn files(archive: &[u8]) -> Result<Vec<Entry<'_>>, &'static str> {
    let mut files = Vec::new();
    let mut at = 0;
    let (mut long_name, mut path) = (None, None);
    loop {
        let header = archive.get(at..at + BLOCK).ok_or("truncated")?;
        if header.iter().all(|&byte| byte == 0) {
            return Ok(files);
        }
        let size = octal(&header[124..136]).ok_or("header")? as usize;
        if octal(&header[148..156]) != Some(sum(header)) {
            return Err("header");
        }
        at += BLOCK;
        let data = archive
            .get(at..at + size.next_multiple_of(BLOCK))
            .ok_or("truncated")?;
        at += data.len();
        let data = &data[..size];
        match header[156] {
            b'L' => long_name = Some(until_zero(data).to_vec()),
            b'x' => {
                if let Some(value) = record_path(data).ok_or("header")? {
                    path = Some(value.to_vec());
                }
            }
            kind => {
                let long = long_name.take();
                let name = path.take().or(long).unwrap_or_else(|| header_name(header));
                let name = String::from_utf8(name).map_err(|_| "header")?;
                if kind == b'0' || kind == 0 {
                    files.push(Entry { name, data });
                }
            }
        }
    }
}

fn until_zero(field: &[u8]) -> &[u8] {
    field.split(|&byte| byte == 0).next().unwrap_or(field)
}

fn octal(field: &[u8]) -> Option<u64> {
    let start = field.iter().position(|&byte| byte != b' ')?;
    let field = &field[start..];
    let end = field
        .iter()
        .position(|byte| !(b'0'..=b'7').contains(byte))
        .unwrap_or(field.len());
    if end == 0 || !matches!(field.get(end), None | Some(b' ' | 0)) {
        return None;
    }
    Some(
        field[..end]
            .iter()
            .fold(0, |value, digit| value * 8 + u64::from(digit - b'0')),
    )
}

/// The sum of all bytes of a header, with its own field as spaces.
fn sum(header: &[u8]) -> u64 {
    let all: u64 = header.iter().map(|&byte| u64::from(byte)).sum();
    let own: u64 = header[148..156].iter().map(|&byte| u64::from(byte)).sum();
    all - own + 8 * u64::from(b' ')
}

fn header_name(header: &[u8]) -> Vec<u8> {
    let name = until_zero(&header[..100]);
    let prefix = until_zero(&header[345..500]);
    if &header[257..263] == b"ustar\0" && !prefix.is_empty() {
        [prefix, b"/", name].concat()
    } else {
        name.to_vec()
    }
}

/// The last `path` of the records `<length> <key>=<value>\n`. The outer `None` stands for bad records.
fn record_path(mut data: &[u8]) -> Option<Option<&[u8]>> {
    let mut path = None;
    while !data.is_empty() {
        let space = data.iter().position(|&byte| byte == b' ')?;
        if space == 0 || !data[..space].iter().all(u8::is_ascii_digit) {
            return None;
        }
        let length: usize = std::str::from_utf8(&data[..space]).ok()?.parse().ok()?;
        let record = data.get(space + 1..length)?.strip_suffix(b"\n")?;
        let equals = record.iter().position(|&byte| byte == b'=')?;
        if &record[..equals] == b"path" {
            path = Some(&record[equals + 1..]);
        }
        data = &data[length..];
    }
    Some(path)
}

pub fn write_file(name: &str, data: &[u8], out: &mut Vec<u8>) {
    if name.len() > 100 {
        write_entry(
            b"././@LongLink",
            b'L',
            &[name.as_bytes(), b"\0"].concat(),
            out,
        );
        write_entry(&name.as_bytes()[..100], b'0', data, out);
    } else {
        write_entry(name.as_bytes(), b'0', data, out);
    }
}

pub fn write_end(out: &mut Vec<u8>) {
    out.resize(out.len() + 2 * BLOCK, 0);
}

fn write_entry(name: &[u8], kind: u8, data: &[u8], out: &mut Vec<u8>) {
    let mut header = [0; BLOCK];
    let mut put = |at: usize, bytes: &[u8]| header[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, name);
    put(100, b"0000644\0");
    put(108, b"0000000\0");
    put(116, b"0000000\0");
    put(124, format!("{:011o}\0", data.len()).as_bytes());
    put(136, b"00000000000\0");
    put(156, &[kind]);
    put(257, b"ustar\x0000");
    let total = sum(&header);
    header[148..156].copy_from_slice(format!("{total:06o}\0 ").as_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(BLOCK), 0);
}
