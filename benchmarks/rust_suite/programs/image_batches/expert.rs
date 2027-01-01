//! Turns photos of different sizes into normalised float batches for training a vision model.
//!
//! Blends two whole rows of the photo at a time, then picks the columns, and does the
//! scaling in the same step. Making the photos is not timed as work.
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

/// Which source places an output place lies between, and the weight of the second.
#[derive(Clone, Copy, Default)]
struct Between {
    low: u32,
    high: u32,
    weight: f32,
}

fn places(size: usize) -> [Between; SIDE] {
    let scale = size as f64 / SIDE as f64;
    std::array::from_fn(|i| {
        let at = ((i as f64 + 0.5) * scale - 0.5).max(0.0);
        let low = (at as usize).min(size - 1);
        Between {
            low: low as u32,
            high: (low + 1).min(size - 1) as u32,
            weight: (at - low as f64) as f32,
        }
    })
}

type Plane = [[f32; SIDE]; SIDE];

fn add_sample(photo: &Photo, crop: &Crop, planes: &mut [Plane; CHANNELS]) {
    let mut columns = places(crop.width);
    if crop.mirrored {
        columns.reverse();
    }
    let mut blended = [[0.0f32; CHANNELS]; 130];
    let blended = &mut blended[..crop.width];
    for (y, row) in places(crop.height).iter().enumerate() {
        let source = |row: u32| {
            let start = ((crop.top + row as usize) * photo.width + crop.left) * CHANNELS;
            &photo.pixels[start..start + crop.width * CHANNELS]
        };
        for ((value, &upper), &lower) in blended
            .as_flattened_mut()
            .iter_mut()
            .zip(source(row.low))
            .zip(source(row.high))
        {
            let upper = upper as f32;
            *value = upper + (lower as f32 - upper) * row.weight;
        }
        let [red, green, blue] = planes;
        let rows = red[y].iter_mut().zip(&mut green[y]).zip(&mut blue[y]);
        for (((red, green), blue), column) in rows.zip(&columns) {
            let low = &blended[column.low as usize];
            let high = &blended[column.high as usize];
            let value =
                |channel: usize| low[channel] + (high[channel] - low[channel]) * column.weight;
            *red = value(0) * SCALES[0] - SHIFTS[0];
            *green = value(1) * SCALES[1] - SHIFTS[1];
            *blue = value(2) * SCALES[2] - SHIFTS[2];
        }
    }
}

const SCALES: [f32; 3] = [
    1.0 / 255.0 / DEVIATIONS[0],
    1.0 / 255.0 / DEVIATIONS[1],
    1.0 / 255.0 / DEVIATIONS[2],
];
const SHIFTS: [f32; 3] = [
    MEANS[0] / DEVIATIONS[0],
    MEANS[1] / DEVIATIONS[1],
    MEANS[2] / DEVIATIONS[2],
];

#[derive(Default)]
struct Totals {
    values: usize,
    sum: f64,
    squares: f64,
    slope: f64,
}

impl Totals {
    fn add(&mut self, planes: &[Plane; CHANNELS]) {
        const LANES: usize = 8;
        for (channel, plane) in planes.iter().enumerate() {
            for (y, row) in plane.iter().enumerate() {
                let (mut sum, mut squares, mut slope) = ([0.0; LANES], [0.0; LANES], [0.0; LANES]);
                let mut first = 0.0f32;
                for part in row.as_chunks::<LANES>().0 {
                    for lane in 0..LANES {
                        sum[lane] += part[lane];
                        squares[lane] += part[lane] * part[lane];
                        slope[lane] += part[lane] * (first + lane as f32);
                    }
                    first += LANES as f32;
                }
                let sum = sum.iter().sum::<f32>() as f64;
                self.sum += sum;
                self.squares += squares.iter().sum::<f32>() as f64;
                self.slope += slope.iter().sum::<f32>() as f64 + sum * (y * channel) as f64;
            }
        }
        self.values += CHANNELS * SIDE * SIDE;
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 307 };
    let photos: Vec<Photo> = (0..PHOTOS).map(|_| make_photo(&mut rng)).collect();
    let mut totals = Totals::default();
    let mut mirrored = 0;
    let started = Instant::now();
    let mut batch = vec![[[[0.0; SIDE]; SIDE]; CHANNELS]; BATCH];
    for first in (0..count).step_by(BATCH) {
        let samples = BATCH.min(count - first);
        for planes in &mut batch[..samples] {
            let photo = &photos[rng.next() % PHOTOS];
            let crop = choose_crop(photo, &mut rng);
            add_sample(photo, &crop, planes);
            mirrored += crop.mirrored as usize;
        }
        for planes in &batch[..samples] {
            totals.add(planes);
        }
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
