//! Makes model graphs smaller before they run, as ONNX Runtime does: it works out
//! constant parts, drops steps that change nothing, shares equal steps, joins steps
//! into one, and removes what nobody uses.
//!
//! Every graph is run before and after to show that the answer stays the same.
use std::collections::HashMap;

const WIDTH: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Op {
    Input,
    Constant,
    MatMul,
    Add,
    Multiply,
    Relu,
    Flip,
    /// A matrix product and a sum, with or without Relu after it.
    Dense,
    DenseRelu,
    /// A product and a sum.
    ScaleShift,
}

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// Evenly spread numbers between -scale and scale.
    fn values(&mut self, count: usize, scale: f64) -> Vec<f64> {
        (0..count)
            .map(|_| (self.next() % 2001 - 1000) as f64 / 1000.0 * scale)
            .collect()
    }
}

/// Nodes come after their inputs.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Node {
    op: Op,
    inputs: Vec<usize>,
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    /// The numbers of each constant. Other nodes have an empty list.
    values: Vec<Vec<f64>>,
    output: usize,
}

impl Graph {
    fn add(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.values.push(Vec::new());
        self.nodes.len() - 1
    }

    fn step(&mut self, op: Op, inputs: &[usize]) -> usize {
        let inputs = inputs.to_vec();
        self.add(Node { op, inputs })
    }

    fn constant(&mut self, values: Vec<f64>) -> usize {
        self.nodes.push(Node {
            op: Op::Constant,
            inputs: Vec::new(),
        });
        self.values.push(values);
        self.nodes.len() - 1
    }

    fn is_constant(&self, id: usize) -> bool {
        self.nodes[id].op == Op::Constant
    }

    /// True when a node is a constant with this number in every place.
    fn is_all(&self, id: usize, wanted: f64) -> bool {
        self.is_constant(id) && self.values[id].iter().all(|value| *value == wanted)
    }

    fn run(&self, input: &[f64]) -> Vec<f64> {
        let mut values: Vec<Vec<f64>> = Vec::with_capacity(self.nodes.len());
        for (node, constant) in self.nodes.iter().zip(&self.values) {
            values.push(match node.op {
                Op::Input => input.to_vec(),
                Op::Constant => constant.clone(),
                _ => compute(node, &values),
            });
        }
        values.swap_remove(self.output)
    }

    /// Joins a node with its first input when nothing else needs that input. The input
    /// stays behind unused.
    fn fuse(&mut self) -> usize {
        let mut uses = vec![0; self.nodes.len()];
        for input in self.nodes.iter().flat_map(|node| &node.inputs) {
            uses[*input] += 1;
        }
        uses[self.output] += 1;
        let mut fused = 0;
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            let Some(&first) = node.inputs.first() else {
                continue;
            };
            if uses[first] != 1 {
                continue;
            }
            let before = &self.nodes[first];
            let mut inputs = before.inputs.clone();
            let op = match (before.op, node.op) {
                (Op::Dense, Op::Relu) => Op::DenseRelu,
                (Op::MatMul, Op::Add) if self.is_constant(node.inputs[1]) => {
                    inputs.push(node.inputs[1]);
                    Op::Dense
                }
                (Op::Multiply, Op::Add)
                    if self.is_constant(node.inputs[1]) && self.is_constant(inputs[1]) =>
                {
                    inputs.push(node.inputs[1]);
                    Op::ScaleShift
                }
                _ => continue,
            };
            self.nodes[i] = Node { op, inputs };
            fused += 1;
        }
        fused
    }
}

/// Works out one node from the values of its inputs.
fn compute(node: &Node, values: &[Vec<f64>]) -> Vec<f64> {
    let input = |place: usize| &values[node.inputs[place]];
    let first = input(0);
    let dense = || {
        let product = multiply(first, input(1));
        product.into_iter().zip(input(2)).map(|(a, b)| a + b)
    };
    match node.op {
        Op::Add => first.iter().zip(input(1)).map(|(a, b)| a + b).collect(),
        Op::Multiply => first.iter().zip(input(1)).map(|(a, b)| a * b).collect(),
        Op::Relu => first.iter().map(|a| a.max(0.0)).collect(),
        Op::Flip => first.iter().rev().copied().collect(),
        Op::MatMul => multiply(first, input(1)),
        Op::Dense => dense().collect(),
        Op::DenseRelu => dense().map(|value| value.max(0.0)).collect(),
        Op::ScaleShift => first
            .iter()
            .zip(input(1))
            .zip(input(2))
            .map(|((a, b), c)| a * b + c)
            .collect(),
        Op::Input | Op::Constant => unreachable!("inputs and constants are not computed"),
    }
}

fn multiply(x: &[f64], matrix: &[f64]) -> Vec<f64> {
    matrix
        .as_chunks::<WIDTH>()
        .0
        .iter()
        .map(|row| row.iter().zip(x).map(|(a, b)| a * b).sum())
        .collect()
}

/// Copies the graph and leaves out all that can be known or shared already.
fn simplify(graph: &Graph) -> Graph {
    let mut result = Graph::default();
    let mut places: Vec<usize> = Vec::with_capacity(graph.nodes.len());
    let mut known: HashMap<Node, usize> = HashMap::new();
    for (old, constant) in graph.nodes.iter().zip(&graph.values) {
        if old.op == Op::Constant {
            places.push(result.constant(constant.clone()));
            continue;
        }
        let mut inputs: Vec<usize> = old.inputs.iter().map(|&input| places[input]).collect();
        if matches!(old.op, Op::Add | Op::Multiply) {
            // Constants go second, and equal sums look the same.
            inputs.sort_by_key(|&input| (result.is_constant(input), input));
        }
        let node = Node { op: old.op, inputs };
        let place = replacement(&mut result, &node, &known).unwrap_or_else(|| {
            let id = result.add(node.clone());
            known.insert(node, id);
            id
        });
        places.push(place);
    }
    result.output = places[graph.output];
    result
}

