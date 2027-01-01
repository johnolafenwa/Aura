//! Sends requests to the copies of a model that serve them. Requests of one user go
//! to the same copy, whose cache knows the conversation, unless it is too busy. Copies
//! fail and come back, and what they were doing then moves to other copies.
//!
//! Users find their copy on a hash ring, as consistent hashing with bounded loads
//! does. Other requests take the less busy of two random copies.
use std::collections::HashMap;

const SPOTS: usize = 100;
/// One more than the longest answer, in ticks.
const WHEEL: usize = 1200;
const TICKS_TO_CHANGE: usize = 2000;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

struct Spot {
    position: u64,
    replica: usize,
}

#[derive(Default)]
struct Replica {
    up: bool,
    /// The user of each request that runs here, by request number.
    active: HashMap<usize, String>,
    served: usize,
}

struct Finish {
    request: usize,
    replica: usize,
}

#[derive(Default)]
struct Router {
    replicas: Vec<Replica>,
    /// Where each copy sits on the ring, in order.
    ring: Vec<Spot>,
    up: usize,
    active: usize,
    /// Where each user was sent last.
    homes: HashMap<String, usize>,
    kept: usize,
    moved: usize,
    retried: usize,
}

impl Router {
    fn add(&mut self, replica: usize) {
        self.replicas[replica].up = true;
        self.up += 1;
        self.ring.extend((0..SPOTS).map(|spot| Spot {
            position: hash_text(&format!("replica-{replica}#{spot}")),
            replica,
        }));
        self.ring.sort_by_key(|spot| spot.position);
    }

    fn remove(&mut self, replica: usize) {
        self.replicas[replica].up = false;
        self.up -= 1;
        self.ring.retain(|spot| spot.replica != replica);
    }

    fn load(&self, replica: usize) -> usize {
        self.replicas[replica].active.len()
    }

    /// Chooses the copy for a request. An empty user name means any copy will do.
    fn choose(&self, user: &str, rng: &mut Rng) -> usize {
        if user.is_empty() {
            let first = self.random_up(rng);
            let second = self.random_up(rng);
            return if self.load(second) < self.load(first) {
                second
            } else {
                first
            };
        }
        // A copy may hold a quarter more than its fair part.
        let limit = (self.active + 1) * 5 / (self.up * 4) + 1;
        let position = hash_text(user);
        let start = self.ring.partition_point(|spot| spot.position < position);
        let (before, after) = self.ring.split_at(start);
        after
            .iter()
            .chain(before)
            .map(|spot| spot.replica)
            .find(|&replica| self.load(replica) < limit)
            .unwrap_or(self.ring[start % self.ring.len()].replica)
    }

    fn random_up(&self, rng: &mut Rng) -> usize {
        loop {
            let replica = rng.next() % self.replicas.len();
            if self.replicas[replica].up {
                return replica;
            }
        }
    }

    fn start(&mut self, request: usize, user: String, rng: &mut Rng) -> usize {
        let replica = self.choose(&user, rng);
        if !user.is_empty() {
            match self.homes.insert(user.clone(), replica) {
                Some(home) if home == replica => self.kept += 1,
                Some(_) => self.moved += 1,
                None => {}
            }
        }
        self.replicas[replica].active.insert(request, user);
        self.active += 1;
        replica
    }

    /// Does nothing when the copy failed in the meantime.
    fn finish(&mut self, finish: &Finish) {
        let replica = &mut self.replicas[finish.replica];
        if replica.active.remove(&finish.request).is_some() {
            replica.served += 1;
            self.active -= 1;
        }
    }

    /// Takes a copy down and gives back the requests it was working on.
    fn fail(&mut self, replica: usize) -> HashMap<usize, String> {
        self.remove(replica);
        let lost = std::mem::take(&mut self.replicas[replica].active);
        self.active -= lost.len();
        self.retried += lost.len();
        lost
    }
}

/// FNV-1a, with a last step that spreads names which differ only at the end.
fn hash_text(text: &str) -> u64 {
    let hash = text.bytes().fold(14695981039346656037, |hash: u64, byte| {
        (hash ^ byte as u64).wrapping_mul(1099511628211)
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
    let mut router = Router::default();
    for i in 0..copies {
        router.replicas.push(Replica::default());
        router.add(i);
    }
    let mut wheel: Vec<Vec<Finish>> = (0..WHEEL).map(|_| Vec::new()).collect();
    let mut checksum = 0;
    let mut busiest = 0;
    for tick in 0..requests {
        for finish in wheel[tick % WHEEL].drain(..) {
            router.finish(&finish);
        }
        if tick % TICKS_TO_CHANGE == TICKS_TO_CHANGE - 1 {
            let replica = rng.next() % copies;
            if !router.replicas[replica].up {
                router.add(replica);
            } else if router.up > copies / 2 {
                let mut lost: Vec<_> = router.fail(replica).into_iter().collect();
                lost.sort_by_key(|(request, _)| *request);
                for (request, user) in lost {
                    let replica = router.start(request, user, &mut rng);
                    let end = tick + 100 + rng.next() % 1000;
                    wheel[end % WHEEL].push(Finish { request, replica });
                }
            }
        }
        let user = if rng.next().is_multiple_of(5) {
            String::new()
        } else {
            let id = rng.next();
            format!("user-{}", id % (1 + rng.next() % users))
        };
        let replica = router.start(tick, user, &mut rng);
        let end = tick + 100 + rng.next() % 1000;
        wheel[end % WHEEL].push(Finish {
            request: tick,
            replica,
        });
        busiest = busiest.max(router.load(replica));
        checksum = (checksum * 31 + replica) % 1000000007;
    }
    for replica in &router.replicas {
        checksum = (checksum * 31 + replica.served) % 1000000007;
    }
    println!(
        "request_router copies={copies} requests={requests} up={} kept={} moved={} retried={} busiest={busiest} checksum={checksum}",
        router.up, router.kept, router.moved, router.retried
    );
}
