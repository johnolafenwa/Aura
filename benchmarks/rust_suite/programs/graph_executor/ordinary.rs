//! Runs an image model that is stored as a graph of small steps, as ONNX Runtime does,
//! with all results in one block of memory that is planned before the first run.
//!
//! The plan finds when each result is last read, lets simple steps write over their
//! input, and gives the same place to results that are never needed together.
use std::cmp::Reverse;

const SIDE: usize = 32;
const CLASSES: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Input,
    /// A 1x1 or 3x3 filter with zeros around the image.
    Conv,
    /// A scale and a shift for each channel.
    Normalize,
    Relu,
    /// The largest of each 2x2 square.
    Pool,
    Add,
    Concat,
    /// The mean of each channel.
    Mean,
    Linear,
    Softmax,
}

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// Evenly spread numbers around a middle value.
    fn values(&mut self, count: usize, middle: f64, spread: f64) -> Vec<f32> {
        (0..count)
            .map(|_| {
                let unit = (self.next() % 2001 - 1000) as f64 / 1000.0;
                (middle + unit * spread) as f32
            })
            .collect()
    }
}

/// The result of a node has channels * side * side numbers.
struct Node {
    op: Op,
    inputs: Vec<usize>,
    channels: usize,
    side: usize,
    kernel: usize,
    weights: Vec<f32>,
    bias: Vec<f32>,
}

impl Node {
    fn size(&self) -> usize {
        self.channels * self.side * self.side
    }
}

struct Graph {
    nodes: Vec<Node>,
    rng: Rng,
}

impl Graph {
    /// Adds a step without weights.
    fn step(&mut self, op: Op, inputs: &[usize], channels: usize, side: usize) -> usize {
        self.nodes.push(Node {
            op,
            inputs: inputs.to_vec(),
            channels,
            side,
            kernel: 0,
            weights: Vec::new(),
            bias: Vec::new(),
        });
        self.nodes.len() - 1
    }

    fn conv(&mut self, input: usize, channels: usize, kernel: usize) -> usize {
        let side = self.nodes[input].side;
        let reads = self.nodes[input].channels * kernel * kernel;
        let id = self.step(Op::Conv, &[input], channels, side);
        let spread = (6.0 / reads as f64).sqrt();
        self.nodes[id].weights = self.rng.values(channels * reads, 0.0, spread);
        self.nodes[id].bias = self.rng.values(channels, 0.0, 0.1);
        self.nodes[id].kernel = kernel;
        id
    }

    fn normalize(&mut self, input: usize) -> usize {
        let Node { channels, side, .. } = self.nodes[input];
        let id = self.step(Op::Normalize, &[input], channels, side);
        self.nodes[id].weights = self.rng.values(channels, 0.7, 0.2);
        self.nodes[id].bias = self.rng.values(channels, 0.0, 0.2);
        id
    }

    fn relu(&mut self, input: usize) -> usize {
        let Node { channels, side, .. } = self.nodes[input];
        self.step(Op::Relu, &[input], channels, side)
    }

    fn linear(&mut self, input: usize, channels: usize) -> usize {
        let reads = self.nodes[input].channels;
        let id = self.step(Op::Linear, &[input], channels, 1);
        self.nodes[id].weights = self.rng.values(channels * reads, 0.0, 1.0);
        self.nodes[id].bias = self.rng.values(channels, 0.0, 0.1);
        id
    }
}

/// Makes a model with blocks that add their input, blocks with two branches, and
/// blocks that make the image smaller.
fn make_graph(blocks: usize, channels: usize) -> Graph {
    let mut graph = Graph {
        nodes: Vec::new(),
        rng: Rng { state: 7301 },
    };
    let image = graph.step(Op::Input, &[], 3, SIDE);
    let stem = graph.conv(image, channels, 3);
    let mut x = graph.relu(stem);
    for i in 0..blocks {
        let side = graph.nodes[x].side;
        if i % 3 == 0 {
            let first = graph.conv(x, channels, 3);
            let normed = graph.normalize(first);
            let active = graph.relu(normed);
            let second = graph.conv(active, channels, 3);
            let sum = graph.step(Op::Add, &[x, second], channels, side);
            x = graph.relu(sum);
        } else if i % 3 == 1 {
            let left = graph.conv(x, channels / 4, 1);
            let right = graph.conv(x, channels - channels / 4, 3);
            let both = graph.step(Op::Concat, &[left, right], channels, side);
            let normed = graph.normalize(both);
            x = graph.relu(normed);
        } else if side > 4 {
            x = graph.step(Op::Pool, &[x], channels, side / 2);
        }
    }
    let mean = graph.step(Op::Mean, &[x], channels, 1);
    let scores = graph.linear(mean, CLASSES);
    graph.step(Op::Softmax, &[scores], CLASSES, 1);
    graph
}

