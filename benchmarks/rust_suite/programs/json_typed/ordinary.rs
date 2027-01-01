//! Decodes order messages with serde_json into records that own their text.
use serde::Deserialize;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn message(rng: &mut Rng, id: usize) -> String {
    let cities = ["Lagos", "Paris", "Austin", "Zürich", "Osaka", "Lima"];
    let tags = ["new", "sale", "fragile", "gift", "bulk"];
    let r = rng.next();
    let city = cities[(r % 6) as usize];
    let email = if r % 5 != 0 {
        format!("\"user{}@example.com\"", r % 9999)
    } else {
        "null".to_string()
    };
    let items: Vec<String> = (0..1 + r % 7)
        .map(|_| {
            let s = rng.next();
            format!(
                r#"{{"sku":"SKU-{}","quantity":{},"price":{}.{:02},"tags":["{}","{}"]}}"#,
                s % 100000,
                s % 9 + 1,
                s % 500,
                s % 4 * 25,
                tags[(s % 5) as usize],
                tags[(s / 5 % 5) as usize]
            )
        })
        .collect();
    let note = if r % 3 == 0 {
        r#"leave at the \"back\" door\n"#
    } else {
        "call when you arrive at the building"
    };
    format!(
        r#"{{"id":{id},"paid":{},"customer":{{"id":{},"name":"Customer {}","email":{email},"address":{{"street":"{} Main Street","city":"{city}","zip":"{}"}}}},"items":[{}],"note":"{note}"}}"#,
        r % 2 == 0,
        r % 100000,
        r % 977,
        r % 300,
        r % 90000 + 10000,
        items.join(",")
    )
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct Address {
    street: String,
    city: String,
    zip: String,
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct Customer {
    id: i64,
    name: String,
    email: Option<String>,
    address: Address,
}

#[derive(Deserialize)]
struct Item {
    sku: String,
    quantity: i64,
    price: f64,
    tags: Vec<String>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct Order {
    id: i64,
    paid: bool,
    customer: Customer,
    items: Vec<Item>,
    note: String,
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 97 };
    let messages: Vec<String> = (0..1000).map(|id| message(&mut rng, id)).collect();
    let mut bytes = 0;
    let mut paid = 0;
    let mut quantity = 0;
    let mut value = 0.0;
    let mut text_bytes = 0;
    let mut emails = 0;
    for turn in 0..count {
        let text = &messages[turn % 1000];
        bytes += text.len();
        let order: Order = serde_json::from_str(text).unwrap();
        paid += i64::from(order.paid);
        emails += i64::from(order.customer.email.is_some());
        text_bytes += order.note.len() + order.customer.address.city.len();
        for item in &order.items {
            quantity += item.quantity;
            value += item.price * item.quantity as f64;
            text_bytes += item.sku.len();
            text_bytes += item.tags.iter().map(|tag| tag.len()).sum::<usize>();
        }
    }
    println!(
        "json_typed orders={count} bytes={bytes} paid={paid} emails={emails} quantity={quantity} value={value:.2} text={text_bytes}"
    );
}
