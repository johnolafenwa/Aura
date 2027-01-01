//! Decodes order messages with simd-json into records that borrow their text,
//! reusing its buffers.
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
struct Address<'a> {
    #[serde(borrow)]
    street: &'a str,
    #[serde(borrow)]
    city: &'a str,
    #[serde(borrow)]
    zip: &'a str,
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct Customer<'a> {
    id: i64,
    #[serde(borrow)]
    name: &'a str,
    #[serde(borrow)]
    email: Option<&'a str>,
    #[serde(borrow)]
    address: Address<'a>,
}

#[derive(Deserialize)]
struct Item<'a> {
    #[serde(borrow)]
    sku: &'a str,
    quantity: i64,
    price: f64,
    #[serde(borrow)]
    tags: Vec<&'a str>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct Order<'a> {
    id: i64,
    paid: bool,
    #[serde(borrow)]
    customer: Customer<'a>,
    #[serde(borrow)]
    items: Vec<Item<'a>>,
    #[serde(borrow)]
    note: &'a str,
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 97 };
    let messages: Vec<String> = (0..1000).map(|id| message(&mut rng, id)).collect();
    // simd-json unescapes in place, so it needs its own copy of each message.
    let mut buffer = Vec::new();
    let mut scratch = simd_json::Buffers::default();
    let mut bytes = 0;
    let mut paid = 0;
    let mut quantity = 0;
    let mut value = 0.0;
    let mut text_bytes = 0;
    let mut emails = 0;
    for turn in 0..count {
        let text = &messages[turn % 1000];
        bytes += text.len();
        buffer.clear();
        buffer.extend_from_slice(text.as_bytes());
        let order: Order =
            simd_json::serde::from_slice_with_buffers(&mut buffer, &mut scratch).unwrap();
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
