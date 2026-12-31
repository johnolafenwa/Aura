//! Renders a shop page from a Jinja template, giving the same bytes as
//! minijinja.
use std::collections::HashMap;

const TEMPLATE: &str = r##"<!doctype html>
<title>{{ shop.name }} - {{ title|upper }}</title>
<nav>{% for link in links %}<a href="{{ link.url }}"{% if link.active %} class="active"{% endif %}>{{ link.text }}</a>{% endfor %}</nav>
<h1>{{ title }}</h1>
{% if user %}<p>Hello {{ user.name }}, you have {{ user.messages|length }} messages.</p>{% else %}<p>Please log in.</p>{% endif %}
<table>
{% for item in items %}
  <tr class="{% if item.stock > 10 %}plenty{% elif item.stock > 0 %}few{% else %}none{% endif %}">
    <td>{{ loop.index }}</td>
    <td>{{ item.name }}</td>
    <td>{{ item.price }}</td>
    <td>{% for tag in item.tags %}<b>{{ tag|upper }}</b>{% if not loop.last %}, {% endif %}{% endfor %}</td>
    <td>{{ item.note|default("no note") }}</td>
  </tr>
{% endfor %}
</table>
<footer>{{ footer|safe }}</footer>
"##;

type Scope = HashMap<String, Value>;

#[derive(Clone)]
enum Value {
    Missing,
    Bool(bool),
    Int(i64),
    Text(String),
    List(Vec<Value>),
    Map(HashMap<String, Value>),
}

enum Compare {
    Truthy,
    Falsy,
    Above(i64),
}

/// A dotted path such as user.name, then its filters.
struct Expression {
    path: Vec<String>,
    filters: Vec<String>,
    fallback: String,
}

struct Branch {
    /// The last branch, for {% else %}, has no condition.
    condition: Option<Expression>,
    compare: Compare,
    body: Vec<Part>,
}

enum Part {
    Text(String),
    Print(Expression),
    If(Vec<Branch>),
    For {
        name: String,
        items: Expression,
        body: Vec<Part>,
    },
}

enum Token {
    Text(String),
    Print(String),
    Tag(String),
}

fn tokenize(source: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    for (index, part) in source.split('{').enumerate() {
        if index == 0 {
            tokens.push(Token::Text(part.to_string()));
        } else if let Some((tag, text)) = part
            .strip_prefix('%')
            .and_then(|inner| inner.split_once("%}"))
        {
            tokens.push(Token::Tag(tag.trim().to_string()));
            tokens.push(Token::Text(text.to_string()));
        } else if let Some((expression, text)) = part.split_once("}}") {
            tokens.push(Token::Print(expression.trim().to_string()));
            tokens.push(Token::Text(text.to_string()));
        } else if !part.is_empty() {
            tokens.push(Token::Text(format!("{{{part}")));
        }
    }
    tokens
}

fn parse_expression(text: &str) -> Expression {
    let mut parts = text.split('|');
    let path = parts.next().unwrap().trim().split('.');
    let mut filters = Vec::new();
    let mut fallback = String::new();
    for part in parts {
        match part.trim().split_once('(') {
            Some((name, argument)) => {
                filters.push(name.to_string());
                let argument = argument.trim_end();
                fallback = argument[1..argument.len() - 2].to_string();
            }
            None => filters.push(part.trim().to_string()),
        }
    }
    Expression {
        path: path.map(str::to_string).collect(),
        filters,
        fallback,
    }
}

