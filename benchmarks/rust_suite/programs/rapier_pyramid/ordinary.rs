//! Drops a pyramid of boxes a small way and lets it settle, with the same solver as
//! the Aura version: a grid finds the pairs, each pair has up to two contact points,
//! and each step takes four small ones with soft contacts. The expert version is Rapier.
use std::collections::HashMap;

const GAP: f32 = 0.02;
const FRICTION: f32 = 0.6;
const GRAVITY: f32 = -9.81;
const SUBSTEPS: usize = 4;
const STEP: f32 = 1.0 / 60.0 / 4.0;
/// Contacts this far apart already count, so that boxes slow down before they meet.
const MARGIN: f32 = 0.02;
/// The most speed that pushing an overlap out may add.
const PUSH_SPEED: f32 = 3.0;
/// The width of a grid cell. Boxes that touch are in the same cell or in the next one.
const CELL: f32 = 1.5;

#[derive(Clone, Copy)]
struct Vector {
    x: f32,
    y: f32,
}

impl Vector {
    fn new(x: f32, y: f32) -> Self {
        Vector { x, y }
    }
    fn plus(self, other: Vector) -> Vector {
        Vector::new(self.x + other.x, self.y + other.y)
    }
    fn minus(self, other: Vector) -> Vector {
        Vector::new(self.x - other.x, self.y - other.y)
    }
    fn times(self, factor: f32) -> Vector {
        Vector::new(self.x * factor, self.y * factor)
    }
    fn dot(self, other: Vector) -> f32 {
        self.x * other.x + self.y * other.y
    }
    fn cross(self, other: Vector) -> f32 {
        self.x * other.y - self.y * other.x
    }
    /// Turned a quarter to the left.
    fn left(self) -> Vector {
        Vector::new(-self.y, self.x)
    }
}

/// A box. Its rotation is kept as a cosine and a sine. The ground has no inverse mass.
#[derive(Clone, Copy)]
struct Body {
    position: Vector,
    axis: Vector,
    velocity: Vector,
    spin: f32,
    half: Vector,
    inverse_mass: f32,
    inverse_inertia: f32,
}

impl Body {
    /// One unit wide, high and heavy. A square's inertia is a sixth of its mass.
    fn new(x: f32, y: f32) -> Self {
        Body {
            position: Vector::new(x, y),
            axis: Vector::new(1.0, 0.0),
            velocity: Vector::new(0.0, 0.0),
            spin: 0.0,
            half: Vector::new(0.5, 0.5),
            inverse_mass: 1.0,
            inverse_inertia: 6.0,
        }
    }

    fn out(&self, local: Vector) -> Vector {
        self.axis
            .times(local.x)
            .plus(self.axis.left().times(local.y))
    }

    /// How far a point of the box has moved since the box was at `start`.
    fn moved(&self, start: &Body, arm: Vector) -> Vector {
        let cosine = start.axis.dot(self.axis);
        let sine = start.axis.cross(self.axis);
        let turned = arm.times(cosine).plus(arm.left().times(sine));
        self.position.plus(turned).minus(start.position.plus(arm))
    }
}

#[derive(Clone, Copy)]
struct Point {
    arm_a: Vector,
    arm_b: Vector,
    gap: f32,
    feature: i64,
    normal_mass: f32,
    tangent_mass: f32,
    normal_impulse: f32,
    tangent_impulse: f32,
}

struct Contact {
    a: usize,
    b: usize,
    normal: Vector,
    points: Vec<Point>,
}

/// How a soft contact turns overlap into speed.
struct Softness {
    push: f32,
    mass: f32,
    impulse: f32,
}

