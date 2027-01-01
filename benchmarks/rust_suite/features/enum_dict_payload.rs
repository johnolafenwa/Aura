//! Reads a JSON-like tree of enum values with dictionaries inside.
use std::collections::HashMap;

enum Data {
    Whole(i64),
    Text(String),
    Many(Vec<Data>),
    Named(HashMap<String, Data>),
}

fn size(data: &Data) -> i64 {
    match data {
        Data::Whole(value) => value % 10,
        Data::Text(text) => text.len() as i64,
        Data::Many(items) => items.iter().map(size).sum(),
        Data::Named(fields) => {
            let mut total = 0;
            for key in ["id", "name", "tags"] {
                match fields.get(key) {
                    Some(value) => total += size(value),
                    None => total += 1,
                }
            }
            total
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut rows = Vec::new();
    for i in 0..n {
        let mut fields = HashMap::new();
        fields.insert("id".to_string(), Data::Whole(i));
        fields.insert("name".to_string(), Data::Text(format!("row {i}")));
        if i % 3 != 0 {
            fields.insert(
                "tags".to_string(),
                Data::Many(vec![
                    Data::Whole(i % 4),
                    Data::Text("tag".to_string()),
                    Data::Whole(7),
                ]),
            );
        }
        rows.push(Data::Named(fields));
    }
    let tree = Data::Many(rows);
    let mut total = 0;
    for _ in 0..10 {
        total += size(&tree);
    }
    println!("enum_dict_payload n={n} total={total}");
}