fn parse_condition(text: &str, body: Vec<Part>) -> Branch {
    let (condition, compare) = if let Some((left, right)) = text.split_once(" > ") {
        (left, Compare::Above(right.parse().unwrap()))
    } else if let Some(rest) = text.strip_prefix("not ") {
        (rest, Compare::Falsy)
    } else {
        (text, Compare::Truthy)
    };
    Branch {
        condition: Some(parse_expression(condition)),
        compare,
        body,
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    /// Reads parts up to a tag that ends or splits a block, and leaves that tag
    /// as the next token.
    fn parts(&mut self) -> Vec<Part> {
        let mut result = Vec::new();
        while self.at < self.tokens.len() {
            let tag = match &self.tokens[self.at] {
                Token::Text(text) => {
                    result.push(Part::Text(text.clone()));
                    String::new()
                }
                Token::Print(text) => {
                    result.push(Part::Print(parse_expression(text)));
                    String::new()
                }
                Token::Tag(text) => text.clone(),
            };
            if tag.starts_with("end") || tag.starts_with("el") {
                break;
            }
            self.at += 1;
            if let Some(condition) = tag.strip_prefix("if ") {
                result.push(self.parse_if(condition));
            } else if let Some(rest) = tag.strip_prefix("for ") {
                let (name, items) = rest.split_once(" in ").unwrap();
                let body = self.parts();
                self.at += 1;
                result.push(Part::For {
                    name: name.to_string(),
                    items: parse_expression(items),
                    body,
                });
            }
        }
        result
    }

    fn tag(&mut self) -> String {
        self.at += 1;
        match &self.tokens[self.at - 1] {
            Token::Tag(text) => text.clone(),
            _ => String::new(),
        }
    }

    fn parse_if(&mut self, first: &str) -> Part {
        let mut branches = vec![parse_condition(first, self.parts())];
        loop {
            let tag = self.tag();
            if let Some(condition) = tag.strip_prefix("elif ") {
                branches.push(parse_condition(condition, self.parts()));
            } else if tag == "else" {
                branches.push(Branch {
                    condition: None,
                    compare: Compare::Truthy,
                    body: self.parts(),
                });
            } else {
                return Part::If(branches);
            }
        }
    }
}

fn evaluate(expression: &Expression, scope: &Scope) -> Value {
    let mut value = scope.get(&expression.path[0]);
    for name in &expression.path[1..] {
        value = match value {
            Some(Value::Map(fields)) => fields.get(name),
            _ => None,
        };
    }
    let mut value = value.cloned().unwrap_or(Value::Missing);
    for filter in &expression.filters {
        value = apply(filter, value, &expression.fallback);
    }
    value
}

fn apply(filter: &str, value: Value, fallback: &str) -> Value {
    match (filter, value) {
        ("upper", Value::Text(text)) => Value::Text(text.to_uppercase()),
        ("length", Value::Text(text)) => Value::Int(text.chars().count() as i64),
        ("length", Value::List(items)) => Value::Int(items.len() as i64),
        ("default", Value::Missing) => Value::Text(fallback.to_string()),
        (_, other) => other,
    }
}

fn is_true(value: &Value) -> bool {
    match value {
        Value::Missing => false,
        Value::Bool(flag) => *flag,
        Value::Int(number) => *number != 0,
        Value::Text(text) => !text.is_empty(),
        Value::List(items) => !items.is_empty(),
        Value::Map(fields) => !fields.is_empty(),
    }
}

fn holds(branch: &Branch, scope: &Scope) -> bool {
    let Some(condition) = &branch.condition else {
        return true;
    };
    let value = evaluate(condition, scope);
    match branch.compare {
        Compare::Truthy => is_true(&value),
        Compare::Falsy => !is_true(&value),
        Compare::Above(limit) => matches!(value, Value::Int(number) if number > limit),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
        .replace('/', "&#x2f;")
}

fn render(parts: &[Part], scope: &mut Scope, out: &mut String) {
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Print(expression) => match evaluate(expression, scope) {
                Value::Text(text) if expression.filters.iter().any(|name| name == "safe") => {
                    out.push_str(&text);
                }
                Value::Text(text) => out.push_str(&escape(&text)),
                Value::Int(number) => out.push_str(&number.to_string()),
                Value::Bool(flag) => out.push_str(&flag.to_string()),
                _ => {}
            },
            Part::If(branches) => {
                if let Some(branch) = branches.iter().find(|branch| holds(branch, scope)) {
                    render(&branch.body, scope, out);
                }
            }
            Part::For { name, items, body } => {
                let Value::List(values) = evaluate(items, scope) else {
                    continue;
                };
                let outer = scope.remove("loop");
                let count = values.len();
                for (index, value) in values.into_iter().enumerate() {
                    scope.insert(name.clone(), value);
                    let state = HashMap::from([
                        ("index".to_string(), Value::Int(index as i64 + 1)),
                        ("last".to_string(), Value::Bool(index + 1 == count)),
                    ]);
                    scope.insert("loop".to_string(), Value::Map(state));
                    render(body, scope, out);
                }
                scope.remove(name);
                match outer {
                    Some(value) => scope.insert("loop".to_string(), value),
                    None => scope.remove("loop"),
                };
            }
        }
    }
}

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_string())
}

fn map<const COUNT: usize>(fields: [(&str, Value); COUNT]) -> Scope {
    fields
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect()
}

fn make_page(rng: &mut Rng, number: usize) -> Scope {
    let names = [
        "kettle", "lamp", "desk", "chair", "rug", "clock", "shelf", "mirror",
    ];
    let tags = ["new", "sale", "oak & ash", "<limited>"];
    let links = ["home", "shop", "help", "about us"]
        .iter()
        .enumerate()
        .map(|(index, name)| {
            Value::Map(map([
                (
                    "url",
                    Value::Text(format!("/{}/?a=1&b=2", name.replace(' ', "-"))),
                ),
                ("text", text(name)),
                ("active", Value::Bool(index == number % 4)),
            ]))
        })
        .collect();
    let items = (0..50)
        .map(|_| {
            let r = rng.next();
            let name = format!("{} \"{}\"", names[(r % 8) as usize], r % 90);
            let price = format!("{}.{:02}", r % 300, r / 300 % 100);
            let chosen = (0..r % 4).map(|offset| text(tags[((r + offset) % 4) as usize]));
            let mut item = map([
                ("name", Value::Text(name)),
                ("price", Value::Text(price)),
                ("stock", Value::Int((r / 7 % 40 - 8).max(0))),
                ("tags", Value::List(chosen.collect())),
            ]);
            if r % 3 == 0 {
                item.insert("note".to_string(), text("it's <b>popular</b>"));
            }
            Value::Map(item)
        })
        .collect();
    let mut page = map([
        ("title", Value::Text(format!("Offers & deals {number}"))),
        ("shop", Value::Map(map([("name", text("Corner Shop"))]))),
        ("links", Value::List(links)),
        ("items", Value::List(items)),
        (
            "footer",
            Value::Text(format!("<small>Page {number}</small>")),
        ),
    ]);
    if number % 3 != 0 {
        let messages = vec![Value::Int(1), Value::Int(number as i64)];
        let user = map([
            ("name", Value::Text(format!("Ann O'Neil {number}"))),
            ("messages", Value::List(messages)),
        ]);
        page.insert("user".to_string(), Value::Map(user));
    }
    page
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 131 };
    let mut pages: Vec<Scope> = (0..20).map(|number| make_page(&mut rng, number)).collect();
    // Jinja drops the last newline of a template.
    let mut parser = Parser {
        tokens: tokenize(TEMPLATE.trim_end()),
        at: 0,
    };
    let template = parser.parts();
    let mut bytes = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        let mut html = String::new();
        render(&template, &mut pages[turn % 20], &mut html);
        bytes += html.len();
        if turn < 20 {
            for byte in html.bytes() {
                checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
            }
        }
    }
    println!("template_page pages={count} bytes={bytes} checksum={checksum}");
}
