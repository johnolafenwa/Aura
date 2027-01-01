//! Turns chat conversations with tools into the prompt text a language model reads.
//!
//! Everything is written straight into one buffer for all prompts. The tool list is the same
//! for every chat that offers the same number of tools, so it is written once.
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

/// Letters that JSON text must escape. The input has no other control characters.
const ESCAPED: [bool; 256] = {
    let mut table = [false; 256];
    table[b'"' as usize] = true;
    table[b'\\' as usize] = true;
    table[b'\n' as usize] = true;
    table
};

fn quote(text: &str, out: &mut String) {
    out.push('"');
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        if ESCAPED[byte as usize] {
            out.push_str(&text[start..at]);
            out.push_str(match byte {
                b'"' => "\\\"",
                b'\n' => "\\n",
                _ => "\\\\",
            });
            start = at + 1;
        }
    }
    out.push_str(&text[start..]);
    out.push('"');
}

/// Writes the items with ", " between them.
fn list<T>(
    items: impl Iterator<Item = T>,
    out: &mut String,
    mut write: impl FnMut(T, &mut String),
) {
    for (i, item) in items.enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write(item, out);
    }
}

fn value_json(value: &Value, out: &mut String) {
    match value {
        Value::Text(text) => quote(text, out),
        Value::Number(number) => out.push_str(itoa::Buffer::new().format(*number)),
        Value::Flag(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Items(items) => {
            out.push('[');
            list(items.iter(), out, |item, out| quote(item, out));
            out.push(']');
        }
    }
}

fn tool_json(tool: &Tool, out: &mut String) {
    out.push_str("\n{\"type\": \"function\", \"function\": {\"name\": ");
    quote(tool.name, out);
    out.push_str(", \"description\": ");
    quote(tool.description, out);
    out.push_str(", \"parameters\": {\"type\": \"object\", \"properties\": {");
    list(tool.parameters.iter(), out, |parameter, out| {
        quote(parameter.name, out);
        out.push_str(": {\"type\": ");
        quote(parameter.kind, out);
        out.push_str(", \"description\": ");
        quote(&parameter.description, out);
        out.push('}');
    });
    out.push_str("}, \"required\": [");
    let required = tool
        .parameters
        .iter()
        .filter(|parameter| parameter.required);
    list(required, out, |parameter, out| quote(parameter.name, out));
    out.push_str("]}}}");
}

fn tool_list(tools: &[Tool]) -> String {
    let mut out = String::new();
    if !tools.is_empty() {
        out.push_str("\n\n# Tools\n\nYou may call one or more functions.\n<tools>");
        for tool in tools {
            tool_json(tool, &mut out);
        }
        out.push_str("\n</tools>\nPut each call between <tool_call></tool_call> tags.");
    }
    out.push_str("<|im_end|>\n");
    out
}

fn call_json(call: &ToolCall, out: &mut String) {
    out.push_str("\n<tool_call>\n{\"name\": ");
    quote(call.name, out);
    out.push_str(", \"arguments\": {");
    list(call.arguments.iter(), out, |argument, out| {
        quote(argument.name, out);
        out.push_str(": ");
        value_json(&argument.value, out);
    });
    out.push_str("}}\n</tool_call>");
}

fn render(conversation: &Conversation, tool_lists: &[String], out: &mut String) {
    let messages = &conversation.messages;
    out.push_str("<|im_start|>system\n");
    let mut first = 0;
    if messages[0].role == "system" {
        out.push_str(messages[0].content.trim());
        first = 1;
    } else {
        out.push_str("You are a helpful assistant.");
    }
    out.push_str(&tool_lists[conversation.tools]);
    let last_question = (messages.iter())
        .rposition(|message| message.role == "user")
        .unwrap_or(0);
    let mut last_role = "";
    for (i, message) in messages.iter().enumerate().skip(first) {
        if last_role == "tool" && message.role != "tool" {
            out.push_str("<|im_end|>\n");
        }
        match message.role {
            "tool" => {
                if last_role != "tool" {
                    out.push_str("<|im_start|>user");
                }
                out.push_str("\n<tool_response>\n");
                out.push_str(&message.content);
                out.push_str("\n</tool_response>");
            }
            "assistant" => {
                out.push_str("<|im_start|>assistant");
                if !message.content.is_empty() {
                    out.push('\n');
                    let mut content = &message.content[..];
                    if i < last_question && content.starts_with("<think>") {
                        if let Some((_, answer)) = content.split_once("</think>") {
                            content = answer.trim_start();
                        }
                    }
                    out.push_str(content);
                }
                for call in &message.calls {
                    call_json(call, out);
                }
                out.push_str("<|im_end|>\n");
            }
            role => {
                out.push_str("<|im_start|>");
                out.push_str(role);
                out.push('\n');
                out.push_str(message.content.trim());
                out.push_str("<|im_end|>\n");
            }
        }
        last_role = message.role;
    }
    if last_role == "tool" {
        out.push_str("<|im_end|>\n");
    }
    if last_role != "assistant" {
        out.push_str("<|im_start|>assistant\n");
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 331 };
    let tools = make_tools();
    let conversations: Vec<Conversation> = (0..count)
        .map(|_| make_conversation(&tools, &mut rng))
        .collect();
    let started = Instant::now();
    let tool_lists: Vec<String> = (0..=tools.len()).map(|n| tool_list(&tools[..n])).collect();
    let mut text = String::with_capacity(count * 4096);
    let mut ends = Vec::with_capacity(count);
    for conversation in &conversations {
        render(conversation, &tool_lists, &mut text);
        ends.push(text.len());
    }
    let prompts: Vec<&str> = (ends.iter().scan(0, |start, &end| {
        Some(&text[std::mem::replace(start, end)..end])
    }))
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
