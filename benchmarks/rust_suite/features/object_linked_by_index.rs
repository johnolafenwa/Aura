//! Follows a linked list kept as objects that name the next position.
struct Node {
    value: i64,
    after: Option<usize>,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let n = n as usize;
    let mut nodes = Vec::new();
    for i in 0..n {
        nodes.push(Node {
            value: i as i64 * 7 % 1000,
            after: None,
        });
    }
    let mut at = 0;
    for _ in 0..n - 1 {
        let other = (at + 7919) % n;
        if other == 0 {
            break;
        }
        nodes[at].after = Some(other);
        at = other;
    }
    let mut total = 0;
    let mut length = 0;
    for _ in 0..4 {
        let mut here = Some(0);
        while let Some(at) = here {
            total += nodes[at].value * (length % 3);
            length += 1;
            here = nodes[at].after;
        }
    }
    println!("object_linked_by_index n={n} length={length} total={total}");
}
