//! Plays Connect Four with Monte Carlo tree search and finds how much a longer search helps.
//!
//! A board is two 64-bit numbers, so a win shows after a few shifts. The numbers of all
//! children of a node lie together, and their values are computed four at a time.
use wide::f64x4;

const COLUMNS: usize = 7;
const ROWS: usize = 6;
const EXPLORE: f64 = 1.4;
/// Each column has six cells and one bit that stays empty.
const HEIGHT: usize = ROWS + 1;
const BOTTOM: u64 = {
    let mut bits = 0;
    let mut column = 0;
    while column < COLUMNS {
        bits |= 1 << (column * HEIGHT);
        column += 1;
    }
    bits
};
const CELLS: u64 = BOTTOM * ((1 << ROWS) - 1);
/// 2^64 / n, rounded up, to find remainders without a division.
const INVERSE: [u64; COLUMNS + 1] = {
    let mut table = [0; COLUMNS + 1];
    let mut n = 2;
    while n <= COLUMNS {
        table[n] = u64::MAX / n as u64 + 1;
        n += 1;
    }
    table
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }
}

impl Rng {
    /// One of the set bits, counted from the lowest.
    fn pick(&mut self, bits: u64) -> u64 {
        let count = bits.count_ones() as usize;
        // For one bit the inverse is 0, which gives the place 0.
        let part = INVERSE[count].wrapping_mul(self.next() as u64);
        let place = (u128::from(part) * count as u128) >> 64;
        let mut left = bits;
        for _ in 0..place as u64 {
            left &= left - 1;
        }
        left & left.wrapping_neg()
    }
}

#[derive(Clone, Copy)]
struct Board {
    /// The pieces of the player who moves next, and of both.
    own: u64,
    all: u64,
    player: u8,
    /// Whether the player who moved last has won.
    won: bool,
}

impl Board {
    fn new() -> Board {
        Board {
            own: 0,
            all: 0,
            player: 1,
            won: false,
        }
    }

    /// The cells where a piece can land, or none once the game is won.
    fn moves(&self) -> u64 {
        if self.won {
            0
        } else {
            (self.all + BOTTOM) & CELLS
        }
    }

    fn drop(&mut self, cell: u64) {
        let mine = self.own | cell;
        self.won = [1, HEIGHT - 1, HEIGHT, HEIGHT + 1].iter().any(|step| {
            let pairs = mine & (mine >> step);
            pairs & (pairs >> (2 * step)) != 0
        });
        self.own = self.all & !self.own;
        self.all |= cell;
        self.player = 3 - self.player;
    }
}

fn column_of(cell: u64) -> usize {
    cell.trailing_zeros() as usize / HEIGHT
}

/// The children of one node in the order they were added.
#[derive(Clone, Copy)]
struct Family {
    /// Empty places hold infinity, which makes their value 0.
    visits: [f64; 8],
    points: [f64; 8],
    /// The family of each child, or 0 if it has none yet.
    families: [u32; 8],
    cells: [u64; 8],
    untried: u64,
    count: u32,
    /// Visits to the node itself.
    total: u32,
}

impl Family {
    fn new(moves: u64, total: u32) -> Family {
        Family {
            visits: [f64::INFINITY; 8],
            points: [0.0; 8],
            families: [0; 8],
            cells: [0; 8],
            untried: moves,
            count: 0,
            total,
        }
    }

    /// The child with the best mix of a high score and few visits.
    fn best_child(&self, logs: &[f64]) -> usize {
        let spread = f64x4::splat(logs[self.total as usize]);
        let mut best = 0;
        let mut best_value = -1.0;
        for half in 0..2 {
            let part =
                |values: &[f64; 8]| f64x4::from([0, 1, 2, 3].map(|lane| values[half * 4 + lane]));
            let visits = part(&self.visits);
            let score = part(&self.points) / (visits + visits);
            let values = score + f64x4::splat(EXPLORE) * (spread / visits).sqrt();
            for (lane, value) in values.to_array().into_iter().enumerate() {
                if value > best_value {
                    best = half * 4 + lane;
                    best_value = value;
                }
            }
        }
        best
    }
}

struct Choice {
    column: usize,
    cell: u64,
    visits: u64,
    points: u64,
    nodes: usize,
    depth: usize,
}

