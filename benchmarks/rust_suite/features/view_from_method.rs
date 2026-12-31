//! Reaches elements through a method that returns a view.
struct Node {
    label: String,
    count: i64,
}

struct Graph {
    nodes: Vec<Node>,
}

impl Graph {
    fn node(&mut self, at: usize) -> &mut Node {
        &mut self.nodes[at]
    }

    fn peek(&self, at: usize) -> &Node {
        &self.nodes[at]
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut graph = Graph {
        nodes: (0..500)
            .map(|i| Node {
                label: format!("n{i}"),
                count: 0,
            })
            .collect(),
    };
    let mut seed = 17;
    let mut letters = 0;
    for _ in 0..n {
        seed = step(seed);
        let node = graph.node((seed % 500) as usize);
        node.count += seed % 3;
    }
    for i in 0..n as usize {
        let node = graph.peek(i % 500);
        letters += node.label.len() as i64 + node.count % 2;
    }
    println!(
        "view_from_method n={n} letters={letters} total={}",
        graph.nodes.iter().map(|node| node.count).sum::<i64>()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
