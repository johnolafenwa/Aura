//! Edits events of unknown shape with serde_json's Value.
use serde_json::{json, Value};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn event(rng: &mut Rng, id: usize) -> String {
    let kinds = ["click", "view", "purchase", "login"];
    let r = rng.next();
    let details: Vec<String> = (0..3 + r % 10)
        .map(|field| {
            let s = rng.next();
            match s % 4 {
                0 => format!(r#""text{field}":"value {} \u00e9t\u00e9""#, s % 1000),
                1 => format!(r#""list{field}":[{},{}.5,null,true]"#, s % 10, s % 77),
                2 => format!(
                    r#""nested{field}":{{"depth":{},"path":"/a/b/{}"}}"#,
                    s % 5,
                    s % 100
                ),
                _ => format!(r#""count{field}":{}"#, s % 100000),
            }
        })
        .collect();
    format!(
        r#"{{"id":{id},"kind":"{}","token":"secret-{r}","visits":{},"details":{{{}}}}}"#,
        kinds[(r % 4) as usize],
        r % 50,
        details.join(",")
    )
}

fn edit(event: &mut Value) -> usize {
    let object = event.as_object_mut().unwrap();
    object.remove("token");
    object.insert("reviewed".to_string(), Value::Bool(true));
    if let Some(count) = object["visits"].as_i64() {
        object["visits"] = json!(count + 1);
    }
    object["details"]
        .as_object()
        .map_or(0, |fields| fields.len())
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 103 };
    let events: Vec<String> = (0..1000).map(|id| event(&mut rng, id)).collect();
    let mut read = 0;
    let mut fields = 0;
    let mut written = 0;
    let mut last = String::new();
    for turn in 0..count {
        let text = &events[turn % 1000];
        read += text.len();
        let mut value: Value = serde_json::from_str(text).unwrap();
        fields += edit(&mut value);
        last = value.to_string();
        written += last.len();
    }
    let sum: u64 = last.bytes().map(u64::from).sum();
    println!("json_value events={count} read={read} fields={fields} written={written} last={sum}");
}
