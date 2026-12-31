//! Works out prices with rules that are functions kept in a list: some check an order, some
//! change its price, and one remembers what it has seen.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
struct Order {
    customer: i64,
    items: i64,
    cents: i64,
    member: bool,
}

struct Rule {
    applies: Box<dyn Fn(&Order) -> bool>,
    price: Box<dyn Fn(i64) -> i64>,
}

fn percent_off(percent: i64) -> Box<dyn Fn(i64) -> i64> {
    Box::new(move |cents| cents * (100 - percent) / 100)
}

fn cents_off(amount: i64) -> Box<dyn Fn(i64) -> i64> {
    Box::new(move |cents| (cents - amount).max(0))
}

fn at_least(cents: i64) -> Box<dyn Fn(&Order) -> bool> {
    Box::new(move |order| order.cents >= cents)
}

fn many_items(count: i64) -> Box<dyn Fn(&Order) -> bool> {
    Box::new(move |order| order.items >= count)
}

fn is_member(order: &Order) -> bool {
    order.member
}

fn make_rules(count: usize, rng: &mut Rng) -> Vec<Rule> {
    let mut rules = vec![Rule {
        applies: Box::new(is_member),
        price: percent_off(5),
    }];
    for i in 0..count {
        let step = rng.next() % 9 + 1;
        if i % 2 == 0 {
            rules.push(Rule {
                applies: at_least(step * 10000),
                price: percent_off(step),
            });
        } else {
            rules.push(Rule {
                applies: many_items(step * 2),
                price: cents_off(step * 25),
            });
        }
    }
    rules
}

fn price_of(order: &Order, rules: &[Rule]) -> i64 {
    let mut cents = order.cents;
    for rule in rules {
        if (rule.applies)(order) {
            cents = (rule.price)(cents);
        }
    }
    cents
}

/// Every tenth order of a customer is free.
fn loyalty_card(customers: usize) -> impl FnMut(i64) -> bool {
    let mut counts = vec![0; customers];
    move |customer| {
        counts[customer as usize] += 1;
        counts[customer as usize] % 10 == 0
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 227 };
    let rules = make_rules(12, &mut rng);
    let mut is_free = loyalty_card(1000);
    let mut full = 0;
    let mut paid = 0;
    let mut free = 0;
    for _ in 0..count {
        let order = Order {
            customer: rng.next() % 1000,
            items: 1 + rng.next() % 20,
            cents: 500 + rng.next() % 100000,
            member: rng.next() % 3 == 0,
        };
        full += order.cents;
        if is_free(order.customer) {
            free += 1;
        } else {
            paid += price_of(&order, &rules);
        }
    }
    println!("price_rules count={count} full={full} paid={paid} free={free}");
}