struct Plan {
    /// The first place of each result.
    starts: Vec<usize>,
    size: usize,
}

/// Gives each result a place. Large results choose first and take the lowest gap that
/// is free for as long as they are needed.
fn plan_memory(nodes: &[Node]) -> Plan {
    let count = nodes.len();
    let mut last_use: Vec<usize> = (0..count).collect();
    for (i, node) in nodes.iter().enumerate() {
        for &input in &node.inputs {
            last_use[input] = i;
        }
    }
    // Results that share a place belong to the first of them.
    let mut owner: Vec<usize> = (0..count).collect();
    for (i, node) in nodes.iter().enumerate() {
        if matches!(node.op, Op::Relu | Op::Normalize | Op::Softmax)
            && last_use[node.inputs[0]] == i
        {
            owner[i] = owner[node.inputs[0]];
        }
    }
    let mut until = last_use.clone();
    for i in 0..count {
        until[owner[i]] = until[owner[i]].max(last_use[i]);
    }

    let mut order: Vec<usize> = (0..count).filter(|&i| owner[i] == i).collect();
    order.sort_by_key(|&i| (Reverse(nodes[i].size()), i));
    let mut starts = vec![0; count];
    // The start and the node of each place given so far, lowest first.
    let mut placed: Vec<(usize, usize)> = Vec::new();
    let mut size = 0;
    for i in order {
        let mut start = 0;
        for &(taken, other) in &placed {
            if other <= until[i] && i <= until[other] {
                if taken >= start + nodes[i].size() {
                    break;
                }
                start = start.max(taken + nodes[other].size());
            }
        }
        starts[i] = start;
        size = size.max(start + nodes[i].size());
        placed.push((start, i));
        placed.sort_unstable();
    }
    for i in 0..count {
        starts[i] = starts[owner[i]];
    }
    Plan { starts, size }
}

fn run(nodes: &[Node], plan: &Plan, memory: &mut [f32]) {
    let place = |id: usize| plan.starts[id]..plan.starts[id] + nodes[id].size();
    for (i, node) in nodes.iter().enumerate() {
        let to = place(i);
        match node.op {
            Op::Input => {}
            Op::Normalize | Op::Relu | Op::Softmax => {
                // These may write over their input.
                memory.copy_within(place(node.inputs[0]), to.start);
                let values = &mut memory[to];
                match node.op {
                    Op::Normalize => normalize(node, values),
                    Op::Relu => values.iter_mut().for_each(|value| *value = value.max(0.0)),
                    _ => softmax(values),
                }
            }
            Op::Add => {
                let places = [place(node.inputs[0]), place(node.inputs[1]), to];
                let [a, b, out] = memory.get_disjoint_mut(places).unwrap();
                for ((out, a), b) in out.iter_mut().zip(a).zip(b) {
                    *out = *a + *b;
                }
            }
            Op::Concat => {
                let first = place(node.inputs[0]);
                let middle = to.start + first.len();
                memory.copy_within(first, to.start);
                memory.copy_within(place(node.inputs[1]), middle);
            }
            _ => {
                let from = &nodes[node.inputs[0]];
                let places = [place(node.inputs[0]), to];
                let [input, out] = memory.get_disjoint_mut(places).unwrap();
                match node.op {
                    Op::Conv => conv(node, input, out),
                    Op::Pool => pool(node.side, input, out),
                    Op::Mean => {
                        let area = from.side * from.side;
                        for (out, channel) in out.iter_mut().zip(input.chunks_exact(area)) {
                            *out = channel.iter().sum::<f32>() / area as f32;
                        }
                    }
                    _ => linear(node, input, out),
                }
            }
        }
    }
}

