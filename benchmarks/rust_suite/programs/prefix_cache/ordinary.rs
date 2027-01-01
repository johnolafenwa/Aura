//! Remembers the starts of past prompts in a tree, so that a language model server
//! does not work them out again, as SGLang's radix cache does.
//!
//! Each node holds a run of tokens. When the tree is too large, the leaves that were
//! used longest ago go first, but never the ones that a running answer needs.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};

const CHATS: usize = 400;
const SYSTEM_PROMPTS: usize = 12;
const LONGEST: usize = 3000;
const RUNNING: usize = 24;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn tokens(&mut self, least: usize, spread: usize) -> Vec<i64> {
        let count = least + self.next() % spread;
        (0..count).map(|_| (self.next() % 32000) as i64).collect()
    }
}

struct Node {
    tokens: Vec<i64>,
    /// Finds a child by its first token.
    children: HashMap<i64, usize>,
    parent: usize,
    /// How many running answers need this node.
    users: usize,
    last_used: usize,
}

/// Where a walk down the tree ended, and how many tokens it found.
struct Place {
    node: usize,
    found: usize,
}

struct Tree {
    nodes: Vec<Node>,
    /// Numbers of removed nodes that can be used again.
    spare: Vec<usize>,
    size: usize,
    capacity: usize,
    clock: usize,
    evicted: usize,
}

impl Tree {
    fn new(capacity: usize) -> Tree {
        let root = Node {
            tokens: Vec::new(),
            children: HashMap::new(),
            parent: 0,
            users: 0,
            last_used: 0,
        };
        Tree {
            nodes: vec![root],
            spare: Vec::new(),
            size: 0,
            capacity,
            clock: 0,
            evicted: 0,
        }
    }

    /// Follows the tokens as far as they are known. A node that fits only in part is
    /// split in two.
    fn walk(&mut self, tokens: &[i64]) -> Place {
        self.clock += 1;
        let mut node = 0;
        let mut found = 0;
        while found < tokens.len() {
            let Some(&(mut child)) = self.nodes[node].children.get(&tokens[found]) else {
                break;
            };
            let same = common_start(&self.nodes[child].tokens, &tokens[found..]);
            if same < self.nodes[child].tokens.len() {
                child = self.split(child, same);
            }
            self.nodes[child].last_used = self.clock;
            node = child;
            found += same;
        }
        Place { node, found }
    }

    /// Puts a new node with the first tokens between a node and its parent.
    fn split(&mut self, id: usize, count: usize) -> usize {
        let node = &mut self.nodes[id];
        let rest = node.tokens.split_off(count);
        let start = std::mem::replace(&mut node.tokens, rest);
        let first = start[0];
        let parent = node.parent;
        let upper = Node {
            tokens: start,
            children: HashMap::from([(node.tokens[0], id)]),
            parent,
            users: node.users,
            last_used: node.last_used,
        };
        let upper = self.add(upper);
        self.nodes[parent].children.insert(first, upper);
        self.nodes[id].parent = upper;
        upper
    }

    fn add(&mut self, node: Node) -> usize {
        if let Some(id) = self.spare.pop() {
            self.nodes[id] = node;
            return id;
        }
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// Stores the tokens and returns the node where they end.
    fn insert(&mut self, tokens: &[i64]) -> Place {
        let place = self.walk(tokens);
        if place.found == tokens.len() {
            return place;
        }
        let rest = &tokens[place.found..];
        self.size += rest.len();
        let leaf = self.add(Node {
            tokens: rest.to_vec(),
            children: HashMap::new(),
            parent: place.node,
            users: 0,
            last_used: self.clock,
        });
        self.nodes[place.node].children.insert(rest[0], leaf);
        Place {
            node: leaf,
            found: place.found,
        }
    }

    /// Calls a function on a node and on all nodes above it but the root.
    fn upward(&mut self, mut node: usize, change: impl Fn(&mut Node)) {
        while node > 0 {
            change(&mut self.nodes[node]);
            node = self.nodes[node].parent;
        }
    }

    /// Drops the leaves that were used longest ago until a tenth of the room is free.
    fn evict(&mut self) {
        if self.size <= self.capacity {
            return;
        }
        let mut leaves: BinaryHeap<_> = (1..self.nodes.len())
            .filter(|&id| self.is_free_leaf(id))
            .map(|id| Reverse((self.nodes[id].last_used, id)))
            .collect();
        while self.size > self.capacity * 9 / 10 {
            let Some(Reverse((_, id))) = leaves.pop() else {
                break;
            };
            let tokens = std::mem::take(&mut self.nodes[id].tokens);
            let parent = self.nodes[id].parent;
            self.nodes[parent].children.remove(&tokens[0]);
            self.spare.push(id);
            self.size -= tokens.len();
            self.evicted += tokens.len();
            if parent > 0 && self.is_free_leaf(parent) {
                leaves.push(Reverse((self.nodes[parent].last_used, parent)));
            }
        }
    }

    fn is_free_leaf(&self, id: usize) -> bool {
        let node = &self.nodes[id];
        node.children.is_empty() && node.users == 0 && !node.tokens.is_empty()
    }
}

fn common_start(left: &[i64], right: &[i64]) -> usize {
    left.iter().zip(right).take_while(|(a, b)| a == b).count()
}

struct Running {
    chat: usize,
    node: usize,
}

fn main() {
    let requests: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let capacity: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6701 };
    let systems: Vec<Vec<i64>> = (0..SYSTEM_PROMPTS).map(|_| rng.tokens(100, 500)).collect();
    let mut chats: Vec<Vec<i64>> = (0..CHATS)
        .map(|i| systems[i % SYSTEM_PROMPTS].clone())
        .collect();
    let mut tree = Tree::new(capacity);
    let mut running: VecDeque<Running> = VecDeque::new();
    let mut asked = 0;
    let mut found = 0;
    let mut checksum = 0;
    for _ in 0..requests {
        if running.len() == RUNNING {
            // The oldest answer is done: store it too.
            let done = running.pop_front().unwrap();
            chats[done.chat].extend(rng.tokens(20, 100));
            tree.insert(&chats[done.chat]);
            tree.upward(done.node, |node| node.users -= 1);
        }
        let limit = 1 + rng.next() % CHATS;
        let chat = rng.next() % limit;
        if chats[chat].len() > LONGEST {
            chats[chat] = systems[rng.next() % SYSTEM_PROMPTS].clone();
        }
        chats[chat].extend(rng.tokens(10, 60));
        let place = tree.insert(&chats[chat]);
        tree.upward(place.node, |node| node.users += 1);
        let node = place.node;
        running.push_back(Running { chat, node });
        asked += chats[chat].len();
        found += place.found;
        checksum = (checksum * 31 + place.found) % 1000000007;
        tree.evict();
    }
    println!(
        "prefix_cache requests={requests} asked={asked} found={found} evicted={} nodes={} size={} checksum={checksum}",
        tree.evicted,
        tree.nodes.len() - tree.spare.len(),
        tree.size
    );
}
