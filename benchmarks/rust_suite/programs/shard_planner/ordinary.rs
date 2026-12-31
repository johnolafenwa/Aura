//! Plans how to store and load large models: which weights go into which file, and which
//! layers go on which device.
//!
//! Files are filled in order up to a limit, with an index in the layout that Hugging Face
//! uses. Devices get neighbouring layers, so that the fullest device holds as little as
//! possible, and the layers that do not fit stay on the CPU.
use std::collections::{HashMap, HashSet};

const GIGABYTE: u64 = 1000000000;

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
    name: String,
    size: u64,
}

/// Adds a tensor of f16 numbers.
fn add(tensors: &mut Vec<Tensor>, name: String, shape: &[u64]) {
    let size = 2 * shape.iter().product::<u64>();
    tensors.push(Tensor { name, size });
}

/// A Llama-shaped model. One in three has experts instead of a single feed-forward block.
fn random_model(rng: &mut Rng) -> Vec<Tensor> {
    let width = 256 * (4 + rng.next() % 21);
    let layers = 8 + rng.next() % 57;
    let hidden = width * 8 / 3 / 64 * 64;
    let heads = width / 128;
    let shared = 1 + rng.next() % 4;
    let experts = if rng.next().is_multiple_of(3) { 8 } else { 1 };
    let vocabulary = 32000 + rng.next() % 4 * 32000;
    let mut tensors = Vec::new();
    let t = &mut tensors;
    add(
        t,
        "model.embed_tokens.weight".to_string(),
        &[vocabulary, width],
    );
    for layer in 0..layers {
        let start = format!("model.layers.{layer}");
        let narrow = heads / shared * 128;
        add(
            t,
            format!("{start}.self_attn.q_proj.weight"),
            &[width, width],
        );
        add(
            t,
            format!("{start}.self_attn.k_proj.weight"),
            &[narrow, width],
        );
        add(
            t,
            format!("{start}.self_attn.v_proj.weight"),
            &[narrow, width],
        );
        add(
            t,
            format!("{start}.self_attn.o_proj.weight"),
            &[width, width],
        );
        if experts == 1 {
            add(t, format!("{start}.mlp.gate_proj.weight"), &[hidden, width]);
            add(t, format!("{start}.mlp.up_proj.weight"), &[hidden, width]);
            add(t, format!("{start}.mlp.down_proj.weight"), &[width, hidden]);
        } else {
            let gate = format!("{start}.block_sparse_moe.gate.weight");
            add(t, gate, &[experts, width]);
            for expert in 0..experts {
                let part = format!("{start}.block_sparse_moe.experts.{expert}");
                add(t, format!("{part}.w1.weight"), &[hidden, width]);
                add(t, format!("{part}.w2.weight"), &[width, hidden]);
                add(t, format!("{part}.w3.weight"), &[hidden, width]);
            }
        }
        add(t, format!("{start}.input_layernorm.weight"), &[width]);
        add(
            t,
            format!("{start}.post_attention_layernorm.weight"),
            &[width],
        );
    }
    add(t, "model.norm.weight".to_string(), &[width]);
    add(t, "lm_head.weight".to_string(), &[vocabulary, width]);
    tensors
}

/// The part of a model that has to stay on one device.
fn module_of(name: &str) -> String {
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() > 2 && parts[1] == "layers" {
        format!("model.layers.{}", parts[2])
    } else {
        name.to_string()
    }
}

/// The number of the file for each tensor.
fn plan_files(tensors: &[Tensor], limit: u64) -> Vec<usize> {
    let mut files = Vec::new();
    let mut file = 0;
    let mut filled = 0;
    for tensor in tensors {
        if filled > 0 && filled + tensor.size > limit {
            file += 1;
            filled = 0;
        }
        filled += tensor.size;
        files.push(file);
    }
    files
}

