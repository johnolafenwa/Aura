//! Renders a shop page from a Jinja template with minijinja. The page data is
//! converted to its value type once, and every page goes into one buffer.
use minijinja::value::{Serde, Value};
use minijinja::Environment;
use serde::Serialize;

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

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Serialize)]
struct Link {
    url: String,
    text: String,
    active: bool,
}

#[derive(Serialize)]
struct Item {
    name: String,
    price: String,
    stock: i64,
    tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Serialize)]
struct Shop {
    name: String,
}

#[derive(Serialize)]
struct User {
    name: String,
    messages: Vec<i64>,
}

#[derive(Serialize)]
struct Page {
    title: String,
    shop: Shop,
    links: Vec<Link>,
    items: Vec<Item>,
    footer: String,
    user: Option<User>,
}

fn make_page(rng: &mut Rng, number: usize) -> Page {
    let names = [
        "kettle", "lamp", "desk", "chair", "rug", "clock", "shelf", "mirror",
    ];
    let tags = ["new", "sale", "oak & ash", "<limited>"];
    let links = ["home", "shop", "help", "about us"]
        .iter()
        .enumerate()
        .map(|(index, name)| Link {
            url: format!("/{}/?a=1&b=2", name.replace(' ', "-")),
            text: name.to_string(),
            active: index == number % 4,
        })
        .collect();
    let items = (0..50)
        .map(|_| {
            let r = rng.next();
            Item {
                name: format!("{} \"{}\"", names[(r % 8) as usize], r % 90),
                price: format!("{}.{:02}", r % 300, r / 300 % 100),
                stock: (r / 7 % 40 - 8).max(0),
                tags: (0..r % 4)
                    .map(|offset| tags[((r + offset) % 4) as usize].to_string())
                    .collect(),
                note: (r % 3 == 0).then(|| "it's <b>popular</b>".to_string()),
            }
        })
        .collect();
    Page {
        title: format!("Offers & deals {number}"),
        shop: Shop {
            name: "Corner Shop".to_string(),
        },
        links,
        items,
        footer: format!("<small>Page {number}</small>"),
        user: (number % 3 != 0).then(|| User {
            name: format!("Ann O'Neil {number}"),
            messages: vec![1, number as i64],
        }),
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 131 };
    let pages: Vec<Value> = (0..20)
        .map(|number| Value::from(Serde(make_page(&mut rng, number))))
        .collect();
    let mut environment = Environment::new();
    environment.add_template("page.html", TEMPLATE).unwrap();
    let template = environment.get_template("page.html").unwrap();
    let mut html = Vec::new();
    let mut bytes = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        html.clear();
        template
            .render_captured_to(&pages[turn % 20], &mut html)
            .unwrap();
        bytes += html.len();
        if turn < 20 {
            for byte in html.iter().copied() {
                checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
            }
        }
    }
    println!("template_page pages={count} bytes={bytes} checksum={checksum}");
}
