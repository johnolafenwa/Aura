//! Encodes an image in the QOI format and decodes it again with the image crate.
use image::codecs::qoi::{QoiDecoder, QoiEncoder};
use image::{DynamicImage, ExtendedColorType, ImageEncoder};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Flat areas, gradients and noise, with a soft edge in the alpha channel.
fn generate(width: i64, height: i64) -> Vec<u8> {
    let mut rng = Rng { state: 113 };
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let tile = x / 64 + y / 64 * 7;
            let (mut red, mut green, mut blue) = (tile * 37, tile * 91, tile * 53);
            match tile % 4 {
                1 => (red, green) = (x + y, x / 2),
                2 => {
                    let noise = rng.next();
                    (red, green, blue) = (noise, noise / 256, noise / 65536);
                }
                3 => green = x * 3 + rng.next() % 5,
                _ => {}
            }
            let alpha = if x > 16 { 255 } else { x * 15 };
            pixels.extend([red as u8, green as u8, blue as u8, alpha as u8]);
        }
    }
    pixels
}

fn main() {
    let turns: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let (width, height) = (800, 600);
    let pixels = generate(width, height);
    let mut encoded = Vec::new();
    let mut same = 0;
    for _ in 0..turns {
        encoded = Vec::new();
        QoiEncoder::new(&mut encoded)
            .write_image(
                &pixels,
                width as u32,
                height as u32,
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        let decoder = QoiDecoder::new(encoded.as_slice()).unwrap();
        let decoded = DynamicImage::from_decoder(decoder).unwrap();
        same += usize::from(decoded.as_bytes() == pixels);
    }
    println!(
        "image_qoi turns={turns} same={same} encoded={}",
        encoded.len()
    );
}
