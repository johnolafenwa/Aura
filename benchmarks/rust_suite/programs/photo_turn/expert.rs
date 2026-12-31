//! Turns a photo by a quarter, darkens it and mirrors it in one pass over small squares, so
//! that the processor's cache holds what it works on. Two buffers take turns.
const SQUARE: usize = 16;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Darkens two channels at a time.
fn darken(pixel: u32, part: u32) -> u32 {
    let ends = (pixel & 0x00ff00ff) * part >> 8 & 0x00ff00ff;
    let green = (pixel >> 8 & 255) * part & 0xff00;
    pixel & 0xff000000 | ends | green
}

/// A quarter turn followed by a mirror image swaps rows and columns, from the far corner.
fn turn(from: &[u32], to: &mut [u32], width: usize, height: usize, part: u32) {
    for top in (0..width).step_by(SQUARE) {
        for left in (0..height).step_by(SQUARE) {
            for y in top..(top + SQUARE).min(width) {
                let right = (left + SQUARE).min(height);
                let target = &mut to[y * height + left..y * height + right];
                for (x, target) in target.iter_mut().enumerate() {
                    *target = darken(from[(left + x) * width + y], part);
                }
            }
        }
    }
}

fn add_mark(pixels: &mut [u32], width: usize, height: usize, side: usize) {
    // The mirror image of the square's left edge.
    let left = width - (width - side) / 2 - side;
    let top = (height - side) / 2;
    for row in pixels.chunks_exact_mut(width).skip(top).take(side) {
        for pixel in &mut row[left..left + side] {
            *pixel = (*pixel >> 1 & 0x7f7f7f7f) + 0x7f7f7f7f;
        }
    }
}

fn main() {
    let start: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let (mut width, mut height) = (start, start * 3 / 4);
    let side = height / 4;
    let mut rng = Rng { state: 257 };
    let mut photo = Vec::with_capacity(width * height);
    for y in 0..height {
        let green = (y * 200 / height) as u32;
        for x in 0..width {
            let noise = (rng.next() % 32) as u32;
            let red = (x * 200 / width) as u32 + noise;
            photo.push(0xff000000 | red << 16 | (green + noise) << 8 | noise);
        }
    }
    let mut next = vec![0; width * height];
    for _ in 0..rounds {
        turn(&photo, &mut next, width, height, 250);
        (width, height) = (height, width);
        add_mark(&mut next, width, height, side);
        std::mem::swap(&mut photo, &mut next);
    }
    let checksum = photo
        .iter()
        .fold(0, |sum, &pixel| (sum * 31 + pixel as u64) % 1000000007);
    println!("photo_turn width={width} height={height} rounds={rounds} checksum={checksum}");
}
