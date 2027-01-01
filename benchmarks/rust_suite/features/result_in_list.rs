//! Keeps successes and failures side by side in a list.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut results: Vec<Result<f64, i64>> = Vec::new();
    for i in 0..n {
        if i % 6 == 1 {
            results.push(Err(i % 13));
        } else {
            results.push(Ok((i % 50) as f64));
        }
    }
    let mut total = 0.0;
    let mut codes = 0;
    for _ in 0..3 {
        for result in &results {
            match result {
                Ok(value) => total += value,
                Err(code) => codes += code,
            }
        }
    }
    let good = results.iter().filter(|result| result.is_ok()).count();
    println!("result_in_list n={n} total={total:.1} codes={codes} good={good}");
}
