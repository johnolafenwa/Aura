//! Keeps numbers in a generic search tree stored in a list.
struct Leaf<K> {
    key: K,
    left: i64,
    right: i64,
}

struct Tree<K> {
    nodes: Vec<Leaf<K>>,
}

fn place<K: Ord>(tree: &mut Tree<K>, key: K) -> bool {
    if tree.nodes.is_empty() {
        tree.nodes.push(Leaf {
            key,
            left: -1,
            right: -1,
        });
        return true;
    }
    let mut at = 0;
    let fresh = tree.nodes.len() as i64;
    loop {
        let node = &mut tree.nodes[at];
        if key < node.key {
            if node.left < 0 {
                node.left = fresh;
                break;
            }
            at = node.left as usize;
        } else if node.key < key {
            if node.right < 0 {
                node.right = fresh;
                break;
            }
            at = node.right as usize;
        } else {
            return false;
        }
    }
    tree.nodes.push(Leaf {
        key,
        left: -1,
        right: -1,
    });
    true
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut tree = Tree { nodes: Vec::new() };
    let mut seed = 23;
    let mut fresh = 0;
    for _ in 0..n {
        seed = step(seed);
        if place(&mut tree, seed % (n * 2)) {
            fresh += 1;
        }
    }
    let mut check: i64 = 0;
    for node in &tree.nodes {
        check = (check * 31 + node.key + node.left - node.right).rem_euclid(1000000007);
    }
    println!("generic_tree_map n={n} fresh={fresh} check={check}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
