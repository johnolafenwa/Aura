//! Looks up handlers by name in a dictionary of trait objects.
use std::collections::HashMap;

trait Tool {
    fn call(&self, input: i64) -> i64;
}

struct Adder {
    amount: i64,
}

struct Counter {
    word: String,
}

impl Tool for Adder {
    fn call(&self, input: i64) -> i64 {
        input + self.amount
    }
}

impl Tool for Counter {
    fn call(&self, input: i64) -> i64 {
        self.word.len() as i64 * input % 101
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut tools: HashMap<String, Box<dyn Tool>> = HashMap::new();
    tools.insert("add".to_string(), Box::new(Adder { amount: 5 }));
    tools.insert(
        "count".to_string(),
        Box::new(Counter {
            word: "several".to_string(),
        }),
    );
    tools.insert("more".to_string(), Box::new(Adder { amount: 50 }));
    let names = ["add", "count", "more", "count"].map(String::from);
    let mut total = 0;
    for i in 0..n {
        total += tools[&names[(i % 4) as usize]].call(i % 1000);
    }
    println!("trait_object_dict n={n} total={total}");
}
