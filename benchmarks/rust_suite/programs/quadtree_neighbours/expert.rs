// Counts nearby points and finds the nearest one with a quadtree.
// The tree is built all at once by dividing the list of points, so each node's
// points lie together. Queries run in tree order, which keeps the cache warm.
const LEAF: usize = 8;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
    id: u32,
}

#[derive(Clone, Copy)]
struct Node {
    x: f64,
    y: f64,
    half: f64,
    /// The first of four children, or 0 for a leaf.
    children: u32,
    start: u32,
    end: u32,
}

impl Node {
    fn distance_squared(&self, x: f64, y: f64) -> f64 {
        let dx = ((x - self.x).abs() - self.half).max(0.0);
        let dy = ((y - self.y).abs() - self.half).max(0.0);
        dx * dx + dy * dy
    }
}

/// Moves the points that pass `test` to the front, and returns their number.
fn divide(points: &mut [Point], test: impl Fn(&Point) -> bool) -> usize {
    let mut kept = 0;
    for i in 0..points.len() {
        let point = points[i];
        points[i] = points[kept];
        points[kept] = point;
        kept += test(&point) as usize;
    }
    kept
}

fn build(nodes: &mut Vec<Node>, at: usize, points: &mut [Point]) {
    let Node {
        x,
        y,
        half,
        start,
        end,
        ..
    } = nodes[at];
    if points.len() <= LEAF || half <= 0.000001 {
        return;
    }
    let rows = divide(points, |point| point.y < y);
    let (low, high) = points.split_at_mut(rows);
    let low_columns = divide(low, |point| point.x < x);
    let high_columns = divide(high, |point| point.x < x);
    let edges = [
        start,
        start + low_columns as u32,
        start + rows as u32,
        start + (rows + high_columns) as u32,
        end,
    ];
    let children = nodes.len();
    nodes[at].children = children as u32;
    let half = half / 2.0;
    for i in 0..4 {
        nodes.push(Node {
            x: if i % 2 == 0 { x - half } else { x + half },
            y: if i < 2 { y - half } else { y + half },
            half,
            children: 0,
            start: edges[i],
            end: edges[i + 1],
        });
    }
    let (first, second) = low.split_at_mut(low_columns);
    let (third, fourth) = high.split_at_mut(high_columns);
    for (i, part) in [first, second, third, fourth].into_iter().enumerate() {
        build(nodes, children + i, part);
    }
}

struct Tree {
    nodes: Vec<Node>,
    points: Vec<Point>,
}

impl Tree {
    fn new(mut points: Vec<Point>) -> Tree {
        let end = points.len() as u32;
        let mut nodes = vec![Node {
            x: 0.5,
            y: 0.5,
            half: 0.5,
            children: 0,
            start: 0,
            end,
        }];
        build(&mut nodes, 0, &mut points);
        Tree { nodes, points }
    }

    fn leaf(&self, node: &Node) -> &[Point] {
        &self.points[node.start as usize..node.end as usize]
    }

    fn count_within(&self, at: usize, center: Point, limit: f64) -> i64 {
        let node = &self.nodes[at];
        if node.children == 0 {
            return self
                .leaf(node)
                .iter()
                .map(|&point| (squared(point, center) <= limit) as i64)
                .sum();
        }
        let first = node.children as usize;
        let mut count = 0;
        for child in first..first + 4 {
            if self.nodes[child].distance_squared(center.x, center.y) <= limit {
                count += self.count_within(child, center, limit);
            }
        }
        count
    }

    fn nearest(&self, at: usize, center: Point, mut closest: f64) -> f64 {
        let node = &self.nodes[at];
        if node.children == 0 {
            for &point in self.leaf(node) {
                let distance = squared(point, center);
                if distance < closest && point.id != center.id {
                    closest = distance;
                }
            }
            return closest;
        }
        let first = (center.y >= node.y) as usize * 2 + (center.x >= node.x) as usize;
        for i in 0..4 {
            // The center's own child, then its neighbours, then the far corner.
            let child = node.children as usize + (first ^ i);
            if self.nodes[child].distance_squared(center.x, center.y) < closest {
                closest = self.nearest(child, center, closest);
            }
        }
        closest
    }
}

fn squared(a: Point, b: Point) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx * dx + dy * dy
}

fn main() {
    let count: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 53 };
    let points = (0..count)
        .map(|id| {
            let x = rng.unit();
            Point {
                x,
                y: rng.unit(),
                id,
            }
        })
        .collect();
    let tree = Tree::new(points);
    let limit = 10.0 / (std::f64::consts::PI * count as f64);
    let mut within = 0;
    let mut nearest = vec![0.0; count.div_ceil(4) as usize];
    for &point in tree.points.iter().filter(|point| point.id % 4 == 0) {
        within += tree.count_within(0, point, limit);
        nearest[point.id as usize / 4] = tree.nearest(0, point, 8.0).sqrt();
    }
    // Added in the order of the points, so that rounding is the same.
    let mut total = 0.0;
    for distance in nearest {
        total += distance;
    }
    println!(
        "quadtree_neighbours points={count} nodes={} within={within} nearest={total:.3}",
        tree.nodes.len()
    );
}
