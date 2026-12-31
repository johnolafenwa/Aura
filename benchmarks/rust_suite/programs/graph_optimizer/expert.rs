//! Makes model graphs smaller before they run, as ONNX Runtime does: it works out
//! constant parts, drops steps that change nothing, shares equal steps, joins steps
//! into one, and removes what nobody uses.
//!
//! Nodes are small and flat, the numbers of all constants stay in one list and are
//! never copied, and every list is used again for the next graph.
use hashbrown::HashMap;

const WIDTH: usize = 16;
const NONE: u32 = u32::MAX;

type Vector = [f64; WIDTH];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Op {
    Input,
    Constant,
    MatMul,
    Add,
    Multiply,
    Relu,
    Flip,
    Dense,
    DenseRelu,
    ScaleShift,
}

struct Rng {
    state: i64,
}

impl Rng {
    fn vector(&mut self, scale: f64) -> Vector {
        std::array::from_fn(|_| (self.next() % 2001 - 1000) as f64 / 1000.0 * scale)
    }

    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// The unused inputs hold NONE. The first input of a constant is the place of its
/// numbers.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Node {
    op: Op,
    inputs: [u32; 3],
}

impl Node {
    fn inputs(&self) -> &[u32] {
        let count = match self.op {
            Op::Input | Op::Constant => 0,
            Op::Relu | Op::Flip => 1,
            Op::MatMul | Op::Add | Op::Multiply => 2,
            Op::Dense | Op::DenseRelu | Op::ScaleShift => 3,
        };
        &self.inputs[..count]
    }
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    output: u32,
}

impl Graph {
    fn add(&mut self, op: Op, inputs: [u32; 3]) -> u32 {
        self.nodes.push(Node { op, inputs });
        self.nodes.len() as u32 - 1
    }

    fn one(&mut self, op: Op, a: u32) -> u32 {
        self.add(op, [a, NONE, NONE])
    }

    fn two(&mut self, op: Op, a: u32, b: u32) -> u32 {
        self.add(op, [a, b, NONE])
    }

    fn is_constant(&self, id: u32) -> bool {
        self.nodes[id as usize].op == Op::Constant
    }

    fn is_all(&self, id: u32, wanted: f64, data: &[Vector]) -> bool {
        let node = &self.nodes[id as usize];
        node.op == Op::Constant && data[node.inputs[0] as usize] == [wanted; WIDTH]
    }

    fn run(&self, input: &Vector, data: &[Vector], values: &mut Vec<Vector>) -> Vector {
        values.clear();
        for node in &self.nodes {
            values.push(match node.op {
                Op::Input => *input,
                Op::Constant => data[node.inputs[0] as usize],
                _ => {
                    let value = |place: usize| &values[node.inputs[place] as usize];
                    let matrix = || self.nodes[node.inputs[1] as usize].inputs[0];
                    compute(node.op, value, matrix, data)
                }
            });
        }
        values[self.output as usize]
    }

    fn fuse(&mut self, uses: &mut Vec<u32>) -> usize {
        uses.clear();
        uses.resize(self.nodes.len(), 0);
        for node in &self.nodes {
            for input in node.inputs() {
                uses[*input as usize] += 1;
            }
        }
        uses[self.output as usize] += 1;
        let mut fused = 0;
        for i in 0..self.nodes.len() {
            let node = self.nodes[i];
            if !matches!(node.op, Op::Relu | Op::Add) || uses[node.inputs[0] as usize] != 1 {
                continue;
            }
            let Node { op, inputs } = self.nodes[node.inputs[0] as usize];
            let [a, b, c] = inputs;
            let last = node.inputs[1];
            self.nodes[i] = match (op, node.op) {
                (Op::Dense, Op::Relu) => Node {
                    op: Op::DenseRelu,
                    inputs: [a, b, c],
                },
                (Op::MatMul, Op::Add) if self.is_constant(last) => Node {
                    op: Op::Dense,
                    inputs: [a, b, last],
                },
                (Op::Multiply, Op::Add) if self.is_constant(last) && self.is_constant(b) => Node {
                    op: Op::ScaleShift,
                    inputs: [a, b, last],
                },
                _ => continue,
            };
            fused += 1;
        }
        fused
    }
}

