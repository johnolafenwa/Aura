//! Sorts objects by one of their number fields.
struct Job {
    name: String,
    priority: i64,
    cost: f64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut jobs = Vec::new();
    for i in 0..n {
        seed = step(seed);
        jobs.push(Job {
            name: format!("job{i}"),
            priority: seed % 1000,
            cost: (seed % 77) as f64,
        });
    }
    jobs.sort_by_key(|job| job.priority);
    let mut check = 0;
    for (i, job) in jobs.iter().enumerate() {
        check = (check * 31 + job.priority * i as i64 + job.name.len() as i64) % 1000000007;
    }
    jobs.sort_by(|a, b| b.cost.partial_cmp(&a.cost).unwrap());
    println!(
        "sort_objects_by_key n={n} check={check} first={}",
        jobs[0].name
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
