//! Runs one feature test by name: `features <test> <argument>...`.

macro_rules! tests {
    ($($name:ident),* $(,)?) => {
        $(mod $name;)*

        const TESTS: &[(&str, fn(&[String]))] = &[$((stringify!($name), $name::run)),*];
    };
}

// In alphabetical order. Each one is `<name>.rs` with `pub fn run(args: &[String])`.
tests! {}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let test = args
        .first()
        .and_then(|name| TESTS.iter().find(|(known, _)| known == name));
    match test {
        Some((_, run)) => run(&args[1..]),
        None => {
            eprintln!("name one of {} tests", TESTS.len());
            std::process::exit(2);
        }
    }
}
