//! Encodes bytes as hexadecimal and base64 and reads them back.
const DIGITS: &[u8; 16] = b"0123456789abcdef";
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn hex_encode(data: &[u8]) -> String {
    let mut out = Vec::with_capacity(data.len() * 2);
    for &value in data {
        out.push(DIGITS[(value >> 4) as usize]);
        out.push(DIGITS[(value & 15) as usize]);
    }
    String::from_utf8(out).unwrap()
}

fn hex_decode(text: &str) -> Vec<u8> {
    let digit = |code: u8| (code as char).to_digit(16).unwrap() as u8;
    text.as_bytes()
        .chunks(2)
        .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
        .collect()
}

fn base64_encode(data: &[u8]) -> String {
    let mut out = Vec::with_capacity(data.len() / 3 * 4 + 4);
    for part in data.chunks(3) {
        let bits = (part[0] as u32) << 16
            | (*part.get(1).unwrap_or(&0) as u32) << 8
            | *part.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= part.len() {
                LETTERS[(bits >> (18 - 6 * k) & 63) as usize]
            } else {
                b'='
            });
        }
    }
    String::from_utf8(out).unwrap()
}

fn base64_decode(text: &str) -> Vec<u8> {
    let mut table = [0u32; 256];
    for (i, &letter) in LETTERS.iter().enumerate() {
        table[letter as usize] = i as u32;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for part in text.as_bytes().chunks(4) {
        let bits = part
            .iter()
            .fold(0, |bits, &code| bits << 6 | table[code as usize]);
        out.push((bits >> 16) as u8);
        if part[2] != b'=' {
            out.push((bits >> 8) as u8);
        }
        if part[3] != b'=' {
            out.push(bits as u8);
        }
    }
    out
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut data = Vec::new();
    let mut seed = 13;
    for _ in 0..n {
        seed = step(seed);
        data.push((seed % 256) as u8);
    }
    let hexed = hex_encode(&data);
    let coded = base64_encode(&data);
    let mut same = 0;
    let back = hex_decode(&hexed);
    if back == data {
        same += 1;
    }
    let total: i64 = back.iter().map(|&value| value as i64).sum();
    if base64_decode(&coded) == data {
        same += 1;
    }
    println!(
        "bytes_round_trip n={n} same={same} total={total} sizes={},{}",
        hexed.len(),
        coded.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
