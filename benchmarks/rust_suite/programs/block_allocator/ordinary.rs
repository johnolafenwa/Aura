//! Hands out the memory blocks of a language model server's key/value cache, as vLLM
//! does: answers with the same start share blocks, a shared block is copied before
//! it changes, and old blocks are kept for later until their room is needed.
use std::collections::HashMap;

const BLOCK_TOKENS: usize = 16;
const PREFIXES: usize = 48;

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

#[derive(Default)]
struct Block {
    users: usize,
    /// The hash of all tokens up to the end of this block, if it is full.
    hash: Option<i64>,
    tokens: Vec<i64>,
    /// Neighbours in the line of unused blocks.
    before: Option<usize>,
    after: Option<usize>,
}

struct Sequence {
    blocks: Vec<usize>,
    length: usize,
    hash: i64,
}

#[derive(Default)]
struct Stats {
    reused: usize,
    copied: usize,
    evicted: usize,
    stopped: usize,
}

#[derive(Default)]
struct Pool {
    blocks: Vec<Block>,
    /// Finds a full block by its hash.
    known: HashMap<i64, usize>,
    /// Unused blocks, the one that has waited longest first.
    first: Option<usize>,
    last: Option<usize>,
    unused: usize,
    stats: Stats,
}

impl Pool {
    fn new(count: usize) -> Pool {
        let mut pool = Pool::default();
        for id in 0..count {
            pool.blocks.push(Block::default());
            pool.add_unused(id);
        }
        pool
    }

    fn add_unused(&mut self, id: usize) {
        self.blocks[id].before = self.last;
        self.blocks[id].after = None;
        match self.last {
            Some(last) => self.blocks[last].after = Some(id),
            None => self.first = Some(id),
        }
        self.last = Some(id);
        self.unused += 1;
    }

    fn remove_unused(&mut self, id: usize) {
        let Block { before, after, .. } = self.blocks[id];
        match before {
            Some(before) => self.blocks[before].after = after,
            None => self.first = after,
        }
        match after {
            Some(after) => self.blocks[after].before = before,
            None => self.last = before,
        }
        self.unused -= 1;
    }

    /// Takes the block that has waited longest and forgets what it held.
    fn allocate(&mut self) -> usize {
        let id = self.first.expect("there is an unused block");
        self.remove_unused(id);
        let block = &mut self.blocks[id];
        if let Some(hash) = block.hash.take() {
            self.known.remove(&hash);
            self.stats.evicted += 1;
        }
        block.users = 1;
        block.tokens.clear();
        id
    }

    /// Uses a block again that already holds the wanted tokens.
    fn reuse(&mut self, hash: i64) -> Option<usize> {
        let id = *self.known.get(&hash)?;
        if self.blocks[id].users == 0 {
            self.remove_unused(id);
        }
        self.blocks[id].users += 1;
        self.stats.reused += 1;
        Some(id)
    }

    fn release(&mut self, sequence: Sequence) {
        // The end of an answer is the least likely part to be wanted again.
        for id in sequence.blocks.into_iter().rev() {
            self.blocks[id].users -= 1;
            if self.blocks[id].users == 0 {
                self.add_unused(id);
            }
        }
    }

    /// Adds one token. The caller makes sure that there is an unused block.
    fn append(&mut self, sequence: &mut Sequence, token: i64) {
        let used = sequence.length % BLOCK_TOKENS;
        if used == 0 {
            sequence.blocks.push(self.allocate());
        } else {
            let old = sequence.blocks[sequence.blocks.len() - 1];
            if self.blocks[old].users > 1 {
                let id = self.allocate();
                self.blocks[id].tokens = self.blocks[old].tokens.clone();
                self.blocks[old].users -= 1;
                *sequence.blocks.last_mut().unwrap() = id;
                self.stats.copied += 1;
            }
        }
        let id = sequence.blocks[sequence.blocks.len() - 1];
        self.blocks[id].tokens.push(token);
        sequence.length += 1;
        sequence.hash = next_hash(sequence.hash, token);
        if used == BLOCK_TOKENS - 1 && !self.known.contains_key(&sequence.hash) {
            self.blocks[id].hash = Some(sequence.hash);
            self.known.insert(sequence.hash, id);
        }
    }

    fn start(&mut self, prompt: &[i64]) -> Sequence {
        let mut sequence = Sequence {
            blocks: Vec::new(),
            length: 0,
            hash: 7,
        };
        while sequence.length + BLOCK_TOKENS <= prompt.len() {
            let tokens = &prompt[sequence.length..sequence.length + BLOCK_TOKENS];
            let hash = tokens.iter().copied().fold(sequence.hash, next_hash);
            let Some(id) = self.reuse(hash) else { break };
            sequence.blocks.push(id);
            sequence.length += BLOCK_TOKENS;
            sequence.hash = hash;
        }
        for &token in &prompt[sequence.length..] {
            self.append(&mut sequence, token);
        }
        sequence
    }

    /// A second answer that shares every block with the first.
    fn fork(&mut self, sequence: &Sequence) -> Sequence {
        for &id in &sequence.blocks {
            self.blocks[id].users += 1;
        }
        Sequence {
            blocks: sequence.blocks.clone(),
            ..*sequence
        }
    }

    /// Stops answers until this many blocks are unused.
    fn make_room(&mut self, live: &mut Vec<Sequence>, wanted: usize) {
        while self.unused < wanted {
            self.release(live.remove(0));
            self.stats.stopped += 1;
        }
    }
}

fn next_hash(hash: i64, token: i64) -> i64 {
    (hash * 1000003 + token + 1) % 1000000000039
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let actions: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6601 };
    let prefixes: Vec<Vec<i64>> = (0..PREFIXES).map(|_| rng.tokens(40, 300)).collect();
    let mut pool = Pool::new(size);
    let mut live: Vec<Sequence> = Vec::new();
    let mut lengths = 0;
    for _ in 0..actions {
        let action = rng.next() % 100;
        if live.is_empty() || action < 12 {
            let id = rng.next();
            let mut prompt = prefixes[id % (1 + rng.next() % PREFIXES)].clone();
            prompt.extend(rng.tokens(1, 100));
            pool.make_room(&mut live, prompt.len() / BLOCK_TOKENS + 1);
            live.push(pool.start(&prompt));
        } else if action < 82 {
            pool.make_room(&mut live, 4);
            if !live.is_empty() {
                let at = rng.next() % live.len();
                for token in rng.tokens(1, 32) {
                    pool.append(&mut live[at], token);
                }
            }
        } else if action < 90 {
            let copy = pool.fork(&live[rng.next() % live.len()]);
            live.push(copy);
        } else {
            let sequence = live.remove(rng.next() % live.len());
            lengths += sequence.length;
            pool.release(sequence);
        }
    }
    let checksum = live
        .iter()
        .flat_map(|sequence| &sequence.blocks)
        .flat_map(|&id| &pool.blocks[id].tokens)
        .fold(0, |sum, token| (sum * 31 + token) % 1000000007);
    let Stats {
        reused,
        copied,
        evicted,
        stopped,
    } = pool.stats;
    println!(
        "block_allocator blocks={size} actions={actions} reused={reused} copied={copied} evicted={evicted} stopped={stopped} live={} finished={lengths} checksum={checksum}",
        live.len()
    );
}