fn index_text(tensors: &[Tensor], files: &[usize], count: usize) -> String {
    let mut total = 0;
    let mut entries = Vec::new();
    for (tensor, file) in tensors.iter().zip(files) {
        total += tensor.size;
        entries.push((tensor.name.clone(), *file));
    }
    entries.sort();
    let lines: Vec<String> = entries
        .iter()
        .map(|(name, file)| {
            format!(
                "    \"{name}\": \"model-{:05}-of-{count:05}.safetensors\"",
                file + 1
            )
        })
        .collect();
    let body = lines.join(",\n");
    format!("{{\n  \"metadata\": {{\n    \"total_size\": {total}\n  }},\n  \"weight_map\": {{\n{body}\n  }}\n}}\n")
}

/// How many devices are needed when none holds more than `limit`.
fn devices_needed(sizes: &[u64], limit: u64) -> usize {
    let mut devices = 1;
    let mut filled = 0;
    for size in sizes {
        if filled + size > limit {
            devices += 1;
            filled = 0;
        }
        filled += size;
    }
    devices
}

/// The lowest limit for which the modules fit on the devices in order.
fn smallest_limit(sizes: &[u64], devices: usize) -> u64 {
    let mut low = *sizes.iter().max().unwrap();
    let mut high = sizes.iter().sum();
    while low < high {
        let middle = (low + high) / 2;
        if devices_needed(sizes, middle) <= devices {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

struct Plan {
    /// The modules in order, and the device of each. The CPU comes after the last device.
    modules: Vec<String>,
    device_of: HashMap<String, usize>,
    fullest: u64,
    on_cpu: usize,
}

fn plan_devices(tensors: &[Tensor], devices: usize, memory: u64) -> Plan {
    let mut modules: Vec<String> = Vec::new();
    let mut size_of: HashMap<String, u64> = HashMap::new();
    for tensor in tensors {
        let module = module_of(&tensor.name);
        if let Some(size) = size_of.get_mut(&module) {
            *size += tensor.size;
        } else {
            modules.push(module.clone());
            size_of.insert(module, tensor.size);
        }
    }
    let sizes: Vec<u64> = modules.iter().map(|module| size_of[module]).collect();
    let limit = smallest_limit(&sizes, devices).min(memory);
    let mut device_of = HashMap::new();
    let (mut fullest, mut on_cpu) = (0, 0);
    let (mut device, mut filled) = (0, 0);
    for (module, size) in modules.iter().zip(&sizes) {
        if device < devices && filled + size > limit {
            device += 1;
            filled = 0;
        }
        filled += size;
        device_of.insert(module.clone(), device);
        if device < devices {
            fullest = fullest.max(filled);
        } else {
            on_cpu += 1;
        }
    }
    Plan {
        modules,
        device_of,
        fullest,
        on_cpu,
    }
}

/// How many files the devices open in all, when each opens the files that it needs.
fn count_opens(tensors: &[Tensor], files: &[usize], plan: &Plan) -> usize {
    let mut opened = HashSet::new();
    for (tensor, file) in tensors.iter().zip(files) {
        opened.insert((plan.device_of[&module_of(&tensor.name)], *file));
    }
    opened.len()
}

fn main() {
    let models: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 321 };
    let (mut tensor_count, mut file_count, mut opens, mut on_cpu) = (0, 0, 0, 0);
    let mut fullest = 0.0;
    let mut checksum = 0;
    for _ in 0..models {
        let tensors = random_model(&mut rng);
        let limit = (2 + rng.next() % 8) * GIGABYTE;
        let devices = (2 + rng.next() % 7) as usize;
        let memory = (4 + rng.next() % 4 * 6) * GIGABYTE;
        let files = plan_files(&tensors, limit);
        let count = files[files.len() - 1] + 1;
        let plan = plan_devices(&tensors, devices, memory);
        tensor_count += tensors.len();
        file_count += count;
        opens += count_opens(&tensors, &files, &plan);
        on_cpu += plan.on_cpu;
        fullest += plan.fullest as f64 / memory as f64;
        for byte in index_text(&tensors, &files, count).bytes() {
            checksum = (checksum * 31 + byte as u64) % 1000000007;
        }
        for module in &plan.modules {
            checksum = (checksum * 31 + plan.device_of[module] as u64) % 1000000007;
        }
    }
    println!(
        "shard_planner models={models} tensors={tensor_count} files={file_count} opens={opens} on_cpu={on_cpu} fullest={:.4} checksum={checksum}",
        fullest / models as f64
    );
}
