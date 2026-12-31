//! A small garbage collector: objects point at each other, and a full heap is cleaned by
//! marking what can be reached and freeing the rest.
const ROOTS: usize = 1024;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Object {
    fields: Vec<usize>,
    value: usize,
    marked: bool,
    alive: bool,
}

struct Memory {
    objects: Vec<Object>,
    free: Vec<usize>,
    roots: Vec<Option<usize>>,
    collections: usize,
    freed: usize,
}

impl Memory {
    fn allocate(&mut self, value: usize, limit: usize) -> usize {
        if self.free.is_empty() && self.objects.len() >= limit {
            self.collect();
        }
        let object = Object {
            fields: Vec::new(),
            value,
            marked: false,
            alive: true,
        };
        match self.free.pop() {
            Some(slot) => {
                self.objects[slot] = object;
                slot
            }
            None => {
                self.objects.push(object);
                self.objects.len() - 1
            }
        }
    }

    fn collect(&mut self) {
        self.mark();
        self.sweep();
        self.collections += 1;
    }

    fn mark(&mut self) {
        let mut open: Vec<usize> = self.roots.iter().filter_map(|root| *root).collect();
        while let Some(slot) = open.pop() {
            if self.objects[slot].marked {
                continue;
            }
            self.objects[slot].marked = true;
            for &target in &self.objects[slot].fields {
                if !self.objects[target].marked {
                    open.push(target);
                }
            }
        }
    }

    fn sweep(&mut self) {
        for (slot, object) in self.objects.iter_mut().enumerate() {
            if object.marked {
                object.marked = false;
            } else if object.alive {
                object.alive = false;
                object.fields.clear();
                self.free.push(slot);
                self.freed += 1;
            }
        }
    }
}

fn main() {
    let steps: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let limit: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 239 };
    let mut memory = Memory {
        objects: Vec::new(),
        free: Vec::new(),
        roots: vec![None; ROOTS],
        collections: 0,
        freed: 0,
    };
    for step in 0..steps {
        let root = rng.next() as usize % ROOTS;
        let slot = memory.allocate(step, limit);
        // The new object goes in front of the root's old list, or starts it again.
        if let Some(old) = memory.roots[root] {
            if rng.next() % 20 != 0 {
                memory.objects[slot].fields.push(old);
            }
        }
        let other = memory.roots[rng.next() as usize % ROOTS];
        if let Some(other) = other {
            if rng.next() % 64 == 0 {
                memory.objects[slot].fields.push(other);
            }
        }
        memory.roots[root] = Some(slot);
        if step % 1000 == 999 {
            for _ in 0..ROOTS / 4 {
                memory.roots[rng.next() as usize % ROOTS] = None;
            }
        }
    }
    memory.collect();
    let mut sum = 0;
    let mut living = 0;
    for object in &memory.objects {
        if object.alive {
            living += 1;
            sum += object.value * (1 + object.fields.len());
        }
    }
    println!(
        "mark_sweep steps={steps} limit={limit} collections={} freed={} living={living} sum={sum}",
        memory.collections, memory.freed
    );
}
