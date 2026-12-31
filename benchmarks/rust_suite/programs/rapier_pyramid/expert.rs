// Drops a pyramid of boxes a small way and lets it settle, with Rapier set up for it:
// no search for fast bodies passing through walls, and room for every box up front.
use rapier2d::prelude::*;

const GAP: f32 = 0.02;

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|text| text.parse().unwrap())
        .collect();
    let (base, steps) = (args[0], args[1]);

    let count = base * (base + 1) / 2 + 1;
    let mut world = PhysicsWorld::new();
    world.integration_parameters.max_ccd_substeps = 0;
    world.bodies = RigidBodySet::with_capacity(count);
    world.colliders = ColliderSet::with_capacity(count);
    world.insert(
        RigidBodyBuilder::fixed().translation(Vector::new(0.0, -1.0)),
        ColliderBuilder::cuboid(base as f32 + 10.0, 1.0),
    );
    let mut boxes = Vec::with_capacity(count);
    for row in 0..base {
        for column in 0..base - row {
            let x = (column as f32 - (base - row) as f32 / 2.0) * 1.1;
            let y = 0.5 + row as f32;
            let body = RigidBodyBuilder::dynamic()
                .translation(Vector::new(x, y + GAP * (row + 1) as f32))
                // The program measures the solver, not how soon boxes go to sleep.
                .can_sleep(false);
            let (handle, _) = world.insert(body, ColliderBuilder::cuboid(0.5, 0.5).friction(0.6));
            boxes.push((handle, x, y));
        }
    }

    for _ in 0..steps {
        world.step();
    }

    let mut settled = 0;
    let mut height = 0.0;
    for &(handle, x, y) in &boxes {
        let position = world.bodies[handle].translation();
        if (position.x - x).abs() < 0.1 && (position.y - y).abs() < 0.1 {
            settled += 1;
        }
        height += position.y;
    }
    let mean = height / boxes.len() as f32;
    println!(
        "rapier_pyramid boxes={} steps={steps} settled={settled} mean_height={mean:.1}",
        boxes.len()
    );
    eprintln!("mean height {mean}");
}
