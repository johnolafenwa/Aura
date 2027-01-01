//! Makes smaller copies of a photo with fast_image_resize, which filters with
//! SIMD in fixed point. A pixel can differ by one from the image crate's.
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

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
    let photo = ImageRef::new(1600, 1200, &pixels, PixelType::U8x3).unwrap();
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    let mut resizer = Resizer::new();
    let mut bytes = 0;
    let mut light = 0;
    for turn in 0..turns as u32 {
        let (width, height) = (640 - turn % 5 * 100, 480 - turn % 5 * 75);
        let mut small = Image::new(width, height, PixelType::U8x3);
        resizer.resize(&photo, &mut small, &options).unwrap();
        bytes += small.buffer().len() as u64;
        light += small
            .buffer()
            .iter()
            .map(|value| u64::from(*value))
            .sum::<u64>();
    }
    println!(
        "image_resize turns={turns} bytes={bytes} average={}",
        light / bytes
    );
    if std::env::args().len() > 2 {
        println!("light={light}");
    }
}