/// Finds a node that already gives the answer of a new node.
fn replacement(graph: &mut Graph, node: &Node, known: &HashMap<Node, usize>) -> Option<usize> {
    if node.op == Op::Input {
        return None;
    }
    if node.inputs.iter().all(|&input| graph.is_constant(input)) {
        return Some(graph.constant(compute(node, &graph.values)));
    }
    let first = node.inputs[0];
    match node.op {
        Op::Add if graph.is_all(node.inputs[1], 0.0) => Some(first),
        Op::Multiply if graph.is_all(node.inputs[1], 1.0) => Some(first),
        Op::Flip if graph.nodes[first].op == Op::Flip => Some(graph.nodes[first].inputs[0]),
        _ => known.get(node).copied(),
    }
}

/// Copies only the nodes that the output needs.
fn remove_unused(graph: &Graph) -> Graph {
    let mut needed = vec![false; graph.nodes.len()];
    needed[graph.output] = true;
    for (i, node) in graph.nodes.iter().enumerate().rev() {
        if needed[i] {
            for &input in &node.inputs {
                needed[input] = true;
            }
        }
    }
    let mut result = Graph::default();
    let mut places = vec![usize::MAX; graph.nodes.len()];
    for (i, node) in graph.nodes.iter().enumerate() {
        if needed[i] {
            places[i] = if node.op == Op::Constant {
                result.constant(graph.values[i].clone())
            } else {
                let inputs = node.inputs.iter().map(|&input| places[input]).collect();
                result.add(Node {
                    op: node.op,
                    inputs,
                })
            };
        }
    }
    result.output = places[graph.output];
    result
}

/// Repeats all steps until none of them helps.
fn optimize(graph: &Graph) -> Graph {
    let mut best = remove_unused(graph);
    loop {
        let mut smaller = simplify(&best);
        let fused = smaller.fuse();
        let smaller = remove_unused(&smaller);
        if fused == 0 && smaller.nodes.len() == best.nodes.len() {
            return smaller;
        }
        best = smaller;
    }
}

/// Strings together layers with the kinds of waste that exported models have.
fn make_graph(layers: usize, rng: &mut Rng) -> Graph {
    let mut graph = Graph::default();
    let mut x = graph.step(Op::Input, &[]);
    let mut earlier = x;
    for _ in 0..layers {
        match rng.next() % 6 {
            0 => {
                let weights = graph.constant(rng.values(WIDTH * WIDTH, 0.4));
                let bias = graph.constant(rng.values(WIDTH, 1.0));
                let product = graph.step(Op::MatMul, &[x, weights]);
                let sum = graph.step(Op::Add, &[bias, product]);
                x = graph.step(Op::Relu, &[sum]);
            }
            1 => {
                // The factor is written as a small sum of its own.
                let a = graph.constant(rng.values(WIDTH, 0.5));
                let b = graph.constant(rng.values(WIDTH, 0.5));
                let factor = graph.step(Op::Add, &[a, b]);
                let turned = graph.step(Op::Flip, &[factor]);
                let scaled = graph.step(Op::Multiply, &[turned, x]);
                let shift = graph.constant(rng.values(WIDTH, 1.0));
                x = graph.step(Op::Add, &[scaled, shift]);
            }
            2 => {
                let once = graph.step(Op::Flip, &[x]);
                x = graph.step(Op::Flip, &[once]);
            }
            3 => {
                let ones = graph.constant(vec![1.0; WIDTH]);
                let zeros = graph.constant(vec![0.0; WIDTH]);
                let scaled = graph.step(Op::Multiply, &[x, ones]);
                x = graph.step(Op::Add, &[scaled, zeros]);
            }
            4 => {
                let left = graph.step(Op::Relu, &[x]);
                let right = graph.step(Op::Relu, &[x]);
                let sum = graph.step(Op::Add, &[left, right]);
                let half = graph.constant(vec![0.5; WIDTH]);
                let scaled = graph.step(Op::Multiply, &[sum, half]);
                x = graph.step(Op::Add, &[scaled, earlier]);
                earlier = scaled;
            }
            _ => {
                // A branch that was only needed for training.
                let weights = graph.constant(rng.values(WIDTH * WIDTH, 0.4));
                let extra = graph.step(Op::MatMul, &[x, weights]);
                graph.step(Op::Relu, &[extra]);
            }
        }
    }
    graph.output = x;
    graph
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let layers: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 7201 };
    let mut before = 0;
    let mut after = 0;
    let mut same = 0;
    let mut total = 0.0;
    let mut checksum = 0;
    for _ in 0..count {
        let graph = make_graph(layers, &mut rng);
        let smaller = optimize(&graph);
        before += graph.nodes.len();
        after += smaller.nodes.len();
        let input = rng.values(WIDTH, 1.0);
        let wanted = graph.run(&input);
        let found = smaller.run(&input);
        let near = |(a, b): (&f64, &f64)| (a - b) * (a - b) < 0.000001;
        same += wanted.iter().zip(&found).all(near) as usize;
        total += found.iter().sum::<f64>();
        for id in smaller.nodes.iter().flat_map(|node| &node.inputs) {
            checksum = (checksum * 31 + id) % 1000000007;
        }
    }
    println!(
        "graph_optimizer graphs={count} layers={layers} before={before} after={after} same={same} sum={total:.4} checksum={checksum}"
    );
}
