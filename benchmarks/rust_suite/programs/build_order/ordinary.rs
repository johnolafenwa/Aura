//! Plans a build: which package to build when, how many steps the longest chain has, and
//! what must be rebuilt after a change.
use std::collections::{HashMap, HashSet, VecDeque};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Plan {
    needs: HashMap<String, HashSet<String>>,
    /// The packages that need each package.
    users: HashMap<String, Vec<String>>,
    /// The packages in the order in which they were added.
    names: Vec<String>,
}

fn make_plan(count: i64, rng: &mut Rng) -> Plan {
    let mut plan = Plan {
        needs: HashMap::new(),
        users: HashMap::new(),
        names: Vec::new(),
    };
    for id in 0..count {
        let name = format!("package-{id}");
        plan.users.insert(name.clone(), Vec::new());
        let mut wanted = HashSet::new();
        if id > 0 {
            for _ in 0..rng.next() % 6 {
                // Mostly recent packages, as in a real tree of layers.
                let other = format!("package-{}", (id - 1 - rng.next() % 400).max(0));
                if !wanted.contains(&other) {
                    plan.users.get_mut(&other).unwrap().push(name.clone());
                    wanted.insert(other);
                }
            }
        }
        plan.names.push(name.clone());
        plan.needs.insert(name, wanted);
    }
    plan
}

/// The build order, or an empty list when the packages need each other in a circle.
fn build_order(plan: &Plan) -> Vec<String> {
    let mut waiting: HashMap<String, usize> = HashMap::new();
    let mut ready = VecDeque::new();
    for name in &plan.names {
        let wanted = &plan.needs[name];
        waiting.insert(name.clone(), wanted.len());
        if wanted.is_empty() {
            ready.push_back(name.clone());
        }
    }
    let mut order = Vec::new();
    while let Some(name) = ready.pop_front() {
        for user in &plan.users[&name] {
            let left = waiting.get_mut(user).unwrap();
            *left -= 1;
            if *left == 0 {
                ready.push_back(user.clone());
            }
        }
        order.push(name);
    }
    if order.len() < plan.needs.len() {
        return Vec::new();
    }
    order
}

fn longest_chain(plan: &Plan, order: &[String]) -> i64 {
    let mut depth: HashMap<String, i64> = HashMap::new();
    let mut longest = 0;
    for name in order {
        let mut deepest = 0;
        for other in &plan.needs[name] {
            deepest = deepest.max(depth[other]);
        }
        depth.insert(name.clone(), deepest + 1);
        longest = longest.max(deepest + 1);
    }
    longest
}

fn rebuilt_after(plan: &Plan, changed: &str) -> usize {
    let mut seen = HashSet::new();
    let mut stack = vec![changed.to_string()];
    while let Some(name) = stack.pop() {
        if seen.contains(&name) {
            continue;
        }
        for user in &plan.users[&name] {
            if !seen.contains(user) {
                stack.push(user.clone());
            }
        }
        seen.insert(name);
    }
    seen.len()
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 223 };
    let plan = make_plan(count, &mut rng);
    let order = build_order(&plan);
    let longest = longest_chain(&plan, &order);
    let mut rebuilt = 0;
    for _ in 0..5 {
        rebuilt += rebuilt_after(
            &plan,
            &format!("package-{}", count / 2 + rng.next() % (count / 2)),
        );
    }
    let mut checksum = 0;
    for name in &order {
        checksum = (checksum * 31 + name[8..].parse::<i64>().unwrap()) % 1000000007;
    }
    println!(
        "build_order count={count} built={} longest={longest} rebuilt={rebuilt} last={} checksum={checksum}",
        order.len(),
        order[order.len() - 1]
    );
}
