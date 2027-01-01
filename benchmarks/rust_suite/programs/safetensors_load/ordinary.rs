//! Loads every tensor of a safetensors file into float32 arrays and checks them.
//!
//! The file starts with the length of a JSON header, which gives the type, shape and place
//! of each tensor. The program writes a small Llama-shaped model first, which is not timed.
use memmap2::Mmap;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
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

#[derive(Serialize, Deserialize)]
struct Entry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: (usize, usize),
}

impl Entry {
    fn count(&self) -> usize {
        self.shape.iter().product()
    }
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

struct Loaded {
    name: String,
    values: Vec<f32>,
    bit_sum: u64,
}

/// Checks that the tensors fill the data without gaps, as the format asks.
fn parse_header(text: &[u8], size: usize) -> io::Result<BTreeMap<String, Entry>> {
    let fields: BTreeMap<String, serde_json::Value> = serde_json::from_slice(text)?;
    let mut entries = BTreeMap::new();
    let mut spans = Vec::new();
    for (name, field) in fields {
        if name == "__metadata__" {
            continue;
        }
        let entry: Entry = serde_json::from_value(field)?;
        if entry.dtype != "F32" {
            return Err(io::Error::other(format!("{name} is not F32")));
        }
        let (start, end) = entry.data_offsets;
        if end - start != entry.count() * 4 {
            return Err(io::Error::other(format!("{name} has the wrong length")));
        }
        spans.push((start, end));
        entries.insert(name, entry);
    }
    spans.sort();
    let mut covered = 0;
    for (start, end) in spans {
        if start != covered {
            return Err(io::Error::other("the tensors leave a gap or overlap"));
        }
        covered = end;
    }
    if covered != size {
        return Err(io::Error::other("the data has the wrong length"));
    }
    Ok(entries)
}

fn load(path: &str) -> io::Result<Vec<Loaded>> {
    // SAFETY: nothing else changes the file while it is mapped.
    let data = unsafe { Mmap::map(&File::open(path)?)? };
    let (length, rest) = data
        .split_first_chunk()
        .ok_or(io::ErrorKind::UnexpectedEof)?;
    let (header, data) = rest.split_at(u64::from_le_bytes(*length) as usize);
    let mut tensors = Vec::new();
    for (name, entry) in parse_header(header, data.len())? {
        let mut values = Vec::with_capacity(entry.count());
        let mut bit_sum = 0;
        for part in data[entry.data_offsets.0..entry.data_offsets.1]
            .as_chunks::<4>()
            .0
            .iter()
        {
            let bits = u32::from_le_bytes([part[0], part[1], part[2], part[3]]);
            bit_sum += bits as u64;
            values.push(f32::from_bits(bits));
        }
        tensors.push(Loaded {
            name,
            values,
            bit_sum,
        });
    }
    Ok(tensors)
}

fn report(tensors: &[Loaded]) {
    let mut parameters = 0;
    let mut squares = 0.0;
    let mut largest = 0.0f32;
    let mut checksum = 0;
    for tensor in tensors {
        parameters += tensor.values.len();
        squares += tensor
            .values
            .iter()
            .map(|&value| value as f64 * value as f64)
            .sum::<f64>();
        largest = tensor
            .values
            .iter()
            .fold(largest, |largest, value| largest.max(value.abs()));
        checksum = (checksum * 31 + tensor.bit_sum + tensor.name.len() as u64) % 1000000007;
    }
    println!(
        "safetensors_load tensors={} parameters={parameters} norm={:.4} largest={largest:.6} checksum={checksum}",
        tensors.len(),
        squares.sqrt()
    );
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let path = format!("{}/model.safetensors", args[1]);
    let (layers, width) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    write_model(&path, layers, width, &mut Rng { state: 313 })?;
    let started = Instant::now();
    let tensors = load(&path)?;
    report(&tensors);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    Ok(())
}
