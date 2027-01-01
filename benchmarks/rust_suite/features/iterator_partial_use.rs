//! Stops a loop over a generator early and goes on later.
fn readings(count: i64) -> impl Iterator<Item = i64> {
    let mut seed = 17i64;
    (0..count).map(move |_| {
        seed = seed * 48271 % 2147483647;
        seed % 100
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut source = readings(n);
    let mut groups = 0;
    let mut best = 0;
    let mut more = true;
    while more {
        more = false;
        let mut total = 0;
        for value in source.by_ref() {
            total += value;
            if value > 95 {
                more = true;
                break;
            }
        }
        groups += 1;
        best = best.max(total);
    }
    println!("iterator_partial_use n={n} groups={groups} best={best}");
}
