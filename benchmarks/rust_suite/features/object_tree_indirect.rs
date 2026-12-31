//! Builds and searches a tree of objects that own their children.
struct Node {
    key: i64,
    left: Option<Box<Node>>,
    right: Option<Box<Node>>,
}

fn build(low: i64, high: i64) -> Option<Box<Node>> {
    if low >= high {
        return None;
    }
    let middle = (low + high) / 2;
    Some(Box::new(Node {
        key: middle * 2,
        left: build(low, middle),
        right: build(middle + 1, high),
    }))
}

fn contains(node: &Option<Box<Node>>, key: i64) -> bool {
    match node {
        None => false,
        Some(node) if node.key == key => true,
        Some(node) if key < node.key => contains(&node.left, key),
        Some(node) => contains(&node.right, key),
    }
}

fn height(node: &Option<Box<Node>>) -> i64 {
    match node {
        None => 0,
        Some(node) => 1 + height(&node.left).max(height(&node.right)),
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let tree = build(0, n);
    let mut seed = 23;
    let mut found = 0;
    for _ in 0..n {
        seed = step(seed);
        if contains(&tree, seed % (n * 2)) {
            found += 1;
        }
    }
    println!(
        "object_tree_indirect n={n} found={found} height={}",
        height(&tree)
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
