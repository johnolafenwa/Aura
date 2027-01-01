//! Spreads numbers over buckets, each a list inside a list.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut buckets: Vec<Vec<i64>> = vec![Vec::new(); 256];
    let mut seed = 11;
    for _ in 0..n {
        seed = step(seed);
        buckets[(seed % 256) as usize].push(seed);
    }
    let mut total = 0;
    let mut longest = 0;
    for bucket in &buckets {
        longest = longest.max(bucket.len());
        let mut last = 0;
        for &value in bucket {
            if value > last {
                total += 1;
            }
            last = value;
        }
    }
    println!("list_of_lists_append n={n} longest={longest} rises={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
