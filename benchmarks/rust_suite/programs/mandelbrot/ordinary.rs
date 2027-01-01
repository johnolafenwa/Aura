//! Draws the Mandelbrot set as a one-bit picture (Benchmarks Game), one row at a
//! time with rayon, and prints the points inside and a checksum of the picture.
use rayon::prelude::*;

const STEPS: usize = 49;

fn inside(cr: f64, ci: f64) -> bool {
    let (mut zr, mut zi) = (cr, ci);
    let (mut tr, mut ti) = (zr * zr, zi * zi);
    for _ in 0..STEPS {
        zi = (zr + zr) * zi + ci;
        zr = tr - ti + cr;
        tr = zr * zr;
        ti = zi * zi;
        if tr + ti > 4.0 {
            return false;
        }
    }
    true
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let size = size / 8 * 8;
    let scale = 2.0 / size as f64;
    let mut picture = vec![0u8; size * size / 8];
    picture
        .par_chunks_mut(size / 8)
        .enumerate()
        .for_each(|(y, row)| {
            let ci = y as f64 * scale - 1.0;
            for (x, byte) in row.iter_mut().enumerate() {
                for bit in 0..8 {
                    let cr = (x * 8 + bit) as f64 * scale - 1.5;
                    *byte = *byte << 1 | inside(cr, ci) as u8;
                }
            }
        });
    let inside: u32 = picture.iter().map(|byte| byte.count_ones()).sum();
    let checksum = picture
        .iter()
        .fold(0, |sum, byte| (sum * 31 + *byte as u64) % 1000000007);
    println!("mandelbrot size={size} inside={inside} checksum={checksum}");
}
