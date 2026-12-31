//! Reads JSON text and adds up the numbers in the tree.
use serde_json::Value;

fn total(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap(),
        Value::Array(items) => items.iter().map(total).sum(),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, item)| total(item) + name.len() as f64)
            .sum(),
        _ => 1.0,
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let parts: Vec<String> = (0..n)
        .map(|i| {
            format!(
                "{{\"id\": {i}, \"score\": {}, \"tags\": [\"a\", \"b{}\"], \"ok\": true}}",
                (i % 9) as f64 / 4.0 + 0.125,
                i % 5
            )
        })
        .collect();
    let text = format!("[{}]", parts.join(","));
    let answer = match serde_json::from_str::<Value>(&text) {
        Ok(value) => total(&value),
        Err(_) => -1.0,
    };
    println!(
        "json_tree_walk n={n} bytes={} total={answer:.3}",
        text.len()
    );
}
