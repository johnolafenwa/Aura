//! Saves the tensors of a model as a safetensors file, byte for byte as the library does.
//!
//! Hands the memory of each tensor to the safetensors crate, which writes it in one piece.
//! Only saving is timed as work.
use memmap2::Mmap;
use safetensors::{serialize_to_file, Dtype, SafeTensorError, View};
use std::borrow::Cow;
use std::collections::HashMap;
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

enum Values {
    Floats(Vec<f32>),
    Numbers(Vec<i64>),
}

struct Tensor {
    shape: Vec<usize>,
    values: Values,
}

/// Values between about -0.24 and 0.24, that a float32 holds exactly.
fn random_tensor(shape: Vec<usize>, rng: &mut Rng) -> Tensor {
    let count = shape.iter().product();
    let values = (0..count)
        .map(|_| ((rng.next() % 2000001 - 1000000) as f64 / 4194304.0) as f32)
        .collect();
    Tensor {
        shape,
        values: Values::Floats(values),
    }
}

fn make_model(layers: usize, width: usize, rng: &mut Rng) -> HashMap<String, Tensor> {
    let mut model = HashMap::new();
    let embeddings = random_tensor(vec![1000, width], rng);
    model.insert("model.embed_tokens.weight".to_string(), embeddings);
    let positions = Tensor {
        shape: vec![2048],
        values: Values::Numbers((0..2048).collect()),
    };
    model.insert("model.position_ids".to_string(), positions);
    for layer in 0..layers {
        for (name, shape) in [
            ("self_attn.q_proj.weight", vec![width, width]),
            ("self_attn.k_proj.weight", vec![width, width]),
            ("self_attn.v_proj.weight", vec![width, width]),
            ("self_attn.o_proj.weight", vec![width, width]),
            ("mlp.up_proj.weight", vec![width * 4, width]),
            ("mlp.up_proj.bias", vec![width * 4]),
            ("mlp.down_proj.weight", vec![width, width * 4]),
            ("input_layernorm.weight", vec![width]),
        ] {
            model.insert(
                format!("model.layers.{layer}.{name}"),
                random_tensor(shape, rng),
            );
        }
    }
    model
}

impl View for &Tensor {
    fn dtype(&self) -> Dtype {
        match self.values {
            Values::Floats(_) => Dtype::F32,
            Values::Numbers(_) => Dtype::I64,
        }
    }

    fn shape(&self) -> &[usize] {
        &self.shape
    }

    // The format is little-endian, and so are the machines that this runs on.
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(match &self.values {
            Values::Floats(values) => bytemuck::cast_slice(values),
            Values::Numbers(values) => bytemuck::cast_slice(values),
        })
    }

    fn data_len(&self) -> usize {
        self.data().len()
    }
}

fn save(path: &str, model: &HashMap<String, Tensor>) -> Result<(), SafeTensorError> {
    let metadata = HashMap::from([("format".to_string(), "pt".to_string())]);
    serialize_to_file(model, Some(metadata), path.as_ref())
}

/// Adds up the file as 32-bit numbers, each with a weight for its place.
fn checksum(path: &str) -> io::Result<(usize, u64)> {
    // SAFETY: nothing else changes the file while it is mapped.
    let data = unsafe { Mmap::map(&File::open(path)?)? };
    let mut sum = 0;
    for words in data.as_chunks::<4>().0.chunks(1021) {
        sum += words
            .iter()
            .zip(1..)
            .map(|(word, weight)| u32::from_le_bytes(*word) as u64 * weight)
            .sum::<u64>();
        sum %= 1000000007;
    }
    Ok((data.len(), sum))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let path = format!("{}/model.safetensors", args[1]);
    let (layers, width) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    let model = make_model(layers, width, &mut Rng { state: 314 });
    let started = Instant::now();
    save(&path, &model)?;
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let (size, sum) = checksum(&path)?;
    println!(
        "safetensors_save tensors={} bytes={size} checksum={sum}",
        model.len()
    );
    Ok(())
}
