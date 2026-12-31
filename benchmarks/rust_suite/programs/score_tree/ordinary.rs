//! Keeps players in order of their scores in a balanced tree (a treap): adds, removes, and
//! finds the player in a given place.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Node {
    score: i64,
    player: i64,
    priority: i64,
    size: i64,
    left: Tree,
    right: Tree,
}

type Tree = Option<Box<Node>>;

fn size_of(tree: &Tree) -> i64 {
    tree.as_ref().map_or(0, |node| node.size)
}

fn update(node: &mut Node) {
    node.size = 1 + size_of(&node.left) + size_of(&node.right);
}

/// Splits a tree into the players below `score` and the rest.
fn split(tree: Tree, score: i64) -> (Tree, Tree) {
    let Some(mut node) = tree else {
        return (None, None);
    };
    if node.score < score {
        let (low, high) = split(node.right.take(), score);
        node.right = low;
        update(&mut node);
        (Some(node), high)
    } else {
        let (low, high) = split(node.left.take(), score);
        node.left = high;
        update(&mut node);
        (low, Some(node))
    }
}

/// Joins two trees when every score in the first is below every score in the second.
fn join(low: Tree, high: Tree) -> Tree {
    match (low, high) {
        (None, tree) | (tree, None) => tree,
        (Some(mut low), Some(high)) if low.priority > high.priority => {
            low.right = join(low.right.take(), Some(high));
            update(&mut low);
            Some(low)
        }
        (low, Some(mut high)) => {
            high.left = join(low, high.left.take());
            update(&mut high);
            Some(high)
        }
    }
}

fn player_at(tree: &Tree, place: i64) -> i64 {
    let Some(node) = tree else { return -1 };
    let before = size_of(&node.left);
    if place < before {
        player_at(&node.left, place)
    } else if place == before {
        node.player
    } else {
        player_at(&node.right, place - before - 1)
    }
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 233 };
    let mut tree: Tree = None;
    let mut scores = Vec::new();
    let mut checksum = 0;
    for step in 0..count {
        // The player's number makes each score different.
        let score = rng.next() % 1000000 * 1000000 + step;
        let (low, high) = split(tree, score);
        let priority = rng.next();
        let node = Node {
            score,
            player: step,
            priority,
            size: 1,
            left: None,
            right: None,
        };
        tree = join(join(low, Some(Box::new(node))), high);
        scores.push(score);
        if step % 3 == 2 {
            let old = scores[rng.next() as usize % scores.len()];
            let (before, rest) = split(tree, old);
            let (_, after) = split(rest, old + 1);
            tree = join(before, after);
        }
        let place = rng.next() % size_of(&tree);
        checksum = (checksum * 31 + player_at(&tree, place)) % 1000000007;
    }
    println!(
        "score_tree count={count} left={} best={} checksum={checksum}",
        size_of(&tree),
        player_at(&tree, size_of(&tree) - 1)
    );
}
