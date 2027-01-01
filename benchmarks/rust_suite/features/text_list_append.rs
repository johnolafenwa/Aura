//! Adds pieces to texts that sit in a list.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut columns = vec![String::new(); 8];
    for i in 0..n {
        let column = &mut columns[(i % 8) as usize];
        *column += &format!("{}", i % 10);
        *column += ";";
    }
    let joined = columns.join("|");
    println!(
        "text_list_append n={n} bytes={} nines={}",
        joined.len(),
        joined.matches('9').count()
    );
}
