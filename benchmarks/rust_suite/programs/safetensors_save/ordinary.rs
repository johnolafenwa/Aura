//! Saves the tensors of a model as a safetensors file, byte for byte as the library does.
//!
//! The file starts with a JSON header that gives the type, shape and place of each tensor.
//! Wider types come first, then names in order. Only saving is timed as work.
use memmap2::Mmap;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter, Write};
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

struct Place<'a> {
    name: &'a str,
    size: usize,
    dtype: &'static str,
    tensor: &'a Tensor,
}

fn places(model: &HashMap<String, Tensor>) -> Vec<Place<'_>> {
    let mut result: Vec<Place> = model
        .iter()
        .map(|(name, tensor)| {
            let (size, dtype) = match tensor.values {
                Values::Floats(_) => (4, "F32"),
                Values::Numbers(_) => (8, "I64"),
            };
            Place {
                name,
                size,
                dtype,
                tensor,
            }
        })
        .collect();
    result.sort_by_key(|place| (Reverse(place.size), place.name));
    result
}

fn header_text(places: &[Place]) -> String {
    let mut text = r#"{"__metadata__":{"format":"pt"}"#.to_string();
    let mut start = 0;
    for place in places {
        let shape = &place.tensor.shape;
        let end = start + shape.iter().product::<usize>() * place.size;
        let sizes: Vec<String> = shape.iter().map(usize::to_string).collect();
        text += &format!(
            r#","{}":{{"dtype":"{}","shape":[{}],"data_offsets":[{start},{end}]}}"#,
            place.name,
            place.dtype,
            sizes.join(",")
        );
        start = end;
    }
    text.push('}');
    // Spaces at the end keep the data on a multiple of 8 bytes.
    while !text.len().is_multiple_of(8) {
        text.push(' ');
    }
    text
}

fn save(path: &str, model: &HashMap<String, Tensor>) -> io::Result<()> {
    let places = places(model);
    let header = header_text(&places);
    let mut file = BufWriter::new(File::create(path)?);
    file.write_all(&(header.len() as u64).to_le_bytes())?;
    file.write_all(header.as_bytes())?;
    for place in &places {
        match &place.tensor.values {
            Values::Floats(values) => {
                for value in values {
                    file.write_all(&value.to_le_bytes())?;
                }
            }
            Values::Numbers(values) => {
                for value in values {
                    file.write_all(&value.to_le_bytes())?;
                }
            }
        }
    }
    file.flush()
}

/// Adds up the file as 32-bit numbers, each with a weight for its place.
fn checksum(path: &str) -> io::Result<(usize, u64)> {
    // SAFETY: nothing else changes the file while it is mapped.
    let data = unsafe { Mmap::map(&File::open(path)?)? };
    let mut sum = 0;
    for (place, word) in data.as_chunks::<4>().0.iter().enumerate() {
        let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]) as u64;
        sum = (sum + word * (place as u64 % 1021 + 1)) % 1000000007;
    }
    Ok((data.len(), sum))
}

fn main() -> io::Result<()> {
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
