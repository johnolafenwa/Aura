//! Plans how to store and load large models: which weights go into which file, and which
//! layers go on which device.
//!
//! All names of a model lie in one buffer, and modules have numbers, so no text is copied or
//! looked up again. Most names are compared as one 16-byte number. Buffers are used
//! again for every model.
use std::cmp::Ordering;
use std::io::Write;

const GIGABYTE: u64 = 1000000000;
const MODULUS: u64 = 1000000007;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Tensor {
    start: usize,
    end: usize,
    module: usize,
    size: u64,
    file: usize,
}

/// Writes a number below 100.
fn push_number(names: &mut Vec<u8>, number: u64) {
    if number >= 10 {
        names.push(b'0' + (number / 10) as u8);
    }
    names.push(b'0' + (number % 10) as u8);
}

#[derive(Default)]
struct Model {
    names: Vec<u8>,
    tensors: Vec<Tensor>,
    /// The bytes in each module, which is a layer or a tensor outside the layers.
    modules: Vec<u64>,
}

impl Model {
    /// Adds a tensor of `count` f16 numbers to the last module.
    fn add(&mut self, prefix: &[u8], name: &str, count: u64) {
        let start = self.names.len();
        self.names.extend_from_slice(prefix);
        self.names.extend_from_slice(name.as_bytes());
        *self.modules.last_mut().unwrap() += 2 * count;
        self.tensors.push(Tensor {
            start,
            end: self.names.len(),
            module: self.modules.len() - 1,
            size: 2 * count,
            file: 0,
        });
    }

    fn name(&self, tensor: &Tensor) -> &[u8] {
        &self.names[tensor.start..tensor.end]
    }

    /// A Llama-shaped model. One in three has experts instead of a single feed-forward block.
    fn fill(&mut self, rng: &mut Rng) {
        self.names.clear();
        self.tensors.clear();
        self.modules.clear();
        let width = 256 * (4 + rng.next() % 21);
        let layers = 8 + rng.next() % 57;
        let hidden = width * 8 / 3 / 64 * 64;
        let heads = width / 128;
        let shared = 1 + rng.next() % 4;
        let experts = if rng.next().is_multiple_of(3) { 8 } else { 1 };
        let vocabulary = 32000 + rng.next() % 4 * 32000;
        let narrow = heads / shared * 128;
        let mut prefix = Vec::new();
        self.modules.push(0);
        self.add(b"", "model.embed_tokens.weight", vocabulary * width);
        for layer in 0..layers {
            self.modules.push(0);
            prefix.clear();
            prefix.extend_from_slice(b"model.layers.");
            push_number(&mut prefix, layer);
            self.add(&prefix, ".self_attn.q_proj.weight", width * width);
            self.add(&prefix, ".self_attn.k_proj.weight", narrow * width);
            self.add(&prefix, ".self_attn.v_proj.weight", narrow * width);
            self.add(&prefix, ".self_attn.o_proj.weight", width * width);
            if experts == 1 {
                self.add(&prefix, ".mlp.gate_proj.weight", hidden * width);
                self.add(&prefix, ".mlp.up_proj.weight", hidden * width);
                self.add(&prefix, ".mlp.down_proj.weight", width * hidden);
            } else {
                self.add(&prefix, ".block_sparse_moe.gate.weight", experts * width);
                let layer_length = prefix.len();
                for expert in 0..experts {
                    prefix.truncate(layer_length);
                    prefix.extend_from_slice(b".block_sparse_moe.experts.");
                    push_number(&mut prefix, expert);
                    self.add(&prefix, ".w1.weight", hidden * width);
                    self.add(&prefix, ".w2.weight", width * hidden);
                    self.add(&prefix, ".w3.weight", hidden * width);
                }
                prefix.truncate(layer_length);
            }
            self.add(&prefix, ".input_layernorm.weight", width);
            self.add(&prefix, ".post_attention_layernorm.weight", width);
        }
        self.modules.push(0);
        self.add(b"", "model.norm.weight", width);
        self.modules.push(0);
        self.add(b"", "lm_head.weight", vocabulary * width);
    }

    /// Gives each tensor its file and returns the number of files.
    fn plan_files(&mut self, limit: u64) -> usize {
        let (mut file, mut filled) = (0, 0);
        for tensor in &mut self.tensors {
            if filled > 0 && filled + tensor.size > limit {
                file += 1;
                filled = 0;
            }
            filled += tensor.size;
            tensor.file = file;
        }
        file + 1
    }

    /// Bytes 12 to 28 of the name, which decide nearly every comparison between layers.
    fn key(&self, tensor: &Tensor) -> u128 {
        let mut key = [0; 16];
        let name = &self.name(tensor)[12..];
        let length = name.len().min(16);
        key[..length].copy_from_slice(&name[..length]);
        u128::from_be_bytes(key)
    }

