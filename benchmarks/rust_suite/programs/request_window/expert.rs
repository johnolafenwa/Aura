//! Watches requests in a sliding window of time with fixed rings, sized for the most
//! requests the window can hold.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// 100 users with five requests a second in 2000 ms, and one more second of slack.
const RING: usize = 4096;

struct Ring<const N: usize> {
    items: [(i64, i64); N],
    start: usize,
    end: usize,
}

impl<const N: usize> Ring<N> {
    const NEW: Self = Self {
        items: [(0, 0); N],
        start: 0,
        end: 0,
    };

    fn get(&self, at: usize) -> (i64, i64) {
        self.items[at % N]
    }

    fn push(&mut self, item: (i64, i64)) {
        self.items[self.end % N] = item;
        self.end += 1;
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 179 };
    let mut requests = Box::new(Ring::<RING>::NEW);
    let mut slow = Box::new(Ring::<RING>::NEW);
    // The last five times of each user, oldest at `next`.
    let mut users = [([i64::MIN; 5], 0usize); 100];
    let mut total = 0;
    let mut time = 0;
    let mut refused = 0;
    let mut slowest = 0;
    let mut averages = 0;
    let mut middles = 0;
    for _ in 0..count {
        time += rng.next() % 5;
        let user = rng.next() % 100;
        let user = user * (rng.next() % 100) / 100;
        let took = rng.next() % 900;
        let (recent, next) = &mut users[user as usize];
        if recent[*next] >= time - 1000 {
            refused += 1;
            continue;
        }
        recent[*next] = time;
        *next = if *next == 4 { 0 } else { *next + 1 };
        while slow.end > slow.start && slow.get(slow.end - 1).1 <= took {
            slow.end -= 1;
        }
        slow.push((time, took));
        requests.push((time, took));
        total += took;
        while requests.get(requests.start).0 < time - 2000 {
            total -= requests.get(requests.start).1;
            requests.start += 1;
        }
        while slow.get(slow.start).0 < time - 2000 {
            slow.start += 1;
        }
        let length = requests.end - requests.start;
        slowest += slow.get(slow.start).1;
        averages += total / length as i64;
        middles += requests.get(requests.start + length / 2).1;
    }
    println!("request_window count={count} refused={refused} slowest={slowest} averages={averages} middles={middles}");
}
