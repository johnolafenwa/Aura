//! Trains a small neural network with an engine that follows single numbers: every sum,
//! product and tanh becomes a node, and slopes flow back through the nodes.

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

/// How a node was made. Nodes are used many times, so they name each other by their place
/// in the graph's list.
enum Origin {
    Given,
    Sum(usize, usize),
    Product(usize, usize),
    Tanh(usize),
}

struct Node {
    value: f64,
    slope: f64,
    origin: Origin,
}

struct Graph {
    nodes: Vec<Node>,
}

impl Graph {
    fn push(&mut self, value: f64, origin: Origin) -> usize {
        self.nodes.push(Node {
            value,
            slope: 0.0,
            origin,
        });
        self.nodes.len() - 1
    }

    fn value(&mut self, value: f64) -> usize {
        self.push(value, Origin::Given)
    }

    fn sum(&mut self, left: usize, right: usize) -> usize {
        let total = self.nodes[left].value + self.nodes[right].value;
        self.push(total, Origin::Sum(left, right))
    }

    fn product(&mut self, left: usize, right: usize) -> usize {
        let result = self.nodes[left].value * self.nodes[right].value;
        self.push(result, Origin::Product(left, right))
    }

    fn tanh(&mut self, input: usize) -> usize {
        let result = self.nodes[input].value.tanh();
        self.push(result, Origin::Tanh(input))
    }

    /// Finds the slope of the last node with respect to every node before it.
    fn backward(&mut self) {
        self.nodes.last_mut().unwrap().slope = 1.0;
        for place in (0..self.nodes.len()).rev() {
            let Node { value, slope, .. } = self.nodes[place];
            match self.nodes[place].origin {
                Origin::Given => {}
                Origin::Sum(left, right) => {
                    self.nodes[left].slope += slope;
                    self.nodes[right].slope += slope;
                }
                Origin::Product(left, right) => {
                    let by_left = slope * self.nodes[right].value;
                    let by_right = slope * self.nodes[left].value;
                    self.nodes[left].slope += by_left;
                    self.nodes[right].slope += by_right;
                }
                Origin::Tanh(input) => self.nodes[input].slope += slope * (1.0 - value * value),
            }
        }
    }
}

struct Neuron {
    weights: Vec<usize>,
    bias: usize,
}

impl Neuron {
    fn forward(&self, graph: &mut Graph, inputs: &[usize]) -> usize {
        let mut total = self.bias;
        for (&weight, &input) in self.weights.iter().zip(inputs) {
            let part = graph.product(weight, input);
            total = graph.sum(total, part);
        }
        graph.tanh(total)
    }
}

/// Layers of neurons whose weights are the first nodes of the graph.
struct Network {
    layers: Vec<Vec<Neuron>>,
}

impl Network {
    fn new(graph: &mut Graph, sizes: &[usize], rng: &mut Rng) -> Network {
        let mut layers = Vec::new();
        for pair in sizes.windows(2) {
            let mut layer = Vec::new();
            for _ in 0..pair[1] {
                let weights = (0..pair[0])
                    .map(|_| graph.value(rng.unit() * 2.0 - 1.0))
                    .collect();
                let bias = graph.value(0.0);
                layer.push(Neuron { weights, bias });
            }
            layers.push(layer);
        }
        Network { layers }
    }

    fn forward(&self, graph: &mut Graph, inputs: &[usize]) -> usize {
        let mut values = inputs.to_vec();
        for layer in &self.layers {
            values = layer
                .iter()
                .map(|neuron| neuron.forward(graph, &values))
                .collect();
        }
        values[0]
    }
}

struct Point {
    x: f64,
    y: f64,
    label: f64,
}

/// Two half circles that reach into each other.
fn make_moons(count: usize, rng: &mut Rng) -> Vec<Point> {
    let mut points = Vec::new();
    for i in 0..count {
        let angle = rng.unit() * std::f64::consts::PI;
        let x = angle.cos() + (rng.unit() - 0.5) * 0.3;
        let y = angle.sin() + (rng.unit() - 0.5) * 0.3;
        points.push(if i % 2 == 0 {
            Point { x, y, label: 0.9 }
        } else {
            Point {
                x: 1.0 - x,
                y: 0.5 - y,
                label: -0.9,
            }
        });
    }
    points
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, hidden, rounds) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 17011 };
    let points = make_moons(count, &mut rng);
    let mut graph = Graph { nodes: Vec::new() };
    let network = Network::new(&mut graph, &[2, hidden, hidden, 1], &mut rng);
    let weights = graph.nodes.len();
    let (mut first, mut last, mut right, mut nodes) = (0.0, 0.0, 0, 0);
    for round in 0..rounds {
        // The mean of the squared errors.
        let mut loss = graph.value(0.0);
        right = 0;
        for point in &points {
            let inputs = [graph.value(point.x), graph.value(point.y)];
            let output = network.forward(&mut graph, &inputs);
            let label = graph.value(-point.label);
            let error = graph.sum(output, label);
            let square = graph.product(error, error);
            loss = graph.sum(loss, square);
            if graph.nodes[output].value * point.label > 0.0 {
                right += 1;
            }
        }
        let share = graph.value(1.0 / count as f64);
        loss = graph.product(loss, share);
        last = graph.nodes[loss].value;
        if round == 0 {
            first = last;
        }
        graph.backward();
        nodes += graph.nodes.len();
        // Only the weights stay for the next round.
        graph.nodes.truncate(weights);
        for node in &mut graph.nodes {
            node.value -= 0.2 * node.slope;
            node.slope = 0.0;
        }
    }
    let size: f64 = graph.nodes.iter().map(|node| node.value * node.value).sum();
    println!(
        "scalar_autograd points={count} hidden={hidden} rounds={rounds} nodes={nodes} first={first:.6} last={last:.6} right={right} size={size:.5}"
    );
}
