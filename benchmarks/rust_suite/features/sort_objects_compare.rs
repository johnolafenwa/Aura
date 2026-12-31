//! Sorts objects with a comparison of two fields.
struct Match {
    points: i64,
    goals: i64,
    team: String,
}

fn better(a: &Match, b: &Match) -> std::cmp::Ordering {
    if a.points != b.points {
        return b.points.cmp(&a.points);
    }
    b.goals.cmp(&a.goals)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut table = Vec::new();
    for i in 0..n {
        seed = step(seed);
        table.push(Match {
            points: seed % 50,
            goals: seed / 64 % 100,
            team: format!("t{i}"),
        });
    }
    table.sort_by(better);
    let mut check = 0;
    for (i, row) in table.iter().enumerate() {
        check =
            (check * 31 + row.points * i as i64 + row.goals + row.team.len() as i64) % 1000000007;
    }
    println!(
        "sort_objects_compare n={n} check={check} first={}",
        table[0].team
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