fn softness(frequency: f32) -> Softness {
    let omega = 2.0 * std::f32::consts::PI * frequency;
    let a = 2.0 * 10.0 + STEP * omega;
    let b = STEP * omega * a;
    let c = 1.0 / (1.0 + b);
    Softness {
        push: omega / a,
        mass: b * c,
        impulse: c,
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    position: Vector,
    feature: i64,
}

/// The part of the edge that lies on the inner side of a line.
fn clip(edge: [Candidate; 2], normal: Vector, limit: f32, feature: i64) -> [Candidate; 2] {
    let [first, second] = edge;
    let one = first.position.dot(normal) - limit;
    let two = second.position.dot(normal) - limit;
    if one > 0.0 && two <= 0.0 {
        let along = second
            .position
            .minus(first.position)
            .times(one / (one - two));
        return [
            Candidate {
                position: first.position.plus(along),
                feature,
            },
            second,
        ];
    }
    if two > 0.0 && one <= 0.0 {
        let along = first
            .position
            .minus(second.position)
            .times(two / (two - one));
        return [
            first,
            Candidate {
                position: second.position.plus(along),
                feature,
            },
        ];
    }
    edge
}

/// The face of the box that looks most against `normal`.
fn facing_edge(body: &Body, normal: Vector) -> [Candidate; 2] {
    let along = normal.dot(body.axis);
    let up = normal.dot(body.axis.left());
    let half = body.half;
    let (face, first, second) = if along.abs() > up.abs() {
        let (side, face) = if along > 0.0 {
            (-half.x, 0)
        } else {
            (half.x, 1)
        };
        (face, Vector::new(side, -half.y), Vector::new(side, half.y))
    } else {
        let (side, face) = if up > 0.0 { (-half.y, 2) } else { (half.y, 3) };
        (face, Vector::new(-half.x, side), Vector::new(half.x, side))
    };
    [
        Candidate {
            position: body.position.plus(body.out(first)),
            feature: face * 4,
        },
        Candidate {
            position: body.position.plus(body.out(second)),
            feature: face * 4 + 1,
        },
    ]
}

/// The gap between two boxes along the sides of the first, and the side it is widest at.
fn widest_gap(a: &Body, b: &Body) -> (f32, Vector) {
    let offset = b.position.minus(a.position);
    let up = a.axis.left();
    let b_up = b.axis.left();
    let along_x = offset.dot(a.axis);
    let along_y = offset.dot(up);
    let reach_x = b.axis.dot(a.axis).abs() * b.half.x + b_up.dot(a.axis).abs() * b.half.y;
    let reach_y = b.axis.dot(up).abs() * b.half.x + b_up.dot(up).abs() * b.half.y;
    let gap_x = along_x.abs() - a.half.x - reach_x;
    let gap_y = along_y.abs() - a.half.y - reach_y;
    if gap_x > gap_y {
        (
            gap_x,
            if along_x > 0.0 {
                a.axis
            } else {
                a.axis.times(-1.0)
            },
        )
    } else {
        (gap_y, if along_y > 0.0 { up } else { up.times(-1.0) })
    }
}

fn effective_mass(a: &Body, b: &Body, arm_a: Vector, arm_b: Vector, normal: Vector) -> f32 {
    let turn_a = arm_a.cross(normal);
    let turn_b = arm_b.cross(normal);
    1.0 / (a.inverse_mass
        + b.inverse_mass
        + a.inverse_inertia * turn_a * turn_a
        + b.inverse_inertia * turn_b * turn_b)
}

/// The contact between two boxes, or nothing when they are too far apart.
fn collide(bodies: &[Body], a: usize, b: usize) -> Option<Contact> {
    let (box_a, box_b) = (&bodies[a], &bodies[b]);
    let (gap_a, normal_a) = widest_gap(box_a, box_b);
    if gap_a > MARGIN {
        return None;
    }
    let (gap_b, normal_b) = widest_gap(box_b, box_a);
    if gap_b > MARGIN {
        return None;
    }
    // Prefer the first box's side, so that nearly equal gaps do not alternate.
    let flipped = gap_b > gap_a + 0.0005;
    let (base, other, normal) = if flipped {
        (box_b, box_a, normal_b)
    } else {
        (box_a, box_b, normal_a)
    };
    let side = normal.left();
    let on_x = normal.dot(base.axis).abs() > 0.5;
    let (width, depth) = if on_x {
        (base.half.y, base.half.x)
    } else {
        (base.half.x, base.half.y)
    };
    let middle = base.position.dot(side);
    let mut edge = facing_edge(other, normal);
    edge = clip(edge, side, middle + width, 2);
    edge = clip(edge, side.times(-1.0), width - middle, 3);
    let surface = base.position.dot(normal) + depth;
    let outward = if flipped { normal.times(-1.0) } else { normal };
    let mut points = Vec::new();
    for candidate in edge {
        let gap = candidate.position.dot(normal) - surface;
        if gap <= MARGIN {
            let place = candidate.position.minus(normal.times(gap * 0.5));
            let arm_a = place.minus(box_a.position);
            let arm_b = place.minus(box_b.position);
            points.push(Point {
                arm_a,
                arm_b,
                gap,
                feature: candidate.feature + if flipped { 32 } else { 0 },
                normal_mass: effective_mass(box_a, box_b, arm_a, arm_b, outward),
                tangent_mass: effective_mass(box_a, box_b, arm_a, arm_b, outward.left()),
                normal_impulse: 0.0,
                tangent_impulse: 0.0,
            });
        }
    }
    if points.is_empty() {
        return None;
    }
    Some(Contact {
        a,
        b,
        normal: outward,
        points,
    })
}

/// Pairs of boxes that share a cell of the grid or are in cells next to each other.
/// The ground is so wide that every box low enough is paired with it.
fn nearby_pairs(bodies: &[Body]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut left = bodies[1].position.x;
    let mut right = left;
    let mut top: f32 = 0.0;
    for body in &bodies[1..] {
        left = left.min(body.position.x);
        right = right.max(body.position.x);
        top = top.max(body.position.y);
    }
    let columns = ((right - left) / CELL) as usize + 3;
    let rows = (top / CELL) as usize + 3;
    let mut first: Vec<Option<usize>> = vec![None; columns * rows];
    let mut next: Vec<Option<usize>> = vec![None; bodies.len()];
    for (i, body) in bodies.iter().enumerate().skip(1) {
        if body.position.y < 1.0 {
            pairs.push((0, i));
        }
        let column = ((body.position.x - left) / CELL) as usize + 1;
        let row = (body.position.y.max(0.0) / CELL) as usize + 1;
        for y in row - 1..row + 2 {
            for x in column - 1..column + 2 {
                let mut other = first[y * columns + x];
                while let Some(at) = other {
                    let offset = bodies[at].position.minus(body.position);
                    if offset.dot(offset) < 2.1 {
                        pairs.push((at, i));
                    }
                    other = next[at];
                }
            }
        }
        next[i] = first[row * columns + column];
        first[row * columns + column] = Some(i);
    }
    pairs
}

/// Finds this step's contacts, and starts each from its impulse in the last step.
fn find_contacts(bodies: &[Body], old: &[Contact]) -> Vec<Contact> {
    let known: HashMap<(usize, usize), &Contact> = old
        .iter()
        .map(|contact| ((contact.a, contact.b), contact))
        .collect();
    let mut contacts = Vec::new();
    for (a, b) in nearby_pairs(bodies) {
        let Some(mut contact) = collide(bodies, a, b) else {
            continue;
        };
        if let Some(earlier) = known.get(&(a, b)) {
            for point in &mut contact.points {
                for before in &earlier.points {
                    if before.feature == point.feature {
                        point.normal_impulse = before.normal_impulse;
                        point.tangent_impulse = before.tangent_impulse;
                    }
                }
            }
        }
        contacts.push(contact);
    }
    contacts
}

/// Gives an impulse to the second box and the opposite one to the first.
fn push(bodies: &mut [Body], a: usize, b: usize, point: &Point, impulse: Vector) {
    let body = &mut bodies[a];
    body.velocity = body.velocity.minus(impulse.times(body.inverse_mass));
    body.spin -= body.inverse_inertia * point.arm_a.cross(impulse);
    let body = &mut bodies[b];
    body.velocity = body.velocity.plus(impulse.times(body.inverse_mass));
    body.spin += body.inverse_inertia * point.arm_b.cross(impulse);
}

/// How fast the second box moves away from the first at a contact point.
fn closing(bodies: &[Body], a: usize, b: usize, point: &Point) -> Vector {
    let (a, b) = (&bodies[a], &bodies[b]);
    let at_a = a.velocity.plus(point.arm_a.left().times(a.spin));
    let at_b = b.velocity.plus(point.arm_b.left().times(b.spin));
    at_b.minus(at_a)
}

fn warm_start(bodies: &mut [Body], contacts: &[Contact]) {
    for contact in contacts {
        for point in &contact.points {
            let along = contact.normal.times(point.normal_impulse);
            let impulse = along.plus(contact.normal.left().times(point.tangent_impulse));
            push(bodies, contact.a, contact.b, point, impulse);
        }
    }
}

/// Solves every contact once. With `soft`, overlap is pushed out like a spring; without,
/// the speed that pushing added is taken away again, and friction acts.
fn solve(bodies: &mut [Body], starts: &[Body], contacts: &mut [Contact], soft: bool) {
    let between_boxes = softness(30.0);
    let on_ground = softness(60.0);
    for contact in contacts {
        let (a, b, normal) = (contact.a, contact.b, contact.normal);
        for point in &mut contact.points {
            // The gap now, from how the boxes moved since the contact was found.
            let moved_b = bodies[b].moved(&starts[b], point.arm_b);
            let moved_a = bodies[a].moved(&starts[a], point.arm_a);
            let gap = point.gap + moved_b.minus(moved_a).dot(normal);
            let (mut bias, mut mass, mut give) = (0.0, 1.0, 0.0);
            if gap > 0.0 {
                bias = gap / STEP;
            } else if soft {
                let spring = if a == 0 { &on_ground } else { &between_boxes };
                bias = (spring.push * gap).max(-PUSH_SPEED);
                mass = spring.mass;
                give = spring.impulse;
            }
            let speed = closing(bodies, a, b, point).dot(normal);
            let change = -point.normal_mass * mass * (speed + bias) - give * point.normal_impulse;
            let total = (point.normal_impulse + change).max(0.0);
            let added = total - point.normal_impulse;
            point.normal_impulse = total;
            push(bodies, a, b, point, normal.times(added));
        }
        if soft {
            continue;
        }
        let tangent = normal.left();
        for point in &mut contact.points {
            let speed = closing(bodies, a, b, point).dot(tangent);
            let most = FRICTION * point.normal_impulse;
            let wanted = point.tangent_impulse - point.tangent_mass * speed;
            let total = wanted.min(most).max(-most);
            let added = total - point.tangent_impulse;
            point.tangent_impulse = total;
            push(bodies, a, b, point, tangent.times(added));
        }
    }
}

fn fall(bodies: &mut [Body]) {
    for body in bodies {
        if body.inverse_mass > 0.0 {
            body.velocity.y += GRAVITY * STEP;
        }
    }
}

fn advance(bodies: &mut [Body]) {
    for body in bodies {
        body.position = body.position.plus(body.velocity.times(STEP));
        let turned = body.axis.plus(body.axis.left().times(body.spin * STEP));
        body.axis = turned.times(1.0 / turned.dot(turned).sqrt());
    }
}

struct World {
    bodies: Vec<Body>,
    contacts: Vec<Contact>,
}

impl World {
    fn step(&mut self) {
        self.contacts = find_contacts(&self.bodies, &self.contacts);
        let starts = self.bodies.clone();
        for _ in 0..SUBSTEPS {
            fall(&mut self.bodies);
            warm_start(&mut self.bodies, &self.contacts);
            solve(&mut self.bodies, &starts, &mut self.contacts, true);
            advance(&mut self.bodies);
            solve(&mut self.bodies, &starts, &mut self.contacts, false);
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|text| text.parse().unwrap())
        .collect();
    let (base, steps) = (args[0], args[1]);

    let mut ground = Body::new(0.0, -1.0);
    ground.half = Vector::new(base as f32 + 10.0, 1.0);
    ground.inverse_mass = 0.0;
    ground.inverse_inertia = 0.0;
    let mut world = World {
        bodies: vec![ground],
        contacts: Vec::new(),
    };
    let mut targets = vec![ground.position];
    for row in 0..base {
        for column in 0..base - row {
            let x = (column as f32 - (base - row) as f32 / 2.0) * 1.1;
            let y = 0.5 + row as f32;
            world.bodies.push(Body::new(x, y + GAP * (row + 1) as f32));
            targets.push(Vector::new(x, y));
        }
    }

    for _ in 0..steps {
        world.step();
    }

    let mut settled = 0;
    let mut height = 0.0;
    for (body, target) in world.bodies.iter().zip(&targets).skip(1) {
        let offset = body.position.minus(*target);
        if offset.x.abs() < 0.1 && offset.y.abs() < 0.1 {
            settled += 1;
        }
        height += body.position.y;
    }
    let boxes = targets.len() - 1;
    let mean = height / boxes as f32;
    println!("rapier_pyramid boxes={boxes} steps={steps} settled={settled} mean_height={mean:.1}");
    eprintln!("mean height {mean}");
}
