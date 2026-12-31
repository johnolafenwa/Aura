//! Hands out the memory blocks of a language model server's key/value cache, as vLLM
//! does: answers with the same start share blocks, a shared block is copied before
//! it changes, and old blocks are kept for later until their room is needed.
//!
//! Block numbers and tokens take 32 bits, tokens lie in the block, tokens are added a
//! block at a time, and freed lists of blocks are used again.
use hashbrown::hash_map::{Entry, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

const BLOCK_TOKENS: usize = 16;
const PREFIXES: usize = 48;
const NONE: u32 = u32::MAX;
const NO_HASH: u64 = u64::MAX;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn tokens(&mut self, least: usize, spread: usize, out: &mut Vec<u32>) {
        for _ in 0..least + self.next() % spread {
            out.push((self.next() % 32000) as u32);
        }
    }
}

/// The keys are hashes already, so one multiplication spreads them.
#[derive(Default)]
struct Spread(u64);

impl Hasher for Spread {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _: &[u8]) {
        unreachable!("every key is one number")
    }

    fn write_u64(&mut self, key: u64) {
        self.0 = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

#[derive(Clone)]
struct Block {
    tokens: [u32; BLOCK_TOKENS],
    hash: u64,
    users: u32,
    before: u32,
    after: u32,
}

struct Sequence {
    blocks: Vec<u32>,
    length: usize,
    hash: u64,
}

#[derive(Default)]
struct Stats {
    reused: usize,
    copied: usize,
    evicted: usize,
    stopped: usize,
}

struct Pool {
    /// The last block is the head of the ring of unused blocks.
    blocks: Vec<Block>,
    known: HashMap<u64, u32, BuildHasherDefault<Spread>>,
    unused: usize,
    spare: Vec<Vec<u32>>,
    stats: Stats,
}

impl Pool {
    fn new(count: usize) -> Pool {
        let empty = Block {
            tokens: [0; BLOCK_TOKENS],
            hash: NO_HASH,
            users: 0,
            before: count as u32,
            after: count as u32,
        };
        let mut pool = Pool {
            blocks: vec![empty; count + 1],
            known: HashMap::with_capacity_and_hasher(count, Default::default()),
            unused: 0,
            spare: Vec::new(),
            stats: Stats::default(),
        };
        for id in 0..count {
            pool.add_unused(id as u32);
        }
        pool
    }

    fn add_unused(&mut self, id: u32) {
        let head = self.blocks.len() - 1;
        let last = self.blocks[head].before;
        self.blocks[id as usize].before = last;
        self.blocks[id as usize].after = head as u32;
        self.blocks[last as usize].after = id;
        self.blocks[head].before = id;
        self.unused += 1;
    }

    fn remove_unused(&mut self, id: u32) {
        let Block { before, after, .. } = self.blocks[id as usize];
        self.blocks[before as usize].after = after;
        self.blocks[after as usize].before = before;
        self.unused -= 1;
    }

    fn allocate(&mut self) -> u32 {
        let id = self.blocks[self.blocks.len() - 1].after;
        self.remove_unused(id);
        let block = &mut self.blocks[id as usize];
        block.users = 1;
        if block.hash != NO_HASH {
            self.known.remove(&block.hash);
            block.hash = NO_HASH;
            self.stats.evicted += 1;
        }
        id
    }

    fn release(&mut self, mut sequence: Sequence) {
        for &id in sequence.blocks.iter().rev() {
            let block = &mut self.blocks[id as usize];
            block.users -= 1;
            if block.users == 0 {
                self.add_unused(id);
            }
        }
        sequence.blocks.clear();
        self.spare.push(sequence.blocks);
    }

    fn append(&mut self, sequence: &mut Sequence, mut tokens: &[u32]) {
        while !tokens.is_empty() {
            let used = sequence.length % BLOCK_TOKENS;
            let mut id = if used == 0 {
                NONE
            } else {
                sequence.blocks[sequence.blocks.len() - 1]
            };
            if used == 0 {
                id = self.allocate();
                sequence.blocks.push(id);
            } else if self.blocks[id as usize].users > 1 {
                let old = id as usize;
                id = self.allocate();
                self.blocks[id as usize].tokens = self.blocks[old].tokens;
                self.blocks[old].users -= 1;
                *sequence.blocks.last_mut().unwrap() = id;
                self.stats.copied += 1;
            }
            let (part, rest) = tokens.split_at(tokens.len().min(BLOCK_TOKENS - used));
            tokens = rest;
            let block = &mut self.blocks[id as usize];
            block.tokens[used..used + part.len()].copy_from_slice(part);
            sequence.length += part.len();
            sequence.hash = part.iter().fold(sequence.hash, next_hash);
            if used + part.len() == BLOCK_TOKENS {
                if let Entry::Vacant(entry) = self.known.entry(sequence.hash) {
                    entry.insert(id);
                    block.hash = sequence.hash;
                }
            }
        }
    }

    fn start(&mut self, prompt: &[u32]) -> Sequence {
        let mut sequence = Sequence {
            blocks: self.spare.pop().unwrap_or_default(),
            length: 0,
            hash: 7,
        };
        for tokens in prompt.as_chunks::<BLOCK_TOKENS>().0 {
            let hash = tokens.iter().fold(sequence.hash, next_hash);
            let Some(&id) = self.known.get(&hash) else {
                break;
            };
            if self.blocks[id as usize].users == 0 {
                self.remove_unused(id);
            }
            self.blocks[id as usize].users += 1;
            self.stats.reused += 1;
            sequence.blocks.push(id);
            sequence.length += BLOCK_TOKENS;
            sequence.hash = hash;
        }
        let known = sequence.length;
        self.append(&mut sequence, &prompt[known..]);
        sequence
    }

    fn fork(&mut self, sequence: &Sequence) -> Sequence {
        let mut blocks = self.spare.pop().unwrap_or_default();
        blocks.extend_from_slice(&sequence.blocks);
        for &id in &blocks {
            self.blocks[id as usize].users += 1;
        }
        Sequence {
            blocks,
            ..*sequence
        }
    }

    fn make_room(&mut self, live: &mut Vec<Sequence>, wanted: usize) {
        while self.unused < wanted {
            self.release(live.remove(0));
            self.stats.stopped += 1;
        }
    }
}

fn next_hash(hash: u64, token: &u32) -> u64 {
    (hash * 1000003 + *token as u64 + 1) % 1000000000039
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let actions: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 6601 };
    let prefixes: Vec<Vec<u32>> = (0..PREFIXES)
        .map(|_| {
            let mut tokens = Vec::new();
            rng.tokens(40, 300, &mut tokens);
            tokens
        })
        .collect();
    let mut pool = Pool::new(size);
    let mut live: Vec<Sequence> = Vec::new();
    let mut lengths = 0;
    let mut tokens = Vec::new();
    for _ in 0..actions {
        let action = rng.next() % 100;
        tokens.clear();
        if live.is_empty() || action < 12 {
            let id = rng.next();
            tokens.extend_from_slice(&prefixes[id % (1 + rng.next() % PREFIXES)]);
            rng.tokens(1, 100, &mut tokens);
            pool.make_room(&mut live, tokens.len() / BLOCK_TOKENS + 1);
            live.push(pool.start(&tokens));
        } else if action < 82 {
            pool.make_room(&mut live, 4);
            if !live.is_empty() {
                let at = rng.next() % live.len();
                rng.tokens(1, 32, &mut tokens);
                pool.append(&mut live[at], &tokens);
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
    let mut checksum = 0;
    for sequence in &live {
        let mut left = sequence.length;
        for &id in &sequence.blocks {
            let used = left.min(BLOCK_TOKENS);
            left -= used;
            for token in &pool.blocks[id as usize].tokens[..used] {
                checksum = (checksum * 31 + *token as u64) % 1000000007;
            }
        }
    }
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
