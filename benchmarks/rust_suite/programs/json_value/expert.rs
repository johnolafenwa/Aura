//! Edits events of unknown shape with simd-json's borrowed Value, reusing its
//! buffers. Its objects keep no order, so the keys come out in another order.
use simd_json::borrowed::Value;
use simd_json::prelude::*;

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
    object.insert("reviewed".into(), Value::from(true));
    if let Some(visits) = object.get_mut("visits") {
        if let Some(count) = visits.as_i64() {
            *visits = Value::from(count + 1);
        }
    }
    object["details"]
        .as_object()
        .map_or(0, |fields| fields.len())
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 103 };
    let events: Vec<String> = (0..1000).map(|id| event(&mut rng, id)).collect();
    // simd-json unescapes in place, so it needs its own copy of each event.
    let mut buffer = Vec::new();
    let mut scratch = simd_json::Buffers::default();
    let mut read = 0;
    let mut fields = 0;
    let mut written = 0;
    let mut last = Vec::new();
    for turn in 0..count {
        let text = &events[turn % 1000];
        read += text.len();
        buffer.clear();
        buffer.extend_from_slice(text.as_bytes());
        let mut value =
            simd_json::to_borrowed_value_with_buffers(&mut buffer, &mut scratch).unwrap();
        fields += edit(&mut value);
        last.clear();
        value.write(&mut last).unwrap();
        written += last.len();
    }
    let sum: u64 = last.iter().copied().map(u64::from).sum();
    println!("json_value events={count} read={read} fields={fields} written={written} last={sum}");
}
