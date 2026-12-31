// Places a model's tensors on 8 devices, or on disk, a layer at a time.
// Tensor names share one text, a group's name is a part of a tensor's name, and
// the manifest is written into one buffer.
use hashbrown::HashMap;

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
    name_end: u32,
    kind: NumberType,
    dimensions: u8,
    shape: [u32; 2],
}

impl Tensor {
    fn shape(&self) -> &[u32] {
        &self.shape[..self.dimensions as usize]
    }

    fn bytes(&self) -> i64 {
        self.shape()
            .iter()
            .map(|&size| size as i64)
            .product::<i64>()
            * self.kind.width()
    }
}

#[derive(Default)]
struct Model {
    names: String,
    tensors: Vec<Tensor>,
}

impl Model {
    fn add(&mut self, name: &[&str], kind: NumberType, shape: &[u32]) {
        for part in name {
            self.names.push_str(part);
        }
        let mut sizes = [0; 2];
        sizes[..shape.len()].copy_from_slice(shape);
        self.tensors.push(Tensor {
            name_end: self.names.len() as u32,
            kind,
            dimensions: shape.len() as u8,
            shape: sizes,
        });
    }

    /// Each tensor with its name.
    fn named(&self) -> impl Iterator<Item = (&str, &Tensor)> {
        let mut start = 0;
        self.tensors.iter().map(move |tensor| {
            let name = &self.names[start..tensor.name_end as usize];
            start = tensor.name_end as usize;
            (name, tensor)
        })
    }
}

