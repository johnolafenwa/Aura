//! Plays Connect Four with Monte Carlo tree search and finds how much a longer search helps.
//!
//! Each move grows a tree from the board. A round walks down the tree to the most
//! promising move, adds one new board, plays from there at random to the end and
//! counts the result on the way back up. One player gets four times the rounds of the other.

const COLUMNS: usize = 7;
const ROWS: usize = 6;
const EXPLORE: f64 = 1.4;
const DIRECTIONS: [(isize, isize); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }
}

#[derive(Clone)]
struct Board {
    /// 0 for empty, or the player, row by row from the bottom.
    cells: [[u8; COLUMNS]; ROWS],
    heights: [usize; COLUMNS],
    /// Who moves next, 1 or 2.
    player: u8,
    /// 0 while there is none.
    winner: u8,
}

impl Board {
    fn new() -> Board {
        Board {
            cells: [[0; COLUMNS]; ROWS],
            heights: [0; COLUMNS],
            player: 1,
            winner: 0,
        }
    }

    /// The columns with room, or none once the game is won.
    fn moves(&self) -> Vec<usize> {
        if self.winner != 0 {
            return Vec::new();
        }
        (0..COLUMNS)
            .filter(|&column| self.heights[column] < ROWS)
            .collect()
    }

    /// How many of the player's pieces are in line from a cell, without that cell.
    fn run(&self, row: usize, column: usize, up: isize, right: isize) -> usize {
        let mut count = 0;
        let mut r = row as isize + up;
        let mut c = column as isize + right;
        while (0..ROWS as isize).contains(&r) && (0..COLUMNS as isize).contains(&c) {
            if self.cells[r as usize][c as usize] != self.player {
                break;
            }
            count += 1;
            r += up;
            c += right;
        }
        count
    }

    fn drop(&mut self, column: usize) {
        let row = self.heights[column];
        self.cells[row][column] = self.player;
        self.heights[column] += 1;
        for (up, right) in DIRECTIONS {
            if self.run(row, column, up, right) + self.run(row, column, -up, -right) >= 3 {
                self.winner = self.player;
            }
        }
        self.player = 3 - self.player;
    }
}

struct Node {
    /// The column that led here and the player who chose it.
    column: usize,
    player: u8,
    parent: Option<usize>,
    children: Vec<usize>,
    untried: Vec<usize>,
    visits: u64,
    /// 2 for each win of that player and 1 for each draw.
    points: u64,
}

impl Node {
    fn new(board: &Board, column: usize, parent: Option<usize>) -> Node {
        Node {
            column,
            player: 3 - board.player,
            parent,
            children: Vec::new(),
            untried: board.moves(),
            visits: 0,
            points: 0,
        }
    }
}

/// The child with the best mix of a high score and few visits.
fn best_child(nodes: &[Node], at: usize) -> usize {
    let spread = (nodes[at].visits as f64).ln();
    let mut best = 0;
    let mut best_value = -1.0;
    for &child in &nodes[at].children {
        let visits = nodes[child].visits as f64;
        let score = nodes[child].points as f64 / (2.0 * visits);
        let value = score + EXPLORE * (spread / visits).sqrt();
        if value > best_value {
            best = child;
            best_value = value;
        }
    }
    best
}

/// Plays to the end at random.
fn play_out(board: &mut Board, rng: &mut Rng) {
    let mut moves = board.moves();
    while !moves.is_empty() {
        board.drop(moves[rng.next() % moves.len()]);
        moves = board.moves();
    }
}

struct Choice {
    column: usize,
    visits: u64,
    points: u64,
    nodes: usize,
    depth: usize,
}

fn search(start: &Board, rounds: usize, rng: &mut Rng) -> Choice {
    let mut nodes = vec![Node::new(start, 0, None)];
    let mut deepest = 0;
    for _ in 0..rounds {
        let mut board = start.clone();
        let mut at = 0;
        let mut depth = 0;
        while nodes[at].untried.is_empty() && !nodes[at].children.is_empty() {
            at = best_child(&nodes, at);
            board.drop(nodes[at].column);
            depth += 1;
        }
        if !nodes[at].untried.is_empty() {
            let pick = rng.next() % nodes[at].untried.len();
            let column = nodes[at].untried.remove(pick);
            board.drop(column);
            let child = nodes.len();
            nodes.push(Node::new(&board, column, Some(at)));
            nodes[at].children.push(child);
            at = child;
            depth += 1;
        }
        deepest = deepest.max(depth);
        play_out(&mut board, rng);
        let mut next = Some(at);
        while let Some(at) = next {
            let node = &mut nodes[at];
            node.visits += 1;
            if board.winner == node.player {
                node.points += 2;
            } else if board.winner == 0 {
                node.points += 1;
            }
            next = node.parent;
        }
    }
    let mut best = nodes[0].children[0];
    for &child in &nodes[0].children {
        if nodes[child].visits > nodes[best].visits {
            best = child;
        }
    }
    Choice {
        column: nodes[best].column,
        visits: nodes[best].visits,
        points: nodes[best].points,
        nodes: nodes.len(),
        depth: deepest,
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
    for game in 0..games {
        let mut board = Board::new();
        // Four random moves make the games differ. They can't end a game.
        for _ in 0..4 {
            board.drop(rng.next() % COLUMNS);
        }
        let strong = 1 + (game % 2) as u8;
        while !board.moves().is_empty() {
            let budget = if board.player == strong {
                rounds
            } else {
                rounds / 4
            };
            let choice = search(&board, budget, &mut rng);
            board.drop(choice.column);
            moves += 1;
            nodes += choice.nodes;
            deepest = deepest.max(choice.depth);
            for value in [choice.column as u64, choice.visits, choice.points] {
                checksum = (checksum * 31 + value) % 1000000007;
            }
        }
        let winner = board.winner;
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
