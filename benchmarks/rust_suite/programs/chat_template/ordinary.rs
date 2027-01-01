//! Turns chat conversations with tools into the prompt text a language model reads.
//!
//! The layout is the one Qwen models use. System, user, assistant and tool turns
//! get their markers, tool definitions and calls are written as JSON, and old
//! reasoning is left out. Only the rendering is timed as work.
use std::time::Instant;

const WORDS: [&str; 16] = [
    "model", "data", "tensor", "please", "check", "the", "weather", "in", "a", "file", "for",
    "every", "batch", "loss", "and", "tokens",
];

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

enum Value {
    Text(String),
    Number(usize),
    Flag(bool),
    Items(Vec<String>),
}

struct Parameter {
    name: &'static str,
    kind: &'static str,
    description: String,
    required: bool,
}

struct Tool {
    name: &'static str,
    description: &'static str,
    parameters: Vec<Parameter>,
}

struct Argument {
    name: &'static str,
    value: Value,
}

struct ToolCall {
    name: &'static str,
    arguments: Vec<Argument>,
}

struct Message {
    role: &'static str,
    content: String,
    calls: Vec<ToolCall>,
}

struct Conversation {
    messages: Vec<Message>,
    /// How many of the known tools the model may call.
    tools: usize,
}

fn make_text(count: usize, rng: &mut Rng) -> String {
    let mut parts = Vec::new();
    for _ in 0..count {
        let word = WORDS[rng.next() % 16];
        parts.push(match rng.next() % 24 {
            0 => format!("{word}.\n"),
            1 => format!("\"{word}\""),
            2 => "café".to_string(),
            3 => format!("C:\\{word}"),
            4 => format!("<b>{word}</b>"),
            5 => (rng.next() % 10000).to_string(),
            _ => word.to_string(),
        });
    }
    parts.join(" ")
}

fn parameter(name: &'static str, kind: &'static str, text: &str, required: bool) -> Parameter {
    Parameter {
        name,
        kind,
        description: text.to_string(),
        required,
    }
}

fn make_tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "get_weather",
            description: "Current weather for a city, as \"degrees, sky\".",
            parameters: vec![
                parameter("city", "string", "The city to use.", true),
                parameter("days", "integer", "Days ahead.", false),
            ],
        },
        Tool {
            name: "search_files",
            description: "Finds files by content.",
            parameters: vec![
                parameter("query", "string", "The query to use.", true),
                parameter(
                    "folders",
                    "array",
                    "Where to look.\nAll folders if empty.",
                    true,
                ),
                parameter("hidden", "boolean", "Hidden files too.", false),
            ],
        },
        Tool {
            name: "run_code",
            description: "Runs a script and returns what it prints.",
            parameters: vec![parameter("source", "string", "The source to use.", true)],
        },
    ]
}

fn make_call(tool: &Tool, rng: &mut Rng) -> ToolCall {
    let mut arguments = Vec::new();
    for parameter in &tool.parameters {
        let flag = rng.next().is_multiple_of(2);
        let value = match parameter.kind {
            "string" => Value::Text(make_text(1 + rng.next() % 12, rng)),
            "integer" => Value::Number(rng.next() % 14),
            "array" => Value::Items((0..rng.next() % 4).map(|_| make_text(1, rng)).collect()),
            _ => Value::Flag(flag),
        };
        arguments.push(Argument {
            name: parameter.name,
            value,
        });
    }
    ToolCall {
        name: tool.name,
        arguments,
    }
}

fn make_conversation(tools: &[Tool], rng: &mut Rng) -> Conversation {
    let mut messages = Vec::new();
    let mut add = |role, content, calls| {
        messages.push(Message {
            role,
            content,
            calls,
        })
    };
    if !rng.next().is_multiple_of(4) {
        add("system", make_text(20, rng), Vec::new());
    }
    let offered = rng.next() % 4;
    for _ in 0..1 + rng.next() % 8 {
        add(
            "user",
            make_text(5 + rng.next() % 40, rng) + "\n",
            Vec::new(),
        );
        if offered > 0 && rng.next().is_multiple_of(2) {
            let calls: Vec<ToolCall> = (0..1 + rng.next() % 2)
                .map(|_| make_call(&tools[rng.next() % offered], rng))
                .collect();
            let answers = calls.len();
            let opening = if rng.next().is_multiple_of(2) {
                make_text(4, rng)
            } else {
                String::new()
            };
            add("assistant", opening, calls);
            for _ in 0..answers {
                add("tool", make_text(rng.next() % 60, rng), Vec::new());
            }
        }
        let mut answer = make_text(10 + rng.next() % 80, rng);
        if rng.next().is_multiple_of(3) {
            answer = format!("<think>\n{}\n</think>\n\n{answer}", make_text(30, rng));
        }
        add("assistant", answer, Vec::new());
    }
    // Most chats wait for an answer to the last question.
    if !rng.next().is_multiple_of(8) {
        messages.pop();
    }
    Conversation {
        messages,
        tools: offered,
    }
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for letter in text.chars() {
        match letter {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            _ => out.push(letter),
        }
    }
    out + "\""
}

