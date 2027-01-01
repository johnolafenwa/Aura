//! Sends requests to the copies of a model that serve them. Requests of one user go
//! to the same copy, whose cache knows the conversation, unless it is too busy. Copies
//! fail and come back, and what they were doing then moves to other copies.
//!
//! Users are numbers, and the hash of a user's name is worked out once. A table by the
//! top bits of a hash leads almost straight to its spot on the ring.
use std::io::Write;

const SPOTS: usize = 100;
const WHEEL: usize = 1200;
const TICKS_TO_CHANGE: usize = 2000;
const NONE: u32 = u32::MAX;
const TABLE_BITS: u32 = 12;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

#[derive(Clone, Copy)]
struct Spot {
    position: u64,
    replica: u32,
}

#[derive(Clone, Copy)]
struct Task {
    request: u32,
    user: u32,
    replica: u32,
    /// How many times the copy had failed when the task began.
    failures: u32,
}

#[derive(Clone, Copy)]
struct User {
    /// Zero until the user is seen first.
    hash: u64,
    home: u32,
}

struct Router {
    up: Vec<bool>,
    loads: Vec<u32>,
    failures: Vec<u32>,
    served: Vec<u32>,
    ring: Vec<Spot>,
    /// The first spot at or after each value of the top bits.
    table: Vec<u32>,
    up_count: usize,
    active: usize,
    users: Vec<User>,
    kept: usize,
    moved: usize,
    retried: usize,
}

impl Router {
    fn add(&mut self, replica: usize) {
        self.up[replica] = true;
        self.up_count += 1;
        for spot in 0..SPOTS {
            self.ring.push(Spot {
                position: hash_name(format_args!("replica-{replica}#{spot}")),
                replica: replica as u32,
            });
        }
        self.ring.sort_unstable_by_key(|spot| spot.position);
        self.index();
    }

    fn remove(&mut self, replica: usize) {
        self.up[replica] = false;
        self.up_count -= 1;
        self.ring.retain(|spot| spot.replica != replica as u32);
        self.index();
    }

    fn index(&mut self) {
        let mut spot = 0;
        for (top, first) in self.table.iter_mut().enumerate() {
            let position = (top as u64) << (64 - TABLE_BITS);
            while spot < self.ring.len() && self.ring[spot].position < position {
                spot += 1;
            }
            *first = spot as u32;
        }
    }

    fn choose(&mut self, user: u32, rng: &mut Rng) -> u32 {
        if user == NONE {
            let first = self.random_up(rng);
            let second = self.random_up(rng);
            return if self.loads[second] < self.loads[first] {
                second as u32
            } else {
                first as u32
            };
        }
        let limit = ((self.active + 1) * 5 / (self.up_count * 4) + 1) as u32;
        let known = &mut self.users[user as usize];
        if known.hash == 0 {
            known.hash = hash_name(format_args!("user-{user}"));
        }
        let position = known.hash;
        let mut start = self.table[(position >> (64 - TABLE_BITS)) as usize] as usize;
        while start < self.ring.len() && self.ring[start].position < position {
            start += 1;
        }
        let (before, after) = self.ring.split_at(start);
        let found = after
            .iter()
            .chain(before)
            .find(|spot| self.loads[spot.replica as usize] < limit);
        let replica = match found {
            Some(spot) => spot.replica,
            None => self.ring[start % self.ring.len()].replica,
        };
        let known = &mut self.users[user as usize];
        if known.home == replica {
            self.kept += 1;
        } else if known.home != NONE {
            self.moved += 1;
        }
        known.home = replica;
        replica
    }

    fn random_up(&self, rng: &mut Rng) -> usize {
        loop {
            let replica = rng.next() % self.up.len();
            if self.up[replica] {
                return replica;
            }
        }
    }

    fn start(&mut self, request: u32, user: u32, rng: &mut Rng) -> Task {
        let replica = self.choose(user, rng);
        self.loads[replica as usize] += 1;
        self.active += 1;
        Task {
            request,
            user,
            replica,
            failures: self.failures[replica as usize],
        }
    }

    fn finish(&mut self, task: &Task) {
        let replica = task.replica as usize;
        if self.failures[replica] == task.failures {
            self.loads[replica] -= 1;
            self.served[replica] += 1;
            self.active -= 1;
        }
    }

    fn fail(&mut self, replica: usize, wheel: &[Vec<Task>], lost: &mut Vec<Task>) {
        self.remove(replica);
        lost.clear();
        let failures = self.failures[replica];
        let here = |task: &&Task| task.replica == replica as u32 && task.failures == failures;
        lost.extend(wheel.iter().flatten().filter(here));
        lost.sort_unstable_by_key(|task| task.request);
        self.failures[replica] += 1;
        self.loads[replica] = 0;
        self.active -= lost.len();
        self.retried += lost.len();
    }
}

fn hash_name(name: std::fmt::Arguments) -> u64 {
    let mut text = [0u8; 48];
    let mut rest = &mut text[..];
    rest.write_fmt(name).unwrap();
    let left = rest.len();
    let hash = text[..48 - left]
        .iter()
        .fold(14695981039346656037, |hash: u64, byte| {
            (hash ^ *byte as u64).wrapping_mul(1099511628211)
        });
    let hash = (hash ^ (hash >> 32)).wrapping_mul(11400714819323198485);
    hash ^ (hash >> 29)
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let [copies, requests, users] = args[..] else {
        panic!("give the copies, the requests and the users")
    };
    let mut rng = Rng { state: 7001 };
    let unseen = User {
        hash: 0,
        home: NONE,
    };
    let mut router = Router {
        up: vec![false; copies],
        loads: vec![0; copies],
        failures: vec![0; copies],
        served: vec![0; copies],
        ring: Vec::with_capacity(copies * SPOTS),
        table: vec![0; 1 << TABLE_BITS],
        up_count: 0,
        active: 0,
        users: vec![unseen; users],
        kept: 0,
        moved: 0,
        retried: 0,
    };
    for i in 0..copies {
        router.add(i);
    }
    let mut wheel: Vec<Vec<Task>> = vec![Vec::new(); WHEEL];
    let mut lost = Vec::new();
    let mut checksum = 0;
    let mut busiest = 0;
    for tick in 0..requests {
        for task in &wheel[tick % WHEEL] {
            router.finish(task);
        }
        wheel[tick % WHEEL].clear();
        if tick % TICKS_TO_CHANGE == TICKS_TO_CHANGE - 1 {
            let replica = rng.next() % copies;
            if !router.up[replica] {
                router.add(replica);
            } else if router.up_count > copies / 2 {
                router.fail(replica, &wheel, &mut lost);
                for task in &lost {
                    let task = router.start(task.request, task.user, &mut rng);
                    let end = tick + 100 + rng.next() % 1000;
                    wheel[end % WHEEL].push(task);
                }
            }
        }
        let user = if rng.next().is_multiple_of(5) {
            NONE
        } else {
            let id = rng.next();
            (id % (1 + rng.next() % users)) as u32
        };
        let task = router.start(tick as u32, user, &mut rng);
        let end = tick + 100 + rng.next() % 1000;
        wheel[end % WHEEL].push(task);
        busiest = busiest.max(router.loads[task.replica as usize]);
        checksum = (checksum * 31 + task.replica as u64) % 1000000007;
    }
    for served in &router.served {
        checksum = (checksum * 31 + *served as u64) % 1000000007;
    }
    println!(
        "request_router copies={copies} requests={requests} up={} kept={} moved={} retried={} busiest={busiest} checksum={checksum}",
        router.up_count, router.kept, router.moved, router.retried
    );
}