#[inline(always)]
fn compute<'a>(
    op: Op,
    value: impl Fn(usize) -> &'a Vector,
    matrix: impl Fn() -> u32,
    data: &[Vector],
) -> Vector {
    let first = value(0);
    let product = || {
        let start = matrix() as usize;
        let rows: &[Vector; WIDTH] = data[start..start + WIDTH].try_into().unwrap();
        multiply(first, rows)
    };
    match op {
        Op::Add => join(first, value(1), |a, b| a + b),
        Op::Multiply => join(first, value(1), |a, b| a * b),
        Op::Relu => first.map(relu),
        Op::Flip => std::array::from_fn(|i| first[WIDTH - 1 - i]),
        Op::MatMul => product(),
        Op::Dense => join(&product(), value(2), |a, b| a + b),
        Op::DenseRelu => join(&product(), value(2), |a, b| relu(a + b)),
        Op::ScaleShift => {
            let scaled = join(first, value(1), |a, b| a * b);
            join(&scaled, value(2), |a, b| a + b)
        }
        Op::Input | Op::Constant => unreachable!("inputs and constants are not computed"),
    }
}

fn relu(value: f64) -> f64 {
    if value > 0.0 {
        value
    } else {
        0.0
    }
}

#[inline(always)]
fn join(a: &Vector, b: &Vector, combine: impl Fn(f64, f64) -> f64) -> Vector {
    std::array::from_fn(|i| combine(a[i], b[i]))
}

fn multiply(x: &Vector, rows: &[Vector; WIDTH]) -> Vector {
    rows.map(|row| {
        let mut sums = [0.0; 4];
        let (x, row) = (x.as_chunks::<4>().0, row.as_chunks::<4>().0);
        for (x, row) in x.iter().zip(row) {
            for lane in 0..4 {
                sums[lane] += x[lane] * row[lane];
            }
        }
        sums[0] + sums[1] + (sums[2] + sums[3])
    })
}

#[derive(Default)]
struct Optimizer {
    /// The numbers of all constants, one row for a vector and 16 for a matrix.
    data: Vec<Vector>,
    places: Vec<u32>,
    uses: Vec<u32>,
    known: HashMap<Node, u32>,
    middle: Graph,
    spare: Graph,
}

impl Optimizer {
    fn constant(&mut self, graph: &mut Graph, values: Vector) -> u32 {
        self.data.push(values);
        graph.one(Op::Constant, self.data.len() as u32 - 1)
    }

    fn matrix(&mut self, graph: &mut Graph, rng: &mut Rng) -> u32 {
        let start = self.data.len() as u32;
        self.data.extend((0..WIDTH).map(|_| rng.vector(0.4)));
        graph.one(Op::Constant, start)
    }

    fn simplify(&mut self, graph: &Graph, result: &mut Graph) {
        self.known.clear();
        self.places.clear();
        result.nodes.clear();
        for old in &graph.nodes {
            let mut node = *old;
            if matches!(old.op, Op::Input | Op::Constant) {
                self.places.push(result.add(node.op, node.inputs));
                continue;
            }
            let count = old.inputs().len();
            for input in &mut node.inputs[..count] {
                *input = self.places[*input as usize];
            }
            if matches!(old.op, Op::Add | Op::Multiply) {
                let key = |id: u32| (result.is_constant(id), id);
                if key(node.inputs[0]) > key(node.inputs[1]) {
                    node.inputs.swap(0, 1);
                }
            }
            let place = self.replacement(result, &node).unwrap_or_else(|| {
                *self
                    .known
                    .entry(node)
                    .or_insert_with(|| result.add(node.op, node.inputs))
            });
            self.places.push(place);
        }
        result.output = self.places[graph.output as usize];
    }

    fn replacement(&mut self, graph: &mut Graph, node: &Node) -> Option<u32> {
        let [first, second, _] = node.inputs;
        if node.inputs().iter().all(|input| graph.is_constant(*input)) {
            let row = |place: usize| graph.nodes[node.inputs[place] as usize].inputs[0];
            let value = |place: usize| &self.data[row(place) as usize];
            let values = compute(node.op, value, || row(1), &self.data);
            return Some(self.constant(graph, values));
        }
        let above = graph.nodes[first as usize];
        match node.op {
            Op::Add if graph.is_all(second, 0.0, &self.data) => Some(first),
            Op::Multiply if graph.is_all(second, 1.0, &self.data) => Some(first),
            Op::Flip if above.op == Op::Flip => Some(above.inputs[0]),
            _ => None,
        }
    }

