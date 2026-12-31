// Gzip decompression: many reads of one compressed log (see gunzip.au). It
// uses zlib-rs, the decoder Aura's own gzip module links.
use std::io::{Read, Write};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn log(n: i64) -> Vec<u8> {
    let paths = ["/", "/index.html", "/api/orders", "/api/users/profile", "/static/app.js"];
    let mut rng = Rng { state: 17 };
    let mut lines = Vec::new();
    for i in 0..n {
        let path = paths[(rng.next() % 5) as usize];
        let status = [200, 200, 200, 304, 404, 500][(rng.next() % 6) as usize];
        let size = rng.next() % 100000;
        writeln!(lines, "{} GET {path} {status} {size}", 1700000000 + i).unwrap();
    }
    lines
}

fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let plain = log(n);
    let mut encoder =
        flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
    encoder.write_all(&plain).unwrap();
    let packed = encoder.finish().unwrap();
    let mut total = 0i64;
    let mut same = true;
    for i in 0..40usize {
        let mut data = Vec::new();
        flate2::read::MultiGzDecoder::new(&packed[..]).read_to_end(&mut data).unwrap();
        total += data.len() as i64 + data[i * 7 % data.len()] as i64;
        if i == 0 {
            same = data == plain;
        }
    }
    println!("gunzip bytes={} total={total} same={same}", plain.len());
}
