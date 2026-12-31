//! Keeps players in order of their scores in sorted blocks of at most 512, with a tree of
//! counts over the blocks' sizes.
const MOST: usize = 512;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Blocks {
    /// The first score that a block may hold, and the block. The first is below every score.
    lowest: Vec<i64>,
    blocks: Vec<Vec<i64>>,
    /// A Fenwick tree over the sizes of the blocks.
    counts: Vec<usize>,
    size: usize,
}

impl Blocks {
    fn new() -> Self {
        let blocks = vec![Vec::with_capacity(MOST)];
        Self {
            lowest: vec![-1],
            blocks,
            counts: vec![0, 0],
            size: 0,
        }
    }

    fn change(&mut self, block: usize, by: isize) {
        let mut at = block + 1;
        while at < self.counts.len() {
            self.counts[at] = self.counts[at].wrapping_add_signed(by);
            at += at & at.wrapping_neg();
        }
        self.size = self.size.wrapping_add_signed(by);
    }

    fn count_again(&mut self) {
        self.counts = vec![0; self.blocks.len() + 1];
        for at in 1..self.counts.len() {
            self.counts[at] += self.blocks[at - 1].len();
            let up = at + (at & at.wrapping_neg());
            if up < self.counts.len() {
                self.counts[up] += self.counts[at];
            }
        }
    }

    fn block_of(&self, score: i64) -> usize {
        self.lowest.partition_point(|&lowest| lowest <= score) - 1
    }

    fn insert(&mut self, score: i64) {
        let at = self.block_of(score);
        let block = &mut self.blocks[at];
        let place = block.partition_point(|&other| other < score);
        block.insert(place, score);
        self.change(at, 1);
        if self.blocks[at].len() == MOST {
            let mut upper = Vec::with_capacity(MOST);
            upper.extend(self.blocks[at].drain(MOST / 2..));
            self.lowest.insert(at + 1, upper[0]);
            self.blocks.insert(at + 1, upper);
            self.count_again();
        }
    }

    fn remove(&mut self, score: i64) {
        let at = self.block_of(score);
        if let Ok(place) = self.blocks[at].binary_search(&score) {
            self.blocks[at].remove(place);
            self.change(at, -1);
        }
    }

    fn score_at(&self, mut place: usize) -> i64 {
        let mut at = 0;
        let mut step = self.counts.len().next_power_of_two() / 2;
        while step > 0 {
            if at + step < self.counts.len() && self.counts[at + step] <= place {
                at += step;
                place -= self.counts[at];
            }
            step /= 2;
        }
        self.blocks[at][place]
    }
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 233 };
    let mut players = Blocks::new();
    let mut scores: Vec<i64> = Vec::with_capacity(count as usize);
    let mut checksum = 0;
    for step in 0..count {
        let score = rng.next() % 1000000 * 1000000 + step;
        // The treap's random priorities are not needed here.
        rng.next();
        players.insert(score);
        scores.push(score);
        if step % 3 == 2 {
            players.remove(scores[rng.next() as usize % scores.len()]);
        }
        let place = rng.next() as usize % players.size;
        checksum = (checksum * 31 + players.score_at(place) % 1000000) % 1000000007;
    }
    println!(
        "score_tree count={count} left={} best={} checksum={checksum}",
        players.size,
        players.score_at(players.size - 1) % 1000000
    );
}
