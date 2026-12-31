//! Makes smaller copies of a photo with a triangle filter, as the image crate
//! does.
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

struct Image {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

/// The source pixels that make up one output pixel.
struct Window {
    first: usize,
    weights: Vec<f32>,
}

fn windows(source: usize, target: usize) -> Vec<Window> {
    let ratio = source as f32 / target as f32;
    let scale = ratio.max(1.0);
    (0..target)
        .map(|index| {
            let middle = (index as f32 + 0.5) * ratio;
            let first = ((middle - scale).floor().max(0.0) as usize).min(source - 1);
            let last = ((middle + scale).ceil() as usize)
                .max(first + 1)
                .min(source);
            let mut weights: Vec<f32> = (first..last)
                .map(|position| {
                    let distance = ((position as f32 - (middle - 0.5)) / scale).abs();
                    if distance < 1.0 {
                        1.0 - distance
                    } else {
                        0.0
                    }
                })
                .collect();
            let total: f32 = weights.iter().sum();
            for weight in &mut weights {
                *weight /= total;
            }
            Window { first, weights }
        })
        .collect()
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 255.0) + 0.5) as u8
}

fn resize(image: &Image, width: usize, height: usize) -> Image {
    // Down the columns first, in f32, then along the rows.
    let row = image.width * 3;
    let mut tall = Vec::new();
    for window in windows(image.height, height) {
        for x in 0..row {
            let mut value = 0.0;
            for (offset, weight) in window.weights.iter().enumerate() {
                value += f32::from(image.pixels[(window.first + offset) * row + x]) * weight;
            }
            tall.push(value);
        }
    }
    let columns = windows(image.width, width);
    let mut pixels = Vec::new();
    for y in 0..height {
        for window in &columns {
            let (mut red, mut green, mut blue) = (0.0, 0.0, 0.0);
            for (offset, weight) in window.weights.iter().enumerate() {
                let at = y * row + (window.first + offset) * 3;
                red += tall[at] * weight;
                green += tall[at + 1] * weight;
                blue += tall[at + 2] * weight;
            }
            pixels.extend([to_byte(red), to_byte(green), to_byte(blue)]);
        }
    }
    Image {
        width,
        height,
        pixels,
    }
}

fn main() {
    let turns: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let photo = Image {
        width: 1600,
        height: 1200,
        pixels: generate(1600, 1200),
    };
    let mut bytes = 0;
    let mut light = 0;
    for turn in 0..turns {
        let small = resize(&photo, 640 - turn % 5 * 100, 480 - turn % 5 * 75);
        bytes += small.pixels.len() as u64;
        light += small
            .pixels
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
