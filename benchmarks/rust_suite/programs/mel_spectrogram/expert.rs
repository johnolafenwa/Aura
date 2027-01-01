//! Turns speech into log-mel features, the input of models such as Whisper.
//!
//! Uses the real transform of realfft in 32-bit floats, keeps only the part of each filter
//! that is not zero, and takes eight logarithms at a time. Making the recording is not
//! timed as work.
use realfft::RealFftPlanner;
use std::f64::consts::TAU;
use std::time::Instant;
use wide::f32x8;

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

/// A triangle on the mel scale: its first bin, and its weights from there on.
struct Filter {
    first: usize,
    weights: Vec<f32>,
}

fn mel_filters() -> Vec<Filter> {
    let top = mel(RATE as f64 / 2.0);
    let edges: Vec<f64> = (0..MELS + 2)
        .map(|i| hertz(top * i as f64 / (MELS + 1) as f64))
        .collect();
    edges
        .windows(3)
        .map(|edge| {
            let weight = |bin: usize| {
                let at = (bin * RATE) as f64 / SIZE as f64;
                let rising = (at - edge[0]) / (edge[1] - edge[0]);
                let falling = (edge[2] - at) / (edge[2] - edge[1]);
                (rising.min(falling).max(0.0) * 2.0 / (edge[2] - edge[0])) as f32
            };
            let first = (0..BINS).find(|&bin| weight(bin) > 0.0).unwrap_or(0);
            Filter {
                first,
                weights: (first..BINS)
                    .map(weight)
                    .take_while(|&weight| weight > 0.0)
                    .collect(),
            }
        })
        .collect()
}

fn main() {
    let clips: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let seconds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let length = seconds * RATE;
    let mut rng = Rng { state: 309 };
    let recording = make_recording(&mut rng);
    let pad = SIZE / 2;
    let scaled: Vec<f32> = recording
        .iter()
        .map(|&sample| sample as f32 / 32768.0)
        .collect();
    let window: Vec<f32> = (0..WINDOW)
        .map(|i| (0.5 - 0.5 * (TAU * i as f64 / WINDOW as f64).cos()) as f32)
        .collect();
    let filters = mel_filters();
    let fourier = RealFftPlanner::<f32>::new().plan_fft_forward(SIZE);
    let mut scratch = fourier.make_scratch_vec();
    let mut input = fourier.make_input_vec();
    let mut spectrum = fourier.make_output_vec();
    let mut padded = vec![0.0; length + 2 * pad];
    let mut power = [0.0f32; BINS];
    let mut rows = vec![[f32x8::ZERO; MELS / 8]; length / HOP];
    let places: [f32x8; MELS / 8] =
        std::array::from_fn(|part| std::array::from_fn(|i| (part * 8 + i) as f32).into());
    let mut frames = 0;
    let (mut sum, mut squares, mut slope) = (0.0, 0.0, 0.0);
    let started = Instant::now();
    for _ in 0..clips {
        let first = rng.next() as usize % (RECORDING - length);
        let clip = &scaled[first..first + length];
        padded[pad..pad + length].copy_from_slice(clip);
        for i in 0..pad {
            padded[pad - 1 - i] = clip[i + 1];
            padded[pad + length + i] = clip[length - 2 - i];
        }
        let mut loudest = f32x8::splat(-10.0);
        for (frame, row) in rows.iter_mut().enumerate() {
            let start = frame * HOP + (SIZE - WINDOW) / 2;
            input.fill(0.0);
            for ((value, sample), weight) in input[(SIZE - WINDOW) / 2..]
                .iter_mut()
                .zip(&padded[start..start + WINDOW])
                .zip(&window)
            {
                *value = sample * weight;
            }
            fourier
                .process_with_scratch(&mut input, &mut spectrum, &mut scratch)
                .expect("the buffers have the right sizes");
            for (power, value) in power.iter_mut().zip(&spectrum) {
                *power = value.norm_sqr();
            }
            for (filters, out) in filters.chunks(8).zip(row) {
                let mut energies = [0.0; 8];
                for (energy, filter) in energies.iter_mut().zip(filters) {
                    let bins = &power[filter.first..filter.first + filter.weights.len()];
                    *energy = filter.weights.iter().zip(bins).map(|(w, p)| w * p).sum();
                }
                *out = f32x8::from(energies).max(f32x8::splat(1e-10)).log10();
                loudest = loudest.max(*out);
            }
        }
        let floor = loudest.to_array().into_iter().fold(f32::MIN, f32::max) - 8.0;
        for row in &rows {
            let (mut row_sum, mut row_squares, mut row_slope) =
                (f32x8::ZERO, f32x8::ZERO, f32x8::ZERO);
            for (value, place) in row.iter().zip(&places) {
                let value = (value.max(f32x8::splat(floor)) + 4.0) * 0.25;
                row_sum += value;
                row_squares += value * value;
                row_slope += value * *place;
            }
            sum += row_sum.reduce_add() as f64;
            squares += row_squares.reduce_add() as f64;
            slope += row_slope.reduce_add() as f64 * (frames % 3) as f64;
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
