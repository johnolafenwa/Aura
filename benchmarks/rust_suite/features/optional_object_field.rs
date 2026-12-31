//! Reads and replaces an optional object held by another object.
struct Badge {
    code: i64,
    label: String,
}

struct Worker {
    name: String,
    badge: Option<Badge>,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut workers = Vec::new();
    for i in 0..n / 5 + 1 {
        workers.push(Worker {
            name: format!("w{i}"),
            badge: None,
        });
    }
    let mut seed = 13;
    for _ in 0..n {
        seed = step(seed);
        let at = (seed % workers.len() as i64) as usize;
        workers[at].badge = if seed % 3 == 0 {
            None
        } else {
            Some(Badge {
                code: seed % 1000,
                label: format!("L{}", seed % 7),
            })
        };
    }
    let mut codes = 0;
    let mut letters = 0;
    let mut without = 0;
    for _ in 0..10 {
        for worker in &workers {
            match &worker.badge {
                None => without += 1,
                Some(badge) => {
                    codes += badge.code;
                    letters += badge.label.len() + worker.name.len();
                }
            }
        }
    }
    println!("optional_object_field n={n} codes={codes} letters={letters} without={without}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
