// Runs a script with Rhai's bytecode machine ("grain"), which Rhai's own notes call
// 1.8 to 2 times as fast as walking the tree. The script is optimised fully first,
// and the engine's safety limits are off.
use rhai::grain::{Compiler, Vm};
use rhai::{Dynamic, Engine, OptimizationLevel};

const SCRIPT: &str = r#"
fn fib(n) {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn collatz(limit) {
    let best = 0;
    for start in 1..limit {
        let x = start;
        let steps = 0;
        while x != 1 {
            if x % 2 == 0 { x /= 2; } else { x = 3 * x + 1; }
            steps += 1;
        }
        if steps > best { best = steps; }
    }
    best
}

fn primes(limit) {
    let sieve = [];
    for i in 0..limit { sieve.push(true); }
    let count = 0;
    for i in 2..limit {
        if !sieve[i] { continue; }
        count += 1;
        let j = i * i;
        while j < limit { sieve[j] = false; j += i; }
    }
    count
}

fn sort(count) {
    let values = [];
    let seed = 1;
    for i in 0..count {
        seed = seed * 48271 % 2147483647;
        values.push(seed % 1000);
    }
    for i in 1..count {
        let value = values[i];
        let j = i;
        while j > 0 && values[j - 1] > value {
            values[j] = values[j - 1];
            j -= 1;
        }
        values[j] = value;
    }
    let sum = 0;
    for i in 0..count { sum += i * values[i]; }
    sum
}

fn matrix(size) {
    let a = [];
    let b = [];
    for i in 0..size {
        let row = [];
        let other = [];
        for j in 0..size {
            row.push(1.0 / (1 + i + j));
            other.push(0.5 * (i - j));
        }
        a.push(row);
        b.push(other);
    }
    let trace = 0.0;
    for i in 0..size {
        for j in 0..size {
            let sum = 0.0;
            for k in 0..size { sum += a[i][k] * b[k][j]; }
            if i == j { trace += sum; } else { trace += sum / 1000.0; }
        }
    }
    trace
}

fn text(count) {
    let line = "";
    let vowels = 0;
    for i in 0..count {
        let word = if i % 3 == 0 { "aura" } else if i % 3 == 1 { "rhai" } else { "rust" };
        if word == "aura" || word == "rhai" { vowels += 1; }
        line += word;
        if line.len() > 60 { line = ""; }
    }
    vowels + line.len()
}

let results = [];
for round in 0..ROUNDS {
    results = [fib(18), collatz(300), primes(5000), sort(100), matrix(16), text(3000)];
}
results
"#;

fn main() {
    let rounds = std::env::args()
        .nth(1)
        .expect("usage: rhai_script <rounds>");
    let mut engine = Engine::new();
    engine.set_optimization_level(OptimizationLevel::Full);
    engine.set_max_operations(0);
    engine.set_max_call_levels(usize::MAX);
    engine.set_max_string_size(0);
    engine.set_max_array_size(0);
    engine.set_max_map_size(0);
    let ast = engine
        .compile(SCRIPT.replace("ROUNDS", &rounds))
        .expect("script does not parse");
    let program = Compiler::new().compile(&ast);
    assert_eq!(
        program.residual_count(),
        0,
        "part of the script is not bytecode"
    );
    let results = Vm::new(&engine)
        .eval(&program)
        .expect("script failed")
        .into_array()
        .expect("script returns an array");

    let texts: Vec<String> = results.iter().map(show).collect();
    println!("rhai_script rounds={rounds} results={}", texts.join(","));
}

fn show(value: &Dynamic) -> String {
    match value.as_float() {
        Ok(number) => format!("{number:.9}"),
        Err(_) => value.to_string(),
    }
}
