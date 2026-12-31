//! Makes smaller copies of a photo with the image crate's triangle filter.
use image::imageops::{resize, FilterType};
use image::RgbImage;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn generate(width: u64, height: u64) -> Vec<u8> {
    let mut rng = Rng { state: 127 };
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            pixels.push((x * x / 512 + y) as u8);
            pixels.push((x + y * y / 256 + (rng.next() % 16) as u64) as u8);
            pixels.push((x * y / 1024) as u8);
        }
    }
    pixels
}

fn main() {
    let turns: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let pixels = generate(1600, 1200);
    let photo = RgbImage::from_raw(1600, 1200, pixels).unwrap();
    let mut bytes = 0;
    let mut light = 0;
    for turn in 0..turns as u32 {
        let (width, height) = (640 - turn % 5 * 100, 480 - turn % 5 * 75);
        let small = resize(&photo, width, height, FilterType::Triangle);
        bytes += small.len() as u64;
        light += small.iter().map(|value| u64::from(*value)).sum::<u64>();
    }
    println!(
        "image_resize turns={turns} bytes={bytes} average={}",
        light / bytes
    );
    if std::env::args().len() > 2 {
        println!("light={light}");
    }
}
