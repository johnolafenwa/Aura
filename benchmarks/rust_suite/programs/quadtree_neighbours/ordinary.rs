// Counts nearby points and finds the nearest one with a quadtree.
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
    id: i64,
    x: f64,
    y: f64,
}

struct Node {
    x: f64,
    y: f64,
    half: f64,
    points: Vec<Point>,
    children: Vec<Node>,
}

impl Node {
    fn leaf(x: f64, y: f64, half: f64) -> Node {
        Node {
            x,
            y,
            half,
            points: Vec::new(),
            children: Vec::new(),
        }
    }

    fn child_for(&self, point: Point) -> usize {
        let column = if point.x >= self.x { 1 } else { 0 };
        let row = if point.y >= self.y { 1 } else { 0 };
        row * 2 + column
    }

    fn insert(&mut self, point: Point) {
        if !self.children.is_empty() {
            let child = self.child_for(point);
            self.children[child].insert(point);
            return;
        }
        self.points.push(point);
        if self.points.len() > LEAF && self.half > 0.000001 {
            self.split();
        }
    }

    fn split(&mut self) {
        let half = self.half / 2.0;
        self.children
            .push(Node::leaf(self.x - half, self.y - half, half));
        self.children
            .push(Node::leaf(self.x + half, self.y - half, half));
        self.children
            .push(Node::leaf(self.x - half, self.y + half, half));
        self.children
            .push(Node::leaf(self.x + half, self.y + half, half));
        for point in std::mem::take(&mut self.points) {
            let child = self.child_for(point);
            self.children[child].insert(point);
        }
    }

    fn distance_squared(&self, point: Point) -> f64 {
        let dx = ((point.x - self.x).abs() - self.half).max(0.0);
        let dy = ((point.y - self.y).abs() - self.half).max(0.0);
        dx * dx + dy * dy
    }

    fn count_within(&self, center: Point, limit: f64) -> i64 {
        if self.distance_squared(center) > limit {
            return 0;
        }
        let mut count = 0;
        for &point in &self.points {
            if squared(point, center) <= limit {
                count += 1;
            }
        }
        for child in &self.children {
            count += child.count_within(center, limit);
        }
        count
    }

    fn nearest(&self, center: Point, best: f64) -> f64 {
        if self.distance_squared(center) >= best {
            return best;
        }
        let mut closest = best;
        for &point in &self.points {
            if point.id != center.id {
                closest = closest.min(squared(point, center));
            }
        }
        if !self.children.is_empty() {
            let first = self.child_for(center);
            closest = self.children[first].nearest(center, closest);
            for i in 0..4 {
                if i != first {
                    closest = self.children[i].nearest(center, closest);
                }
            }
        }
        closest
    }

    fn nodes(&self) -> i64 {
        1 + self.children.iter().map(Node::nodes).sum::<i64>()
    }
}

fn squared(a: Point, b: Point) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx * dx + dy * dy
}

fn main() {
    let count: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 53 };
    let mut points = Vec::new();
    for id in 0..count {
        let x = rng.unit();
        let y = rng.unit();
        points.push(Point { id, x, y });
    }
    let mut tree = Node::leaf(0.5, 0.5, 0.5);
    for &point in &points {
        tree.insert(point);
    }
    let limit = 10.0 / (std::f64::consts::PI * count as f64);
    let mut within = 0;
    let mut total = 0.0;
    for &point in points.iter().step_by(4) {
        within += tree.count_within(point, limit);
        total += tree.nearest(point, 8.0).sqrt();
    }
    println!(
        "quadtree_neighbours points={count} nodes={} within={within} nearest={total:.3}",
        tree.nodes()
    );
}