struct Tree {
    families: Vec<Family>,
    /// The family and child of each step down.
    path: Vec<(u32, u32)>,
    /// The logarithm of each number of visits.
    logs: Vec<f64>,
}

impl Tree {
    fn search(&mut self, start: &Board, rounds: usize, rng: &mut Rng) -> Choice {
        self.families.clear();
        self.families.push(Family::new(start.moves(), 0));
        let mut nodes = 1;
        let mut deepest = 0;
        for _ in 0..rounds {
            let mut board = *start;
            self.path.clear();
            let mut at = 0;
            loop {
                let family = &mut self.families[at];
                let child;
                if family.untried != 0 {
                    let cell = rng.pick(family.untried);
                    family.untried ^= cell;
                    child = family.count as usize;
                    family.count += 1;
                    family.cells[child] = cell;
                    family.visits[child] = 0.0;
                    nodes += 1;
                    self.path.push((at as u32, child as u32));
                    board.drop(cell);
                    break;
                }
                child = family.best_child(&self.logs);
                self.path.push((at as u32, child as u32));
                board.drop(family.cells[child]);
                let below = family.families[child] as usize;
                if below != 0 {
                    at = below;
                    continue;
                }
                // The second visit to a child gives it a family, unless the game is over.
                let moves = board.moves();
                if moves == 0 {
                    break;
                }
                let total = family.visits[child] as u32;
                at = self.families.len();
                let last = self.path[self.path.len() - 1];
                self.families[last.0 as usize].families[child] = at as u32;
                self.families.push(Family::new(moves, total));
            }
            deepest = deepest.max(self.path.len());
            loop {
                let moves = board.moves();
                if moves == 0 {
                    break;
                }
                board.drop(rng.pick(moves));
            }
            // The player to move at the start chose the first step, the other the second.
            let mut points = match (board.won, board.player == start.player) {
                (false, _) => [1.0, 1.0],
                (true, false) => [2.0, 0.0],
                (true, true) => [0.0, 2.0],
            };
            for &(family, child) in &self.path {
                let family = &mut self.families[family as usize];
                family.total += 1;
                family.visits[child as usize] += 1.0;
                family.points[child as usize] += points[0];
                points.swap(0, 1);
            }
        }
        let root = &self.families[0];
        let mut best = 0;
        for child in 1..root.count as usize {
            if root.visits[child] > root.visits[best] {
                best = child;
            }
        }
        Choice {
            column: column_of(root.cells[best]),
            cell: root.cells[best],
            visits: root.visits[best] as u64,
            points: root.points[best] as u64,
            nodes,
            depth: deepest,
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (games, rounds) = (args[0], args[1]);
    let mut rng = Rng(409);
    let mut results = [0; 3];
    let (mut moves, mut nodes, mut deepest, mut checksum) = (0, 0, 0, 0u64);
    let mut tree = Tree {
        families: Vec::new(),
        path: Vec::new(),
        logs: (0..=rounds).map(|visits| (visits as f64).ln()).collect(),
    };
    for game in 0..games {
        let mut board = Board::new();
        // Four random moves make the games differ. They can't end a game.
        for _ in 0..4 {
            let column = rng.next() % COLUMNS;
            board.drop(board.moves() & (0x7f << (column * HEIGHT)));
        }
        let strong = 1 + (game % 2) as u8;
        while board.moves() != 0 {
            let budget = if board.player == strong {
                rounds
            } else {
                rounds / 4
            };
            let choice = tree.search(&board, budget, &mut rng);
            board.drop(choice.cell);
            moves += 1;
            nodes += choice.nodes;
            deepest = deepest.max(choice.depth);
            for value in [choice.column as u64, choice.visits, choice.points] {
                checksum = (checksum * 31 + value) % 1000000007;
            }
        }
        let winner = if board.won { 3 - board.player } else { 0 };
        results[if winner == strong {
            0
        } else if winner == 0 {
            1
        } else {
            2
        }] += 1;
    }
    println!(
        "tree_search games={games} rounds={rounds} long_wins={} draws={} short_wins={} moves={moves} nodes={nodes} deepest={deepest} checksum={checksum}",
        results[0], results[1], results[2]
    );
}