    fn write_index(&self, count: usize, order: &mut Vec<(u128, usize)>, text: &mut Vec<u8>) {
        order.clear();
        // The other names have fixed places: "lm_head" and "model.embed_tokens" come before the
        // layers, and "model.norm" comes after them.
        let last = self.tensors.len() - 1;
        let layers = &self.tensors[1..last - 1];
        order.extend(layers.iter().zip(1..).map(|(t, i)| (self.key(t), i)));
        order.sort_unstable_by(|a, b| match a.0.cmp(&b.0) {
            Ordering::Equal => self
                .name(&self.tensors[a.1])
                .cmp(self.name(&self.tensors[b.1])),
            other => other,
        });
        text.clear();
        let total: u64 = self.modules.iter().sum();
        write!(
            text,
            "{{\n  \"metadata\": {{\n    \"total_size\": {total}\n  }},\n  \"weight_map\": {{\n"
        )
        .unwrap();
        let end = format!("-of-{count:05}.safetensors\",\n");
        let sorted = order.iter().map(|(_, i)| *i);
        for i in [last, 0].into_iter().chain(sorted).chain([last - 1]) {
            let tensor = &self.tensors[i];
            text.extend_from_slice(b"    \"");
            text.extend_from_slice(self.name(tensor));
            text.extend_from_slice(b"\": \"model-");
            let file = tensor.file + 1;
            text.extend([10000, 1000, 100, 10, 1].map(|unit| b'0' + (file / unit % 10) as u8));
            text.extend_from_slice(end.as_bytes());
        }
        text.truncate(text.len() - 2);
        text.extend_from_slice(b"\n  }\n}\n");
    }
}

/// Whether the modules fit in order on `devices` devices of `limit` bytes.
fn fits(sizes: &[u64], limit: u64, devices: usize) -> bool {
    let (mut used, mut filled) = (1, 0);
    for size in sizes {
        filled += size;
        if filled > limit {
            used += 1;
            filled = *size;
        }
    }
    used <= devices
}

/// The lowest limit for which the modules fit on the devices in order.
fn smallest_limit(sizes: &[u64], devices: usize) -> u64 {
    let largest = *sizes.iter().max().unwrap();
    let total: u64 = sizes.iter().sum();
    // Neither an even share nor the largest module can be beaten, and their sum is enough.
    let mut low = largest.max(total.div_ceil(devices as u64));
    let mut high = low + largest;
    while low < high {
        let middle = (low + high) / 2;
        if fits(sizes, middle, devices) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

fn add_bytes(mut checksum: u64, bytes: &[u8]) -> u64 {
    // Eight bytes at a time.
    let powers: [u64; 9] = std::array::from_fn(|i| 31u64.pow(i as u32) % MODULUS);
    let (blocks, rest) = bytes.as_chunks::<8>();
    for block in blocks {
        let sum: u64 = (0..8).map(|i| block[i] as u64 * powers[7 - i]).sum();
        checksum = (checksum * powers[8] + sum) % MODULUS;
    }
    for byte in rest {
        checksum = (checksum * 31 + *byte as u64) % MODULUS;
    }
    checksum
}

fn main() {
    let models: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 321 };
    let (mut tensor_count, mut file_count, mut opens, mut on_cpu) = (0, 0, 0, 0);
    let mut fullest = 0.0;
    let mut checksum = 0;
    let mut model = Model::default();
    let (mut order, mut text, mut device_of) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..models {
        model.fill(&mut rng);
        let limit = (2 + rng.next() % 8) * GIGABYTE;
        let devices = (2 + rng.next() % 7) as usize;
        let memory = (4 + rng.next() % 4 * 6) * GIGABYTE;
        let count = model.plan_files(limit);
        tensor_count += model.tensors.len();
        file_count += count;

        let limit = smallest_limit(&model.modules, devices).min(memory);
        let (mut device, mut filled, mut largest) = (0, 0, 0);
        device_of.clear();
        for size in &model.modules {
            if device < devices && filled + size > limit {
                device += 1;
                filled = 0;
            }
            filled += size;
            device_of.push(device as u8);
            if device < devices {
                largest = largest.max(filled);
            } else {
                on_cpu += 1;
            }
        }
        fullest += largest as f64 / memory as f64;

        // Both numbers only grow, so a new pair shows up as a change.
        let mut before = (usize::MAX, 0);
        for tensor in &model.tensors {
            let pair = (tensor.file, device_of[tensor.module]);
            opens += (pair != before) as usize;
            before = pair;
        }
        model.write_index(count, &mut order, &mut text);
        checksum = add_bytes(add_bytes(checksum, &text), &device_of);
    }
    println!(
        "shard_planner models={models} tensors={tensor_count} files={file_count} opens={opens} on_cpu={on_cpu} fullest={:.4} checksum={checksum}",
        fullest / models as f64
    );
}