fn value_json(value: &Value) -> String {
    match value {
        Value::Text(text) => quote(text),
        Value::Number(number) => number.to_string(),
        Value::Flag(flag) => flag.to_string(),
        Value::Items(items) => {
            let items: Vec<String> = items.iter().map(|item| quote(item)).collect();
            format!("[{}]", items.join(", "))
        }
    }
}

fn tool_json(tool: &Tool) -> String {
    let mut properties = Vec::new();
    let mut required = Vec::new();
    for parameter in &tool.parameters {
        properties.push(format!(
            "{}: {{\"type\": {}, \"description\": {}}}",
            quote(parameter.name),
            quote(parameter.kind),
            quote(&parameter.description)
        ));
        if parameter.required {
            required.push(quote(parameter.name));
        }
    }
    format!(
        "{{\"type\": \"function\", \"function\": {{\"name\": {}, \"description\": {}, \"parameters\": \
         {{\"type\": \"object\", \"properties\": {{{}}}, \"required\": [{}]}}}}}}",
        quote(tool.name),
        quote(tool.description),
        properties.join(", "),
        required.join(", ")
    )
}

fn call_json(call: &ToolCall) -> String {
    let arguments: Vec<String> = (call.arguments.iter())
        .map(|argument| format!("{}: {}", quote(argument.name), value_json(&argument.value)))
        .collect();
    format!(
        "{{\"name\": {}, \"arguments\": {{{}}}}}",
        quote(call.name),
        arguments.join(", ")
    )
}

/// Drops the reasoning before the answer.
fn without_thoughts(content: &str) -> &str {
    match content.rsplit_once("</think>") {
        Some((_, answer)) => answer.trim_start(),
        None => content,
    }
}

fn render(conversation: &Conversation, tools: &[Tool]) -> String {
    let messages = &conversation.messages;
    let mut out = String::new();
    let (system, first) = if messages[0].role == "system" {
        (messages[0].content.trim(), 1)
    } else {
        ("You are a helpful assistant.", 0)
    };
    out += &format!("<|im_start|>system\n{system}");
    if conversation.tools > 0 {
        out += "\n\n# Tools\n\nYou may call one or more functions.\n<tools>";
        for tool in &tools[..conversation.tools] {
            out += "\n";
            out += &tool_json(tool);
        }
        out += "\n</tools>\nPut each call between <tool_call></tool_call> tags.";
    }
    out += "<|im_end|>\n";
    let last_question = (messages.iter())
        .rposition(|message| message.role == "user")
        .unwrap_or(0);
    for (i, message) in messages.iter().enumerate().skip(first) {
        match message.role {
            "tool" => {
                // Answers in a row share one turn.
                if messages[i - 1].role != "tool" {
                    out += "<|im_start|>user";
                }
                out += &format!("\n<tool_response>\n{}\n</tool_response>", message.content);
                if messages.get(i + 1).is_none_or(|next| next.role != "tool") {
                    out += "<|im_end|>\n";
                }
            }
            "assistant" => {
                out += "<|im_start|>assistant";
                if !message.content.is_empty() {
                    out += "\n";
                    out += if i < last_question {
                        without_thoughts(&message.content)
                    } else {
                        &message.content
                    };
                }
                for call in &message.calls {
                    out += &format!("\n<tool_call>\n{}\n</tool_call>", call_json(call));
                }
                out += "<|im_end|>\n";
            }
            role => {
                out += &format!("<|im_start|>{role}\n{}<|im_end|>\n", message.content.trim());
            }
        }
    }
    if messages
        .last()
        .is_some_and(|message| message.role != "assistant")
    {
        out += "<|im_start|>assistant\n";
    }
    out
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 331 };
    let tools = make_tools();
    let conversations: Vec<Conversation> = (0..count)
        .map(|_| make_conversation(&tools, &mut rng))
        .collect();
    let started = Instant::now();
    let prompts: Vec<String> = (conversations.iter())
        .map(|conversation| render(conversation, &tools))
        .collect();
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let messages: usize = conversations.iter().map(|chat| chat.messages.len()).sum();
    let size: usize = prompts.iter().map(|prompt| prompt.len()).sum();
    let checksum = (prompts.iter().flat_map(|prompt| prompt.bytes()))
        .fold(0, |sum, byte| (sum * 31 + byte as u64) % 1000000007);
    println!(
        "chat_template conversations={count} messages={messages} bytes={size} checksum={checksum}"
    );
}
