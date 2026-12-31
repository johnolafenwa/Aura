//! Reads JSON chat messages into objects and writes them back.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Message {
    role: String,
    tokens: Vec<i64>,
    weight: f64,
}

#[derive(Serialize, Deserialize)]
struct Chat {
    name: String,
    messages: Vec<Message>,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut messages = 0;
    let mut tokens = 0;
    let mut size = 0;
    for i in 0..n / 4 + 1 {
        let text = format!(
            "{{\"name\": \"chat{i}\", \"messages\": [{{\"role\": \"user\", \"tokens\": [1, 2, {i}], \"weight\": 0.5}}, {{\"role\": \"model\", \"tokens\": [{}, 9], \"weight\": 1.25}}]}}",
            i % 7
        );
        match serde_json::from_str::<Chat>(&text) {
            Ok(chat) => {
                for message in &chat.messages {
                    messages += 1;
                    tokens += message.tokens.iter().sum::<i64>();
                }
                size += serde_json::to_string(&chat).unwrap().len() as i64;
            }
            Err(_) => size -= 1,
        }
    }
    println!("json_into_objects n={n} messages={messages} tokens={tokens} size={size}");
}
