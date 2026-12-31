//! Turns speech into log-mel features, the input of models such as Whisper.
//!
//! Each clip is cut into overlapping frames. A frame goes through a Hann window, a fast
//! Fourier transform and 80 mel filters, and the logarithms are scaled as Whisper does.
//! Making the recording is not timed as work.
use std::f64::consts::TAU;
use std::time::Instant;

const RATE: usize = 16000;
const RECORDING: usize = 960000;
const WINDOW: usize = 400;
const SIZE: usize = 512;
const HOP: usize = 160;
const BINS: usize = 257;
const MELS: usize = 80;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Two gliding tones that fade in and out, with noise, as 16-bit samples.
fn make_recording(rng: &mut Rng) -> Vec<i16> {
    let (mut low, mut high) = (0.0, 0.0);
    (0..RECORDING)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            low += 150.0 + 90.0 * (t * 1.7).sin();
            high += 1900.0 + 1300.0 * (t * 0.6).sin();
            let loudness = 0.5 + 0.5 * (t * 5.0).sin();
            let tone = 9000.0 * (TAU * low / RATE as f64).sin()
                + 3000.0 * (TAU * high / RATE as f64).sin();
            let noise = (rng.next() % 401 - 200) as f64;
            (tone * loudness + noise) as i16
        })
        .collect()
}

fn mel(hertz: f64) -> f64 {
    2595.0 * (1.0 + hertz / 700.0).log10()
}

fn hertz(mel: f64) -> f64 {
    700.0 * (10f64.powf(mel / 2595.0) - 1.0)
}

/// Triangles that are evenly spaced on the mel scale. Each has a weight for every bin.
fn mel_filters() -> Vec<Vec<f64>> {
    let top = mel(RATE as f64 / 2.0);
    let edges: Vec<f64> = (0..MELS + 2)
        .map(|i| hertz(top * i as f64 / (MELS + 1) as f64))
        .collect();
    edges
        .windows(3)
        .map(|edge| {
            (0..BINS)
                .map(|bin| {
                    let at = (bin * RATE) as f64 / SIZE as f64;
                    let rising = (at - edge[0]) / (edge[1] - edge[0]);
                    let falling = (edge[2] - at) / (edge[2] - edge[1]);
                    rising.min(falling).max(0.0) * 2.0 / (edge[2] - edge[0])
                })
                .collect()
        })
        .collect()
}

struct Fourier {
    turns_re: Vec<f64>,
    turns_im: Vec<f64>,
}

impl Fourier {
    fn new() -> Fourier {
        let angles = (0..SIZE / 2).map(|k| -TAU * k as f64 / SIZE as f64);
        Fourier {
            turns_re: angles.clone().map(f64::cos).collect(),
            turns_im: angles.map(f64::sin).collect(),
        }
    }

    /// In place, for a power of two.
    fn transform(&self, re: &mut [f64], im: &mut [f64]) {
        let n = re.len();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut width = 2;
        while width <= n {
            let half = width / 2;
            let step = n / width;
            for start in (0..n).step_by(width) {
                for k in 0..half {
                    let (turn_re, turn_im) = (self.turns_re[k * step], self.turns_im[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let moved_re = re[b] * turn_re - im[b] * turn_im;
                    let moved_im = re[b] * turn_im + im[b] * turn_re;
                    re[b] = re[a] - moved_re;
                    im[b] = im[a] - moved_im;
                    re[a] += moved_re;
                    im[a] += moved_im;
                }
            }
            width *= 2;
        }
    }
}

/// The sample at a place of the clip, which is mirrored at both ends.
fn mirrored(clip: &[i16], at: isize) -> f64 {
    let mut place = at.unsigned_abs();
    if place >= clip.len() {
        place = 2 * (clip.len() - 1) - place;
    }
    clip[place] as f64 / 32768.0
}

/// One row for each frame and one column for each mel filter.
fn log_mel(clip: &[i16], window: &[f64], filters: &[Vec<f64>], fourier: &Fourier) -> Vec<Vec<f64>> {
    let mut rows = Vec::new();
    let mut loudest = -10.0f64;
    let offset = (SIZE - WINDOW) as isize / 2 - SIZE as isize / 2;
    for frame in 0..clip.len() / HOP {
        let mut re = vec![0.0; SIZE];
        let mut im = vec![0.0; SIZE];
        for (i, weight) in window.iter().enumerate() {
            let at = (frame * HOP + i) as isize + offset;
            re[i + (SIZE - WINDOW) / 2] = mirrored(clip, at) * weight;
        }
        fourier.transform(&mut re, &mut im);
        let power: Vec<f64> = (0..BINS)
            .map(|bin| re[bin] * re[bin] + im[bin] * im[bin])
            .collect();
        let row: Vec<f64> = filters
            .iter()
            .map(|filter| {
                let energy: f64 = filter.iter().zip(&power).map(|(w, p)| w * p).sum();
                energy.max(1e-10).log10()
            })
            .collect();
        loudest = row.iter().copied().fold(loudest, f64::max);
        rows.push(row);
    }
    for value in rows.iter_mut().flatten() {
        *value = (value.max(loudest - 8.0) + 4.0) / 4.0;
    }
    rows
}

fn main() {
    let clips: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let seconds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let length = seconds * RATE;
    let mut rng = Rng { state: 309 };
    let recording = make_recording(&mut rng);
    let window: Vec<f64> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (TAU * i as f64 / WINDOW as f64).cos())
        .collect();
    let filters = mel_filters();
    let fourier = Fourier::new();
    let mut frames = 0;
    let (mut sum, mut squares, mut slope) = (0.0, 0.0, 0.0);
    let started = Instant::now();
    for _ in 0..clips {
        let first = rng.next() as usize % (RECORDING - length);
        for row in log_mel(
            &recording[first..first + length],
            &window,
            &filters,
            &fourier,
        ) {
            for (place, value) in row.iter().enumerate() {
                sum += value;
                squares += value * value;
                slope += value * (place * (frames % 3)) as f64;
            }
            frames += 1;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let values = (frames * MELS) as f64;
    println!(
        "mel_spectrogram clips={clips} frames={frames} mean={:.4} square={:.4} slope={:.3}",
        sum / values,
        squares / values,
        slope / values
    );
}