/// A layer's number as text, or the name of a part outside the layers.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum GroupName<'a> {
    Layer(&'a str),
    Other(&'a str),
}

impl<'a> GroupName<'a> {
    fn of(tensor: &'a str) -> GroupName<'a> {
        if let Some(rest) = tensor.strip_prefix("model.") {
            if let Some(rest) = rest.strip_prefix("layers.") {
                return GroupName::Layer(rest.split_once('.').map_or(rest, |(number, _)| number));
            }
            return GroupName::Other(rest.split_once('.').map_or(rest, |(name, _)| name));
        }
        GroupName::Other(tensor.split_once('.').map_or(tensor, |(name, _)| name))
    }

    /// The order of "layer.<number>" and the other names as text.
    fn compare(self, other: GroupName) -> std::cmp::Ordering {
        match (self, other) {
            (GroupName::Layer(a), GroupName::Layer(b)) => a.cmp(b),
            (GroupName::Other(a), GroupName::Other(b)) => a.cmp(b),
            (GroupName::Layer(a), GroupName::Other(b)) => {
                "layer.".bytes().chain(a.bytes()).cmp(b.bytes())
            }
            (GroupName::Other(_), GroupName::Layer(_)) => other.compare(self).reverse(),
        }
    }
}

struct Group<'a> {
    name: GroupName<'a>,
    bytes: i64,
    place: usize,
}

#[derive(Clone, Copy, Default)]
struct Device {
    used: i64,
    groups: usize,
}

const DEVICES: usize = 8;
const DISK: usize = DEVICES;
const PLACES: [&str; DEVICES + 1] = [
    "gpu:0", "gpu:1", "gpu:2", "gpu:3", "gpu:4", "gpu:5", "gpu:6", "gpu:7", "disk",
];

fn random_kind(rng: &mut Rng) -> NumberType {
    match rng.next() % 10 {
        0 => NumberType::Float32,
        1..=4 => NumberType::Float16,
        5..=7 => NumberType::BFloat16,
        _ => NumberType::Int8,
    }
}

fn make_model(rng: &mut Rng, layers: u32) -> Model {
    let parts = [
        ".self_attn.q_proj.weight",
        ".self_attn.k_proj.weight",
        ".self_attn.v_proj.weight",
        ".self_attn.o_proj.weight",
        ".mlp.gate_proj.weight",
        ".mlp.up_proj.weight",
        ".mlp.down_proj.weight",
    ];
    let mut model = Model::default();
    model.names.reserve(layers as usize * 8 * 45);
    model.tensors.reserve(layers as usize * 8 + 3);
    model.add(
        &["model.embed_tokens.weight"],
        NumberType::Float16,
        &[32000, 512],
    );
    let mut buffer = itoa::Buffer::new();
    for layer in 0..layers {
        let number = buffer.format(layer);
        for part in parts {
            let kind = random_kind(rng);
            let size = 256 + 64 * (rng.next() % 5) as u32;
            model.add(&["model.layers.", number, part], kind, &[size, 512]);
        }
        let name = ["model.layers.", number, ".input_layernorm.weight"];
        model.add(&name, NumberType::Float32, &[512]);
    }
    model.add(&["model.norm.weight"], NumberType::Float32, &[512]);
    model.add(&["lm_head.weight"], NumberType::Float16, &[32000, 512]);
    model
}

fn main() {
    let layers: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 41 };
    let model = make_model(&mut rng, layers);

    // The groups in the order they first appear. A tensor's group is nearly
    // always the one before it, which saves looking the name up.
    let mut groups: Vec<Group> = Vec::with_capacity(layers as usize + 3);
    let mut numbers: HashMap<GroupName, u32> = HashMap::with_capacity(layers as usize + 3);
    let mut group_of = Vec::with_capacity(model.tensors.len());
    let mut total = 0;
    let mut current = usize::MAX;
    for (name, tensor) in model.named() {
        let name = GroupName::of(name);
        if groups.get(current).is_none_or(|group| group.name != name) {
            current = *numbers.entry(name).or_insert(groups.len() as u32) as usize;
            if current == groups.len() {
                groups.push(Group {
                    name,
                    bytes: 0,
                    place: DISK,
                });
            }
        }
        let bytes = tensor.bytes();
        groups[current].bytes += bytes;
        total += bytes;
        group_of.push(current as u32);
    }

    let capacity = total / 9;
    let mut devices = [Device::default(); DEVICES];
    let mut order: Vec<(i64, u32)> = groups
        .iter()
        .enumerate()
        .map(|(i, group)| (-group.bytes, i as u32))
        .collect();
    order.sort_unstable_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| groups[a.1 as usize].name.compare(groups[b.1 as usize].name))
    });
    let mut disk = 0;
    for (_, number) in order {
        let group = &mut groups[number as usize];
        // Every device is the same size, so the least used one has the most room.
        let mut best = 0;
        for i in 1..DEVICES {
            if devices[i].used < devices[best].used {
                best = i;
            }
        }
        if devices[best].used + group.bytes <= capacity {
            devices[best].used += group.bytes;
            devices[best].groups += 1;
            group.place = best;
        } else {
            disk += group.bytes;
        }
    }

    let mut moves = 0;
    let mut previous = usize::MAX;
    for group in &groups {
        moves += (group.place != previous) as i64;
        previous = group.place;
    }
    // A manifest line for each tensor, group by group.
    let mut lines: Vec<(u32, u32)> = Vec::with_capacity(group_of.len());
    lines.extend(
        group_of
            .iter()
            .enumerate()
            .map(|(i, &group)| (group, i as u32)),
    );
    if !lines.is_sorted() {
        lines.sort_unstable();
    }
    let mut manifest = String::with_capacity(model.names.len() + model.tensors.len() * 24);
    let mut buffer = itoa::Buffer::new();
    for (group, i) in lines {
        let i = i as usize;
        let tensor = &model.tensors[i];
        let start = if i == 0 {
            0
        } else {
            model.tensors[i - 1].name_end as usize
        };
        if !manifest.is_empty() {
            manifest.push('\n');
        }
        manifest.push_str(&model.names[start..tensor.name_end as usize]);
        manifest.push('\t');
        manifest.push_str(tensor.kind.label());
        manifest.push('\t');
        for (d, &size) in tensor.shape().iter().enumerate() {
            if d > 0 {
                manifest.push('x');
            }
            manifest.push_str(buffer.format(size));
        }
        manifest.push('\t');
        manifest.push_str(PLACES[groups[group as usize].place]);
    }
    let placed: i64 = devices.iter().map(|device| device.used).sum();
    let held: usize = devices.iter().map(|device| device.groups).sum();
    println!(
        "shard_placement_planner layers={layers} tensors={} devices={placed} groups={held} disk={disk} moves={moves} manifest={}",
        model.tensors.len(),
        std::hint::black_box(&manifest).len()
    );
}
