//! Plans a build with a number for each package and all links in two flat lists. Names are
//! only read and looked up once.
use hashbrown::HashMap;
use std::fmt::Write;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// For every item, a range of `items`.
struct Links {
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl Links {
    fn of(&self, item: u32) -> &[u32] {
        &self.items[self.starts[item as usize] as usize..self.starts[item as usize + 1] as usize]
    }
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 223 };
    let mut numbers: HashMap<String, u32> = HashMap::with_capacity(count as usize);
    let mut names: Vec<String> = Vec::with_capacity(count as usize);
    let mut needs = Links {
        starts: vec![0],
        items: Vec::new(),
    };
    let mut other = String::new();
    for id in 0..count {
        let first = needs.items.len();
        if id > 0 {
            for _ in 0..rng.next() % 6 {
                other.clear();
                write!(other, "package-{}", (id - 1 - rng.next() % 400).max(0)).unwrap();
                let number = numbers[other.as_str()];
                if !needs.items[first..].contains(&number) {
                    needs.items.push(number);
                }
            }
        }
        needs.starts.push(needs.items.len() as u32);
        let name = format!("package-{id}");
        numbers.insert(name.clone(), id as u32);
        names.push(name);
    }
    let count = count as usize;
    let mut users = Links {
        starts: vec![0; count + 1],
        items: vec![0; needs.items.len()],
    };
    for &item in &needs.items {
        users.starts[item as usize + 1] += 1;
    }
    for at in 0..count {
        users.starts[at + 1] += users.starts[at];
    }
    let mut next = users.starts.clone();
    for item in 0..count as u32 {
        for &other in needs.of(item) {
            users.items[next[other as usize] as usize] = item;
            next[other as usize] += 1;
        }
    }

    let mut waiting: Vec<u32> = needs
        .starts
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .collect();
    let mut depth = vec![1u32; count];
    // Packages are built in the order in which they enter this list.
    let mut order: Vec<u32> = Vec::with_capacity(count);
    order.extend((0..count as u32).filter(|&item| waiting[item as usize] == 0));
    let mut at = 0;
    while at < order.len() {
        let item = order[at];
        at += 1;
        for &user in users.of(item) {
            depth[user as usize] = depth[user as usize].max(depth[item as usize] + 1);
            waiting[user as usize] -= 1;
            if waiting[user as usize] == 0 {
                order.push(user);
            }
        }
    }
    let longest = depth.iter().max().unwrap();
    let mut rebuilt = 0;
    let mut seen = vec![0u8; count];
    let mut stack = Vec::new();
    for round in 1..=5 {
        let changed = count / 2 + rng.next() as usize % (count / 2);
        seen[changed] = round;
        stack.push(changed as u32);
        while let Some(item) = stack.pop() {
            rebuilt += 1;
            for &user in users.of(item) {
                if seen[user as usize] != round {
                    seen[user as usize] = round;
                    stack.push(user);
                }
            }
        }
    }
    let checksum = order
        .iter()
        .fold(0, |sum, &item| (sum * 31 + item as u64) % 1000000007);
    println!(
        "build_order count={count} built={} longest={longest} rebuilt={rebuilt} last={} checksum={checksum}",
        order.len(),
        names[order[order.len() - 1] as usize]
    );
}
