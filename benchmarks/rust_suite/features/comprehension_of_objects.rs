//! Builds and filters objects with comprehensions.
use std::collections::HashMap;

struct User {
    name: String,
    age: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let users: Vec<User> = (0..n)
        .map(|i| User {
            name: format!("user{i}"),
            age: i * 7 % 90,
        })
        .collect();
    let adults: Vec<String> = users
        .iter()
        .filter(|user| user.age >= 18)
        .map(|user| user.name.clone())
        .collect();
    let ages: Vec<i64> = users.iter().map(|user| user.age).collect();
    let by_name: HashMap<String, i64> = users
        .iter()
        .filter(|user| user.age % 10 == 0)
        .map(|user| (user.name.clone(), user.age))
        .collect();
    let letters: usize = adults.iter().map(|name| name.len()).sum();
    println!(
        "comprehension_of_objects n={n} adults={} letters={letters} ages={} round={}",
        adults.len(),
        ages.iter().sum::<i64>(),
        by_name.values().sum::<i64>()
    );
}
