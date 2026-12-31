//! Sorts objects by an order the compiler writes.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Release {
    major: i64,
    minor: i64,
    name: String,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 31;
    let mut releases = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        releases.push(Release {
            major: seed % 20,
            minor: seed / 32 % 50,
            name: format!("r{}", seed % 1000),
        });
    }
    releases.sort();
    let mut check = 0;
    for (i, release) in releases.iter().enumerate() {
        check = (check * 31 + release.major * 7 + release.minor + (release.name.len() * i) as i64)
            % 1000000007;
    }
    println!(
        "trait_derived_order n={n} check={check} last={}",
        releases[releases.len() - 1].name
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
