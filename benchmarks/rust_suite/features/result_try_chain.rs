//! Passes errors up through three functions with try.
enum Problem {
    Negative(i64),
    TooBig(i64),
}

fn check_sign(value: i64) -> Result<i64, Problem> {
    if value < 0 {
        return Err(Problem::Negative(value));
    }
    Ok(value)
}

fn check_size(value: i64) -> Result<i64, Problem> {
    let known = check_sign(value)?;
    if known > 900 {
        return Err(Problem::TooBig(known));
    }
    Ok(known * 2)
}

fn handle(value: i64) -> Result<i64, Problem> {
    let first = check_size(value)?;
    let second = check_size(first / 3)?;
    Ok(first + second)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut good = 0;
    let mut negative = 0;
    let mut big = 0;
    for i in 0..n {
        match handle(i * 7919 % 1100 - 50) {
            Ok(value) => good += value,
            Err(Problem::Negative(value)) => negative -= value,
            Err(Problem::TooBig(value)) => big += value,
        }
    }
    println!("result_try_chain n={n} good={good} negative={negative} big={big}");
}
