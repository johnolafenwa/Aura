//! Turns a photo by a quarter, darkens it, lays a mark over it, and mirrors it. Each pixel
//! is one 32-bit number: alpha, red, green and blue.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Photo {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

fn make_photo(width: usize, height: usize, rng: &mut Rng) -> Photo {
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let noise = (rng.next() % 32) as u32;
            let red = (x * 200 / width) as u32 + noise;
            let green = (y * 200 / height) as u32 + noise;
            pixels.push(0xff000000 | red << 16 | green << 8 | noise);
        }
    }
    Photo {
        width,
        height,
        pixels,
    }
}

fn turn(photo: &Photo) -> Photo {
    let mut pixels = Vec::new();
    for y in 0..photo.width {
        for x in 0..photo.height {
            pixels.push(photo.pixels[(photo.height - 1 - x) * photo.width + y]);
        }
    }
    Photo {
        width: photo.height,
        height: photo.width,
        pixels,
    }
}

fn darken(photo: &mut Photo, part: u32) {
    for pixel in &mut photo.pixels {
        let red = (*pixel >> 16 & 255) * part >> 8;
        let green = (*pixel >> 8 & 255) * part >> 8;
        let blue = (*pixel & 255) * part >> 8;
        *pixel = *pixel & 0xff000000 | red << 16 | green << 8 | blue;
    }
}

/// Lays a half-clear white square with `side` pixels over the middle.
fn add_mark(photo: &mut Photo, side: usize) {
    let left = (photo.width - side) / 2;
    let top = (photo.height - side) / 2;
    for y in top..top + side {
        for x in left..left + side {
            let old = photo.pixels[y * photo.width + x];
            photo.pixels[y * photo.width + x] = (old >> 1 & 0x7f7f7f7f) + 0x7f7f7f7f;
        }
    }
}

fn mirror(photo: &mut Photo) {
    for y in 0..photo.height {
        for x in 0..photo.width / 2 {
            photo
                .pixels
                .swap(y * photo.width + x, (y + 1) * photo.width - 1 - x);
        }
    }
}

fn main() {
    let width: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let height = width * 3 / 4;
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 257 };
    let mut photo = make_photo(width, height, &mut rng);
    for _ in 0..rounds {
        photo = turn(&photo);
        darken(&mut photo, 250);
        add_mark(&mut photo, height / 4);
        mirror(&mut photo);
    }
    let mut checksum = 0;
    for &pixel in &photo.pixels {
        checksum = (checksum * 31 + pixel as u64) % 1000000007;
    }
    println!(
        "photo_turn width={} height={} rounds={rounds} checksum={checksum}",
        photo.width, photo.height
    );
}
