//! Loads every tensor of a safetensors file into float32 arrays and checks them.
//!
//! Maps the file, reads the header with the safetensors crate, and adds up each tensor in
//! the pass that copies it. Writing the model is not timed.
use memmap2::Mmap;
use safetensors::{Dtype, SafeTensors};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::fs::File;
use std::io;
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Serialize)]
struct Entry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: (usize, usize),
}

fn model_shapes(layers: usize, width: usize) -> BTreeMap<String, Vec<usize>> {
    let mut shapes = BTreeMap::new();
    shapes.insert("lm_head.weight".to_string(), vec![1000, width]);
    shapes.insert("model.embed_tokens.weight".to_string(), vec![1000, width]);
    for layer in 0..layers {
        let start = format!("model.layers.{layer}");
        for name in ["q_proj", "k_proj", "v_proj", "o_proj"] {
            shapes.insert(
                format!("{start}.self_attn.{name}.weight"),
                vec![width, width],
            );
        }
        for (name, shape) in [
            ("mlp.gate_proj", vec![width * 3, width]),
            ("mlp.up_proj", vec![width * 3, width]),
            ("mlp.down_proj", vec![width, width * 3]),
            ("input_layernorm", vec![width]),
            ("post_attention_layernorm", vec![width]),
        ] {
            shapes.insert(format!("{start}.{name}.weight"), shape);
        }
    }
    shapes.insert("model.norm.weight".to_string(), vec![width]);
    shapes
}

/// The bits of a float32 between -0.25 and 0.25, but never close to zero.
fn random_bits(rng: &mut Rng) -> u32 {
    let r = rng.next() as u32;
    (r & 1) << 31 | (117 + (r >> 1 & 7)) << 23 | (r >> 4 & 8388607)
}

fn write_model(path: &str, layers: usize, width: usize, rng: &mut Rng) -> io::Result<()> {
    let mut header = BTreeMap::new();
    header.insert(
        "__metadata__".to_string(),
        serde_json::json!({"format": "pt"}),
    );
    let mut size = 0;
    for (name, shape) in model_shapes(layers, width) {
        let end = size + shape.iter().product::<usize>() * 4;
        let entry = Entry {
            dtype: "F32".to_string(),
            shape,
            data_offsets: (size, end),
        };
        header.insert(name, serde_json::to_value(entry)?);
        size = end;
    }
    let mut text = serde_json::to_string(&header)?;
    while text.len() % 8 != 0 {
        text.push(' ');
    }
    let mut data = Vec::with_capacity(8 + text.len() + size);
    data.extend((text.len() as u64).to_le_bytes());
    data.extend(text.as_bytes());
    for _ in 0..size / 4 {
        data.extend(random_bits(rng).to_le_bytes());
    }
    fs::write(path, data)
}

/// What one tensor adds to the report.
#[derive(Default)]
struct Summary {
    squares: f64,
    largest: f32,
    bit_sum: u64,
}

/// Copies the values, and adds them up in lanes while they are at hand.
fn load(data: &[u8], values: &mut Vec<f32>) -> Summary {
    let mut summary = Summary::default();
    for block in data.as_chunks::<4>().0.chunks(1024) {
        let start = values.len();
        values.extend(block.iter().map(|bytes| f32::from_le_bytes(*bytes)));
        let mut squares = [0.0f32; 16];
        let mut largest = [0.0f32; 16];
        let mut low = 0;
        let mut high = 0;
        for part in values[start..].chunks(16) {
            for (lane, value) in part.iter().enumerate() {
                squares[lane] += value * value;
                largest[lane] = if value.abs() > largest[lane] {
                    value.abs()
                } else {
                    largest[lane]
                };
            }
            for value in part {
                low += value.to_bits() & 0xffff;
                high += value.to_bits() >> 16;
            }
        }
        summary.squares += squares.iter().map(|&sum| sum as f64).sum::<f64>();
        summary.largest = largest.iter().copied().fold(summary.largest, f32::max);
        summary.bit_sum += low as u64 + ((high as u64) << 16);
    }
    summary
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let path = format!("{}/model.safetensors", args[1]);
    let (layers, width) = (args[2].parse()?, args[3].parse()?);
    write_model(&path, layers, width, &mut Rng { state: 313 })?;
    let started = Instant::now();
    // SAFETY: nothing else changes the file while it is mapped.
    let map = unsafe { Mmap::map(&File::open(&path)?)? };
    let file = SafeTensors::deserialize(&map)?;
    let mut tensors = file.tensors();
    tensors.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let mut loaded = Vec::with_capacity(tensors.len());
    let (mut squares, mut largest, mut checksum) = (0.0, 0.0f32, 0);
    for (name, view) in &tensors {
        if view.dtype() != Dtype::F32 {
            return Err(format!("{name} is not F32").into());
        }
        let mut values = Vec::with_capacity(view.data().len() / 4);
        let summary = load(view.data(), &mut values);
        squares += summary.squares;
        largest = largest.max(summary.largest);
        checksum = (checksum * 31 + summary.bit_sum + name.len() as u64) % 1000000007;
        loaded.push(values);
    }
    println!(
        "safetensors_load tensors={} parameters={} norm={:.4} largest={largest:.6} checksum={checksum}",
        loaded.len(),
        loaded.iter().map(Vec::len).sum::<usize>(),
        squares.sqrt()
    );
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    Ok(())
}
