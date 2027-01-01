//! Runs a list of rules, each an object that holds a function.
struct Rule {
    name: String,
    matches: Box<dyn Fn(i64) -> bool>,
    points: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut rules = Vec::new();
    for i in 0..6 {
        let limit = i * 150;
        rules.push(Rule {
            name: format!("over{limit}"),
            matches: Box::new(move |value| value > limit),
            points: i + 1,
        });
    }
    rules.push(Rule {
        name: "even".to_string(),
        matches: Box::new(|value| value % 2 == 0),
        points: 10,
    });
    let mut seed = 11;
    let mut score = 0;
    let mut letters = 0;
    for _ in 0..n {
        seed = step(seed);
        let value = seed % 1000;
        for rule in &rules {
            if (rule.matches)(value) {
                score += rule.points;
                letters += rule.name.len();
            }
        }
    }
    println!("closure_in_object n={n} score={score} letters={letters}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
