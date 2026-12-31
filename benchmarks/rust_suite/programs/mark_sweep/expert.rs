//! A small garbage collector with objects of a fixed size, marks in a separate list of
//! bits, and a sweep that looks at 64 objects at a time.
const ROOTS: usize = 1024;
const NONE: u32 = u32::MAX;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// An object has at most two fields.
#[derive(Clone, Copy)]
struct Object {
    fields: [u32; 2],
    value: u32,
}

struct Memory {
    objects: Vec<Object>,
    /// Bits for the slots that are in use, and those that can be reached.
    alive: Vec<u64>,
    marked: Vec<u64>,
    free: Vec<u32>,
    open: Vec<u32>,
    roots: [u32; ROOTS],
    collections: usize,
    freed: usize,
}

impl Memory {
    fn allocate(&mut self, object: Object, limit: usize) -> u32 {
        if self.free.is_empty() && self.objects.len() >= limit {
            self.collect();
        }
        let slot = match self.free.pop() {
            Some(slot) => {
                self.objects[slot as usize] = object;
                slot
            }
            None => {
                self.objects.push(object);
                if self.objects.len() > self.alive.len() * 64 {
                    self.alive.push(0);
                    self.marked.push(0);
                }
                self.objects.len() as u32 - 1
            }
        };
        self.alive[slot as usize / 64] |= 1 << (slot % 64);
        slot
    }

    fn reach(&mut self, slot: u32) {
        if slot != NONE {
            let word = &mut self.marked[slot as usize / 64];
            if *word >> (slot % 64) & 1 == 0 {
                *word |= 1 << (slot % 64);
                self.open.push(slot);
            }
        }
    }

    fn collect(&mut self) {
        for root in self.roots {
            self.reach(root);
        }
        while let Some(slot) = self.open.pop() {
            let [first, second] = self.objects[slot as usize].fields;
            self.reach(second);
            self.reach(first);
        }
        for (at, (alive, marked)) in self.alive.iter_mut().zip(&mut self.marked).enumerate() {
            let mut dead = *alive & !*marked;
            self.freed += dead.count_ones() as usize;
            while dead != 0 {
                self.free.push(at as u32 * 64 + dead.trailing_zeros());
                dead &= dead - 1;
            }
            *alive = *marked;
            *marked = 0;
        }
        self.collections += 1;
    }
}

fn main() {
    let steps: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let limit: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 239 };
    let mut memory = Memory {
        objects: Vec::with_capacity(limit),
        alive: Vec::new(),
        marked: Vec::new(),
        free: Vec::with_capacity(limit),
        open: Vec::new(),
        roots: [NONE; ROOTS],
        collections: 0,
        freed: 0,
    };
    for step in 0..steps {
        let root = rng.next() as usize % ROOTS;
        let mut fields = [NONE; 2];
        // Nothing here moves when the memory is cleaned, so the fields can be read first.
        if memory.roots[root] != NONE && rng.next() % 20 != 0 {
            fields[0] = memory.roots[root];
        }
        let other = memory.roots[rng.next() as usize % ROOTS];
        if other != NONE && rng.next() % 64 == 0 {
            fields[1] = other;
        }
        let slot = memory.allocate(
            Object {
                fields,
                value: step as u32,
            },
            limit,
        );
        memory.roots[root] = slot;
        if step % 1000 == 999 {
            for _ in 0..ROOTS / 4 {
                memory.roots[rng.next() as usize % ROOTS] = NONE;
            }
        }
    }
    memory.collect();
    let mut sum = 0;
    let mut living = 0;
    for (slot, object) in memory.objects.iter().enumerate() {
        if memory.alive[slot / 64] >> (slot % 64) & 1 == 1 {
            let fields = object.fields.iter().filter(|&&field| field != NONE).count();
            living += 1;
            sum += object.value as usize * (1 + fields);
        }
    }
    println!(
        "mark_sweep steps={steps} limit={limit} collections={} freed={} living={living} sum={sum}",
        memory.collections, memory.freed
    );
}
