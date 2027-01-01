//! Remembers the starts of past prompts in a tree, so that a language model server
//! does not work them out again, as SGLang's radix cache does.
//!
//! Tokens take 32 bits and are compared 16 at a time. A node keeps the first token of
//! each child in a short list, and the memory of removed nodes is used again.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

const CHATS: usize = 400;
const SYSTEM_PROMPTS: usize = 12;
const LONGEST: usize = 3000;
const RUNNING: usize = 24;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn add_tokens(&mut self, least: usize, spread: usize, out: &mut Vec<u32>) {
        for _ in 0..least + self.next() % spread {
            out.push((self.next() % 32000) as u32);
        }
    }
}

#[derive(Clone, Copy)]
struct Child {
    first: u32,
    node: u32,
}

#[derive(Default)]
struct Node {
    tokens: Vec<u32>,
    children: Vec<Child>,
    parent: u32,
    users: u32,
    last_used: u32,
}

struct Tree {
    nodes: Vec<Node>,
    spare: Vec<u32>,
    leaves: BinaryHeap<Reverse<(u32, u32)>>,
    size: usize,
    capacity: usize,
    clock: u32,
    evicted: usize,
}

impl Tree {
    fn take_node(&mut self) -> u32 {
        self.spare.pop().unwrap_or_else(|| {
            self.nodes.push(Node::default());
            self.nodes.len() as u32 - 1
        })
    }

    /// Stores the tokens. Returns the node where they end and how many were known.
    fn insert(&mut self, tokens: &[u32]) -> (u32, usize) {
        self.clock += 1;
        let mut node = 0;
        let mut found = 0;
        while found < tokens.len() {
            let children = &self.nodes[node as usize].children;
            let Some(at) = children
                .iter()
                .position(|child| child.first == tokens[found])
            else {
                break;
            };
            let mut child = children[at].node;
            let same = common_start(&self.nodes[child as usize].tokens, &tokens[found..]);
            if same < self.nodes[child as usize].tokens.len() {
                child = self.split(node, at, child, same);
            }
            self.nodes[child as usize].last_used = self.clock;
            node = child;
            found += same;
        }
        if found == tokens.len() {
            return (node, found);
        }
        let leaf = self.take_node();
        self.nodes[node as usize].children.push(Child {
            first: tokens[found],
            node: leaf,
        });
        let new = &mut self.nodes[leaf as usize];
        new.tokens.extend_from_slice(&tokens[found..]);
        new.parent = node;
        new.users = 0;
        new.last_used = self.clock;
        self.size += tokens.len() - found;
        (leaf, found)
    }

    fn split(&mut self, parent: u32, at: usize, node: u32, count: usize) -> u32 {
        let upper = self.take_node();
        self.nodes[parent as usize].children[at].node = upper;
        let [lower, upper_node] = self
            .nodes
            .get_disjoint_mut([node as usize, upper as usize])
            .unwrap();
        upper_node.tokens.extend_from_slice(&lower.tokens[..count]);
        lower.tokens.copy_within(count.., 0);
        lower.tokens.truncate(lower.tokens.len() - count);
        upper_node.children.push(Child {
            first: lower.tokens[0],
            node,
        });
        upper_node.parent = parent;
        upper_node.users = lower.users;
        lower.parent = upper;
        upper
    }

    fn change_users(&mut self, mut node: u32, change: i32) {
        while node > 0 {
            let current = &mut self.nodes[node as usize];
            current.users = current.users.wrapping_add_signed(change);
            node = current.parent;
        }
    }

    fn evict(&mut self) {
        if self.size <= self.capacity {
            return;
        }
        let mut leaves = std::mem::take(&mut self.leaves).into_vec();
        leaves.clear();
        for (id, node) in self.nodes.iter().enumerate().skip(1) {
            if node.is_free_leaf() {
                leaves.push(Reverse((node.last_used, id as u32)));
            }
        }
        let mut leaves = BinaryHeap::from(leaves);
        while self.size > self.capacity * 9 / 10 {
            let Some(Reverse((_, id))) = leaves.pop() else {
                break;
            };
            let node = &mut self.nodes[id as usize];
            let count = node.tokens.len();
            node.tokens.clear();
            let parent = node.parent;
            self.spare.push(id);
            self.size -= count;
            self.evicted += count;
            let above = &mut self.nodes[parent as usize];
            let at = above.children.iter().position(|child| child.node == id);
            above.children.swap_remove(at.unwrap());
            if parent > 0 && above.is_free_leaf() {
                leaves.push(Reverse((above.last_used, parent)));
            }
        }
        self.leaves = leaves;
    }
}

impl Node {
    fn is_free_leaf(&self) -> bool {
        self.children.is_empty() && self.users == 0 && !self.tokens.is_empty()
    }
}

fn common_start(left: &[u32], right: &[u32]) -> usize {
    let chunks = left.as_chunks::<16>().0.iter().zip(right.as_chunks().0);
    let start = 16 * chunks.take_while(|(a, b)| a == b).count();
    let rest = left[start..].iter().zip(&right[start..]);
    start + rest.take_while(|(a, b)| a == b).count()
}

fn main() {
    let requests: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let capacity: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6701 };
    let systems: Vec<Vec<u32>> = (0..SYSTEM_PROMPTS)
        .map(|_| {
            let mut tokens = Vec::new();
            rng.add_tokens(100, 500, &mut tokens);
            tokens
        })
        .collect();
    let mut chats: Vec<Vec<u32>> = (0..CHATS)
        .map(|i| systems[i % SYSTEM_PROMPTS].clone())
        .collect();
    let mut tree = Tree {
        nodes: vec![Node::default()],
        spare: Vec::new(),
        leaves: BinaryHeap::new(),
        size: 0,
        capacity,
        clock: 0,
        evicted: 0,
    };
    let mut running: VecDeque<(usize, u32)> = VecDeque::with_capacity(RUNNING);
    let mut asked = 0;
    let mut found = 0;
    let mut checksum = 0;
    for _ in 0..requests {
        if running.len() == RUNNING {
            let (chat, node) = running.pop_front().unwrap();
            rng.add_tokens(20, 100, &mut chats[chat]);
            tree.insert(&chats[chat]);
            tree.change_users(node, -1);
        }
        let limit = 1 + rng.next() % CHATS;
        let chat = rng.next() % limit;
        if chats[chat].len() > LONGEST {
            chats[chat].clone_from(&systems[rng.next() % SYSTEM_PROMPTS]);
        }
        rng.add_tokens(10, 60, &mut chats[chat]);
        let (node, known) = tree.insert(&chats[chat]);
        tree.change_users(node, 1);
        running.push_back((chat, node));
        asked += chats[chat].len();
        found += known;
        checksum = (checksum * 31 + known) % 1000000007;
        tree.evict();
    }
    println!(
        "prefix_cache requests={requests} asked={asked} found={found} evicted={} nodes={} size={} checksum={checksum}",
        tree.evicted,
        tree.nodes.len() - tree.spare.len(),
        tree.size
    );
}
