//! Turns photos of different sizes into normalised float batches for training a vision model.
//!
//! Each sample is a random crop, resized to a square with bilinear weights, sometimes
//! mirrored, and scaled with the ImageNet mean and deviation of each channel. Making the
//! photos is not timed as work.
use std::time::Instant;

const PHOTOS: usize = 48;
const SIDE: usize = 64;
const BATCH: usize = 32;
const CHANNELS: usize = 3;
const SMALLEST_CROP: usize = 24;
const MEANS: [f32; 3] = [0.485, 0.456, 0.406];
const DEVIATIONS: [f32; 3] = [0.229, 0.224, 0.225];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

/// Rows of red, green and blue bytes.
struct Photo {
    height: usize,
    width: usize,
    pixels: Vec<u8>,
}

fn make_photo(rng: &mut Rng) -> Photo {
    let height = 40 + rng.next() % 90;
    let width = 40 + rng.next() % 90;
    let down = rng.next() % 5;
    let right = rng.next() % 5;
    let mut pixels = Vec::with_capacity(height * width * CHANNELS);
    for y in 0..height {
        for x in 0..width {
            let noise = rng.next();
            for channel in 0..CHANNELS {
                let light = y * down + x * right + channel * 40 + ((noise >> (channel * 8)) & 63);
                pixels.push((light % 256) as u8);
            }
        }
    }
    Photo {
        height,
        width,
        pixels,
    }
}

struct Crop {
    top: usize,
    left: usize,
    height: usize,
    width: usize,
    mirrored: bool,
}

fn choose_crop(photo: &Photo, rng: &mut Rng) -> Crop {
    let height = SMALLEST_CROP + rng.next() % (photo.height - SMALLEST_CROP + 1);
    let width = SMALLEST_CROP + rng.next() % (photo.width - SMALLEST_CROP + 1);
    Crop {
        top: rng.next() % (photo.height - height + 1),
        left: rng.next() % (photo.width - width + 1),
        height,
        width,
        mirrored: rng.next() % 2 == 1,
    }
}

/// The two source places that each output place lies between, and the weight of the second.
struct Between {
    low: usize,
    high: usize,
    weight: f32,
}

fn places(size: usize) -> Vec<Between> {
    let scale = size as f64 / SIDE as f64;
    (0..SIDE)
        .map(|i| {
            let at = ((i as f64 + 0.5) * scale - 0.5).max(0.0);
            let low = (at as usize).min(size - 1);
            Between {
                low,
                high: (low + 1).min(size - 1),
                weight: (at - low as f64) as f32,
            }
        })
        .collect()
}

fn add_sample(photo: &Photo, crop: &Crop, place: usize, batch: &mut [f32]) {
    let rows = places(crop.height);
    let columns = places(crop.width);
    for (y, row) in rows.iter().enumerate() {
        let upper = (crop.top + row.low) * photo.width + crop.left;
        let lower = (crop.top + row.high) * photo.width + crop.left;
        for (x, column) in columns.iter().enumerate() {
            let out = if crop.mirrored { SIDE - 1 - x } else { x };
            for channel in 0..CHANNELS {
                let pixel = |at: usize| photo.pixels[at * CHANNELS + channel] as f32;
                let (a, b) = (pixel(upper + column.low), pixel(upper + column.high));
                let (c, d) = (pixel(lower + column.low), pixel(lower + column.high));
                let top = a + (b - a) * column.weight;
                let bottom = c + (d - c) * column.weight;
                let value = (top + (bottom - top) * row.weight) / 255.0;
                batch[((place * CHANNELS + channel) * SIDE + y) * SIDE + out] =
                    (value - MEANS[channel]) / DEVIATIONS[channel];
            }
        }
    }
}

#[derive(Default)]
struct Totals {
    values: usize,
    sum: f64,
    squares: f64,
    slope: f64,
}

impl Totals {
    fn add(&mut self, batch: &[f32]) {
        for (place, &value) in batch.iter().enumerate() {
            let (x, y) = (place % SIDE, place / SIDE % SIDE);
            let channel = place / (SIDE * SIDE) % CHANNELS;
            let value = value as f64;
            self.sum += value;
            self.squares += value * value;
            self.slope += value * (x + y * channel) as f64;
        }
        self.values += batch.len();
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 307 };
    let photos: Vec<Photo> = (0..PHOTOS).map(|_| make_photo(&mut rng)).collect();
    let mut totals = Totals::default();
    let mut mirrored = 0;
    let started = Instant::now();
    for first in (0..count).step_by(BATCH) {
        let samples = BATCH.min(count - first);
        let mut batch = vec![0.0; samples * CHANNELS * SIDE * SIDE];
        for place in 0..samples {
            let photo = &photos[rng.next() % PHOTOS];
            let crop = choose_crop(photo, &mut rng);
            add_sample(photo, &crop, place, &mut batch);
            mirrored += crop.mirrored as usize;
        }
        totals.add(&batch);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let values = totals.values as f64;
    println!(
        "image_batches samples={count} mirrored={mirrored} mean={:.5} square={:.5} slope={:.3}",
        totals.sum / values,
        totals.squares / values,
        totals.slope / values
    );
}
