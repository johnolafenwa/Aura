// Places a model's tensors on 8 devices, or on disk, a layer at a time.
use std::collections::HashMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
enum NumberType {
    Float32,
    Float16,
    BFloat16,
    Int8,
}

impl NumberType {
    fn width(self) -> i64 {
        match self {
            NumberType::Float32 => 4,
            NumberType::Float16 | NumberType::BFloat16 => 2,
            NumberType::Int8 => 1,
        }
    }

    fn label(self) -> &'static str {
        match self {
            NumberType::Float32 => "F32",
            NumberType::Float16 => "F16",
            NumberType::BFloat16 => "BF16",
            NumberType::Int8 => "I8",
        }
    }
}

struct Tensor {
    name: String,
    kind: NumberType,
    shape: Vec<i64>,
}

impl Tensor {
    fn bytes(&self) -> i64 {
        self.shape.iter().product::<i64>() * self.kind.width()
    }
}

struct Group {
    name: String,
    bytes: i64,
    tensors: Vec<usize>,
}

struct Device {
    name: String,
    capacity: i64,
    used: i64,
    groups: Vec<String>,
}

fn random_kind(rng: &mut Rng) -> NumberType {
    match rng.next() % 10 {
        0 => NumberType::Float32,
        1..=4 => NumberType::Float16,
        5..=7 => NumberType::BFloat16,
        _ => NumberType::Int8,
    }
}

fn make_model(rng: &mut Rng, layers: i64) -> Vec<Tensor> {
    let parts = [
        "self_attn.q_proj",
        "self_attn.k_proj",
        "self_attn.v_proj",
        "self_attn.o_proj",
        "mlp.gate_proj",
        "mlp.up_proj",
        "mlp.down_proj",
    ];
    let tensor = |name: String, kind, shape| Tensor { name, kind, shape };
    let mut tensors = vec![tensor(
        "model.embed_tokens.weight".to_string(),
        NumberType::Float16,
        vec![32000, 512],
    )];
    for layer in 0..layers {
        for part in parts {
            let kind = random_kind(rng);
            let shape = vec![256 + 64 * (rng.next() % 5), 512];
            tensors.push(tensor(
                format!("model.layers.{layer}.{part}.weight"),
                kind,
                shape,
            ));
        }
        tensors.push(tensor(
            format!("model.layers.{layer}.input_layernorm.weight"),
            NumberType::Float32,
            vec![512],
        ));
    }
    tensors.push(tensor(
        "model.norm.weight".to_string(),
        NumberType::Float32,
        vec![512],
    ));
    tensors.push(tensor(
        "lm_head.weight".to_string(),
        NumberType::Float16,
        vec![32000, 512],
    ));
    tensors
}

fn group_name(tensor: &str) -> String {
    let parts: Vec<&str> = tensor.split('.').collect();
    if parts.len() > 2 && parts[1] == "layers" {
        return format!("layer.{}", parts[2]);
    }
    if parts[0] == "model" {
        return parts[1].to_string();
    }
    parts[0].to_string()
}

/// The groups in the order they first appear, found by name through an index.
fn make_groups(tensors: &[Tensor]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    for (i, tensor) in tensors.iter().enumerate() {
        let name = group_name(&tensor.name);
        if let Some(&number) = numbers.get(&name) {
            groups[number].bytes += tensor.bytes();
            groups[number].tensors.push(i);
        } else {
            numbers.insert(name.clone(), groups.len());
            groups.push(Group {
                name,
                bytes: tensor.bytes(),
                tensors: vec![i],
            });
        }
    }
    groups
}

fn main() {
    let layers: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 41 };
    let tensors = make_model(&mut rng, layers);
    let groups = make_groups(&tensors);
    let total: i64 = tensors.iter().map(Tensor::bytes).sum();
    let mut devices: Vec<Device> = (0..8)
        .map(|i| Device {
            name: format!("gpu:{i}"),
            capacity: total / 9,
            used: 0,
            groups: vec![],
        })
        .collect();

    let mut order: Vec<&Group> = groups.iter().collect();
    order.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    let mut places: HashMap<String, String> = HashMap::new();
    let mut disk = 0;
    for group in order {
        let mut best = 0;
        for i in 1..devices.len() {
            if devices[i].capacity - devices[i].used > devices[best].capacity - devices[best].used {
                best = i;
            }
        }
        let device = &mut devices[best];
        if device.used + group.bytes <= device.capacity {
            device.used += group.bytes;
            device.groups.push(group.name.clone());
            places.insert(group.name.clone(), device.name.clone());
        } else {
            disk += group.bytes;
            places.insert(group.name.clone(), "disk".to_string());
        }
    }

    let mut lines = Vec::new();
    let mut moves = 0;
    let mut previous = "";
    for group in &groups {
        let place = &places[&group.name];
        if place != previous {
            moves += 1;
        }
        previous = place;
        for &i in &group.tensors {
            let tensor = &tensors[i];
            let shape: Vec<String> = tensor.shape.iter().map(|size| size.to_string()).collect();
            let shape = shape.join("x");
            lines.push(format!(
                "{}\t{}\t{shape}\t{place}",
                tensor.name,
                tensor.kind.label()
            ));
        }
    }
    let manifest = lines.join("\n");
    let placed: i64 = devices.iter().map(|device| device.used).sum();
    let held: usize = devices.iter().map(|device| device.groups.len()).sum();
    println!(
        "shard_placement_planner layers={layers} tensors={} devices={placed} groups={held} disk={disk} moves={moves} manifest={}",
        tensors.len(),
        manifest.len()
    );
}