fn conv(node: &Node, input: &[f32], out: &mut [f32]) {
    let side = node.side as isize;
    let area = node.side * node.side;
    let half = node.kernel as isize / 2;
    let row = |y: isize, first: isize, last: isize| {
        (y * side + first) as usize..(y * side + last) as usize
    };
    let mut weights = node.weights.iter();
    for (out, bias) in out.chunks_exact_mut(area).zip(&node.bias) {
        out.fill(*bias);
        for input in input.chunks_exact(area) {
            for down in -half..=half {
                for right in -half..=half {
                    let weight = weights.next().unwrap();
                    let (first, last) = (0.max(-right), side.min(side - right));
                    for y in 0.max(-down)..side.min(side - down) {
                        let input = &input[row(y + down, first + right, last + right)];
                        for (out, value) in out[row(y, first, last)].iter_mut().zip(input) {
                            *out += weight * value;
                        }
                    }
                }
            }
        }
    }
}

fn normalize(node: &Node, values: &mut [f32]) {
    let channels = values.chunks_exact_mut(node.side * node.side);
    for ((channel, weight), bias) in channels.zip(&node.weights).zip(&node.bias) {
        for value in channel {
            *value = *value * weight + bias;
        }
    }
}

fn pool(side: usize, input: &[f32], out: &mut [f32]) {
    let pairs = input.chunks_exact(4 * side);
    for (out, rows) in out.chunks_exact_mut(side).zip(pairs) {
        let (above, below) = rows.split_at(2 * side);
        let squares = above
            .as_chunks::<2>()
            .0
            .iter()
            .zip(below.as_chunks::<2>().0);
        for (out, (above, below)) in out.iter_mut().zip(squares) {
            *out = above[0].max(above[1]).max(below[0].max(below[1]));
        }
    }
}

fn linear(node: &Node, input: &[f32], out: &mut [f32]) {
    let rows = node.weights.chunks_exact(input.len());
    for ((out, row), bias) in out.iter_mut().zip(rows).zip(&node.bias) {
        *out = bias + row.iter().zip(input).map(|(a, b)| a * b).sum::<f32>();
    }
}

fn softmax(values: &mut [f32]) {
    let largest = values.iter().copied().fold(f32::MIN, f32::max);
    let mut total = 0.0;
    for value in values.iter_mut() {
        let power = ((*value - largest) as f64).exp();
        *value = power as f32;
        total += power;
    }
    for value in values {
        *value /= total as f32;
    }
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let requests: usize = args.next().unwrap();
    let blocks = args.next().unwrap();
    let channels = args.next().unwrap();
    let graph = make_graph(blocks, channels);
    let plan = plan_memory(&graph.nodes);
    let separate: usize = graph.nodes.iter().map(Node::size).sum();
    let mut checksum = 0;
    for start in &plan.starts {
        checksum = (checksum * 31 + start) % 1000000007;
    }
    let mut memory = vec![0.0; plan.size];
    let mut rng = Rng { state: 7302 };
    let image = plan.starts[0];
    let answer = plan.starts[graph.nodes.len() - 1];
    let mut sure = 0.0;
    for _ in 0..requests {
        let pixels = rng.values(3 * SIDE * SIDE, 0.0, 1.0);
        memory[image..image + pixels.len()].copy_from_slice(&pixels);
        run(&graph.nodes, &plan, &mut memory);
        let shares = &memory[answer..answer + CLASSES];
        let mut best = 0;
        for (i, share) in shares.iter().enumerate() {
            if *share > shares[best] {
                best = i;
            }
        }
        sure += shares[best] as f64;
        checksum = (checksum * 31 + best) % 1000000007;
    }
    println!(
        "graph_executor requests={requests} nodes={} planned={} separate={separate} sure={sure:.4} checksum={checksum}",
        graph.nodes.len(),
        plan.size
    );
}
