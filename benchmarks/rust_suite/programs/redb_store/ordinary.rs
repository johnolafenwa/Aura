//! An ordered key-value store in one file, with the same design as the Aura version:
//! a copy-on-write B+tree of 4 KiB pages that are only added to the end of the file,
//! and durable commits. The expert version is redb, which also reuses old pages.
use memmap2::Mmap;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};

const PAGE: usize = 4096;
const FANOUT: usize = 200;
const COMMITS: usize = 20;
const MAGIC: i64 = 7310031;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// A leaf has values, and a branch has one more child than it has keys.
#[derive(Default)]
struct Node {
    leaf: bool,
    keys: Vec<i64>,
    values: Vec<Vec<u8>>,
    children: Vec<usize>,
    bytes: usize,
}

struct Split {
    key: i64,
    right: Node,
}

struct Inserted {
    page: usize,
    split: Option<Split>,
    added: usize,
}

fn get_int(bytes: &[u8], at: usize) -> i64 {
    i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn get_short(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize
}

/// The child whose subtree holds `key`. A key in a branch is the least key of the
/// subtree to its right.
fn child_index(keys: &[i64], key: i64) -> usize {
    match keys.binary_search(&key) {
        Ok(at) => at + 1,
        Err(at) => at,
    }
}

fn put_in_leaf(node: &mut Node, key: i64, value: Vec<u8>) -> usize {
    match node.keys.binary_search(&key) {
        Ok(at) => {
            node.bytes = node.bytes + value.len() - node.values[at].len();
            node.values[at] = value;
            0
        }
        Err(at) => {
            node.bytes += value.len() + 10;
            node.keys.insert(at, key);
            node.values.insert(at, value);
            1
        }
    }
}

fn split_leaf(node: &mut Node) -> Split {
    let mut right = Node {
        leaf: true,
        ..Node::default()
    };
    let half = node.bytes / 2;
    let mut at = node.keys.len();
    while right.bytes < half && at > 1 {
        at -= 1;
        let size = node.values[at].len() + 10;
        node.bytes -= size;
        right.bytes += size;
    }
    right.keys = node.keys.split_off(at);
    right.values = node.values.split_off(at);
    Split {
        key: right.keys[0],
        right,
    }
}

fn split_branch(node: &mut Node) -> Split {
    let half = node.keys.len() / 2;
    let right = Node {
        keys: node.keys.split_off(half + 1),
        children: node.children.split_off(half + 1),
        ..Node::default()
    };
    Split {
        key: node.keys.pop().unwrap(),
        right,
    }
}

fn encode(node: &Node) -> Vec<u8> {
    let mut out = Vec::with_capacity(PAGE);
    out.push(node.leaf as u8);
    out.extend_from_slice(&(node.keys.len() as u16).to_le_bytes());
    if node.leaf {
        for (key, value) in node.keys.iter().zip(&node.values) {
            out.extend_from_slice(&key.to_le_bytes());
            out.extend_from_slice(&(value.len() as u16).to_le_bytes());
            out.extend_from_slice(value);
        }
    } else {
        for key in &node.keys {
            out.extend_from_slice(&key.to_le_bytes());
        }
        for child in &node.children {
            out.extend_from_slice(&(*child as i64).to_le_bytes());
        }
    }
    out.resize(PAGE, 0);
    out
}

fn decode(page: &[u8]) -> Node {
    let mut node = Node {
        leaf: page[0] == 1,
        ..Node::default()
    };
    let count = get_short(page, 1);
    let mut at = 3;
    if node.leaf {
        for _ in 0..count {
            node.keys.push(get_int(page, at));
            let size = get_short(page, at + 8);
            node.values.push(page[at + 10..at + 10 + size].to_vec());
            at += 10 + size;
        }
    } else {
        node.keys = (0..count).map(|i| get_int(page, at + 8 * i)).collect();
        at += 8 * count;
        node.children = (0..count + 1)
            .map(|i| get_int(page, at + 8 * i) as usize)
            .collect();
    }
    node
}

/// The sum of a commit page's three numbers, so that a torn page is noticed.
fn commit_sum(root: i64, count: i64, page: i64) -> i64 {
    (root * 31 + count) % 1000000007 * 31 + page + MAGIC
}

struct Tree {
    nodes: HashMap<usize, Node>,
    root: usize,
    count: usize,
    next_page: usize,
    committed: usize,
}

impl Tree {
    fn create() -> Tree {
        let nodes = HashMap::from([(
            0,
            Node {
                leaf: true,
                ..Node::default()
            },
        )]);
        Tree {
            nodes,
            root: 0,
            count: 0,
            next_page: 1,
            committed: 0,
        }
    }

    /// Moves a page that is already in the file to a new place before a change.
    fn writable(&mut self, page: usize) -> usize {
        if page >= self.committed {
            return page;
        }
        let node = self.nodes.remove(&page).unwrap();
        self.add(node)
    }

    fn add(&mut self, node: Node) -> usize {
        let page = self.next_page;
        self.nodes.insert(page, node);
        self.next_page += 1;
        page
    }

    fn insert_at(&mut self, start: usize, key: i64, value: Vec<u8>) -> Inserted {
        let page = self.writable(start);
        let node = self.nodes.get_mut(&page).unwrap();
        if node.leaf {
            let added = put_in_leaf(node, key, value);
            let split = (node.bytes + 3 > PAGE).then(|| split_leaf(node));
            return Inserted { page, split, added };
        }
        let index = child_index(&node.keys, key);
        let next = node.children[index];
        let below = self.insert_at(next, key, value);
        let right = below.split.map(|split| (split.key, self.add(split.right)));
        let node = self.nodes.get_mut(&page).unwrap();
        node.children[index] = below.page;
        let mut split = None;
        if let Some((separator, right_page)) = right {
            node.keys.insert(index, separator);
            node.children.insert(index + 1, right_page);
            if node.keys.len() > FANOUT {
                split = Some(split_branch(node));
            }
        }
        Inserted {
            page,
            split,
            added: below.added,
        }
    }

    fn insert(&mut self, key: i64, value: Vec<u8>) {
        let done = self.insert_at(self.root, key, value);
        self.root = done.page;
        self.count += done.added;
        if let Some(split) = done.split {
            let right = self.add(split.right);
            let root = Node {
                keys: vec![split.key],
                children: vec![self.root, right],
                ..Node::default()
            };
            self.root = self.add(root);
        }
    }

    /// Leaves may become small or empty; they are not joined.
    fn remove(&mut self, key: i64) -> bool {
        let mut page = self.writable(self.root);
        self.root = page;
        while !self.nodes[&page].leaf {
            let index = child_index(&self.nodes[&page].keys, key);
            let child = self.writable(self.nodes[&page].children[index]);
            self.nodes.get_mut(&page).unwrap().children[index] = child;
            page = child;
        }
        let node = self.nodes.get_mut(&page).unwrap();
        let Ok(at) = node.keys.binary_search(&key) else {
            return false;
        };
        node.keys.remove(at);
        node.bytes -= node.values.remove(at).len() + 10;
        self.count -= 1;
        true
    }

    /// Appends the changed pages and then the page that makes them count.
    fn commit(&mut self, file: &mut File) -> io::Result<()> {
        let mut out = io::BufWriter::new(&mut *file);
        for page in self.committed..self.next_page {
            out.write_all(&encode(&self.nodes[&page]))?;
        }
        out.flush()?;
        drop(out);
        file.sync_all()?;
        let (root, count, page) = (self.root as i64, self.count as i64, self.next_page as i64);
        let mut last = Vec::with_capacity(PAGE);
        for number in [MAGIC, root, count, commit_sum(root, count, page)] {
            last.extend_from_slice(&number.to_le_bytes());
        }
        last.resize(PAGE, 0);
        file.write_all(&last)?;
        file.sync_all()?;
        self.nodes.insert(
            self.next_page,
            Node {
                leaf: true,
                ..Node::default()
            },
        );
        self.next_page += 1;
        self.committed = self.next_page;
        Ok(())
    }

    /// Finds the last whole commit in the file.
    fn open(map: &[u8]) -> io::Result<Tree> {
        for page in (0..map.len() / PAGE).rev() {
            let last = &map[page * PAGE..(page + 1) * PAGE];
            let (root, count) = (get_int(last, 8), get_int(last, 16));
            if get_int(last, 0) == MAGIC
                && root < page as i64
                && get_int(last, 24) == commit_sum(root, count, page as i64)
            {
                return Ok(Tree {
                    nodes: HashMap::new(),
                    root: root as usize,
                    count: count as usize,
                    next_page: page + 1,
                    committed: page + 1,
                });
            }
        }
        Err(io::ErrorKind::InvalidData.into())
    }

    fn load(&mut self, map: &[u8], page: usize) -> &Node {
        self.nodes
            .entry(page)
            .or_insert_with(|| decode(&map[page * PAGE..(page + 1) * PAGE]))
    }

    /// The leaf that would hold `key`, and the least key of the next leaf.
    fn find_leaf(&mut self, map: &[u8], key: i64) -> (usize, Option<i64>) {
        let mut page = self.root;
        let mut following = None;
        loop {
            let node = self.load(map, page);
            if node.leaf {
                return (page, following);
            }
            let index = child_index(&node.keys, key);
            if index < node.keys.len() {
                following = Some(node.keys[index]);
            }
            page = node.children[index];
        }
    }
}

fn value_for(seed: i64) -> Vec<u8> {
    format!("{seed:020}")
        .repeat(1 + seed as usize % 7)
        .into_bytes()
}

fn write_store(path: &str, n: usize) -> io::Result<()> {
    let mut tree = Tree::create();
    let mut file = File::create(path)?;
    let mut rng = Rng { state: 101 };
    for commit in 0..COMMITS {
        for _ in n * commit / COMMITS..n * (commit + 1) / COMMITS {
            let key = rng.next();
            tree.insert(key, value_for(rng.next()));
        }
        tree.commit(&mut file)?;
    }
    let mut again = Rng { state: 101 };
    for i in 0..n {
        let key = again.next();
        let seed = again.next();
        if i % 4 == 0 {
            tree.remove(key);
        } else if i % 4 == 1 {
            tree.insert(key, value_for(seed / 2));
        }
    }
    tree.commit(&mut file)
}

fn read_store(path: &str, n: usize) -> io::Result<String> {
    // SAFETY: nothing else opens the file, which this program has just written.
    let map = unsafe { Mmap::map(&File::open(path)?)? };
    let mut tree = Tree::open(&map)?;
    let (mut found, mut bytes, mut sum) = (0, 0, 0);
    let mut rng = Rng { state: 101 };
    for _ in 0..n {
        let key = rng.next();
        rng.next();
        let (page, _) = tree.find_leaf(&map, key);
        let node = &tree.nodes[&page];
        if let Ok(at) = node.keys.binary_search(&key) {
            let value = &node.values[at];
            found += 1;
            bytes += value.len();
            sum += value[value.len() - 1] as i64;
        }
    }
    let (mut scanned, mut scan_sum) = (0, 0);
    for _ in 0..n / 100 {
        let mut from = Some(rng.next());
        let mut left = 100;
        while let Some(key) = from.filter(|_| left > 0) {
            let (page, following) = tree.find_leaf(&map, key);
            let node = &tree.nodes[&page];
            let start = node.keys.partition_point(|other| *other < key);
            for (key, value) in node.keys.iter().zip(&node.values).skip(start).take(left) {
                left -= 1;
                scanned += 1;
                scan_sum += key % 1000 + value.len() as i64;
            }
            from = following;
        }
    }
    Ok(format!(
        "keys={} found={found} bytes={bytes} sum={sum} scanned={scanned} scan_sum={scan_sum}",
        tree.count
    ))
}

fn main() -> io::Result<()> {
    let path = std::env::args().nth(1).unwrap() + "/store.db";
    let n: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    write_store(&path, n)?;
    println!("redb_store inserts={n} {}", read_store(&path, n)?);
    Ok(())
}
