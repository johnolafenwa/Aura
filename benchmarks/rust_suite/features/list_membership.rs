//! Searches lists with in, index and count.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let values: Vec<i64> = (0..n).map(|i| i * 37 % n).collect();
    let mut found = 0;
    let mut places = 0;
    let mut seen = 0;
    for i in 0..400 {
        let wanted = i * 11 % (n + n / 4);
        if values.contains(&wanted) {
            found += 1;
            places += values.iter().position(|&value| value == wanted).unwrap();
            seen += values.iter().filter(|&&value| value == wanted).count();
        }
    }
    println!("list_membership n={n} found={found} places={places} seen={seen}");
}