    fn remove_unused(&mut self, graph: &Graph, result: &mut Graph) {
        let places = &mut self.places;
        places.clear();
        places.resize(graph.nodes.len(), NONE);
        places[graph.output as usize] = 0;
        for (i, node) in graph.nodes.iter().enumerate().rev() {
            if places[i] != NONE {
                for input in node.inputs() {
                    places[*input as usize] = 0;
                }
            }
        }
        result.nodes.clear();
        for (i, node) in graph.nodes.iter().enumerate() {
            if places[i] == NONE {
                continue;
            }
            let mut node = *node;
            let count = node.inputs().len();
            for input in &mut node.inputs[..count] {
                *input = places[*input as usize];
            }
            places[i] = result.add(node.op, node.inputs);
        }
        result.output = places[graph.output as usize];
    }

    fn optimize(&mut self, graph: &Graph, best: &mut Graph) {
        let mut middle = std::mem::take(&mut self.middle);
        let mut smaller = std::mem::take(&mut self.spare);
        self.remove_unused(graph, best);
        loop {
            self.simplify(best, &mut middle);
            let fused = middle.fuse(&mut self.uses);
            self.remove_unused(&middle, &mut smaller);
            std::mem::swap(best, &mut smaller);
            if fused == 0 && smaller.nodes.len() == best.nodes.len() {
                break;
            }
        }
        self.middle = middle;
        self.spare = smaller;
    }

    fn make_graph(&mut self, layers: usize, rng: &mut Rng, graph: &mut Graph) {
        self.data.clear();
        graph.nodes.clear();
        let mut x = graph.add(Op::Input, [NONE; 3]);
        let mut earlier = x;
        for _ in 0..layers {
            match rng.next() % 6 {
                0 => {
                    let weights = self.matrix(graph, rng);
                    let bias = self.constant(graph, rng.vector(1.0));
                    let product = graph.two(Op::MatMul, x, weights);
                    let sum = graph.two(Op::Add, bias, product);
                    x = graph.one(Op::Relu, sum);
                }
                1 => {
                    let a = self.constant(graph, rng.vector(0.5));
                    let b = self.constant(graph, rng.vector(0.5));
                    let factor = graph.two(Op::Add, a, b);
                    let turned = graph.one(Op::Flip, factor);
                    let scaled = graph.two(Op::Multiply, turned, x);
                    let shift = self.constant(graph, rng.vector(1.0));
                    x = graph.two(Op::Add, scaled, shift);
                }
                2 => {
                    let once = graph.one(Op::Flip, x);
                    x = graph.one(Op::Flip, once);
                }
                3 => {
                    let ones = self.constant(graph, [1.0; WIDTH]);
                    let zeros = self.constant(graph, [0.0; WIDTH]);
                    let scaled = graph.two(Op::Multiply, x, ones);
                    x = graph.two(Op::Add, scaled, zeros);
                }
                4 => {
                    let left = graph.one(Op::Relu, x);
                    let right = graph.one(Op::Relu, x);
                    let sum = graph.two(Op::Add, left, right);
                    let half = self.constant(graph, [0.5; WIDTH]);
                    let scaled = graph.two(Op::Multiply, sum, half);
                    x = graph.two(Op::Add, scaled, earlier);
                    earlier = scaled;
                }
                _ => {
                    let weights = self.matrix(graph, rng);
                    let extra = graph.two(Op::MatMul, x, weights);
                    graph.one(Op::Relu, extra);
                }
            }
        }
        graph.output = x;
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let layers: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 7201 };
    let mut optimizer = Optimizer::default();
    let mut graph = Graph::default();
    let mut smaller = Graph::default();
    let mut values = Vec::new();
    let mut before = 0;
    let mut after = 0;
    let mut same = 0;
    let mut total = 0.0;
    let mut checksum = 0;
    for _ in 0..count {
        optimizer.make_graph(layers, &mut rng, &mut graph);
        optimizer.optimize(&graph, &mut smaller);
        before += graph.nodes.len();
        after += smaller.nodes.len();
        let input = rng.vector(1.0);
        let wanted = graph.run(&input, &optimizer.data, &mut values);
        let found = smaller.run(&input, &optimizer.data, &mut values);
        let near = |(a, b): (&f64, &f64)| (a - b) * (a - b) < 0.000001;
        same += wanted.iter().zip(&found).all(near) as usize;
        total += found.iter().sum::<f64>();
        for id in smaller.nodes.iter().flat_map(Node::inputs) {
            checksum = (checksum * 31 + *id as u64) % 1000000007;
        }
    }
    println!(
        "graph_optimizer graphs={count} layers={layers} before={before} after={after} same={same} sum={total:.4} checksum={checksum}"
    );
}
