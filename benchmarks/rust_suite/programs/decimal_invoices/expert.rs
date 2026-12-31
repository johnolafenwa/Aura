//! Adds up invoices as whole numbers of cents, with a discount and tax rounded on every line.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Divides and rounds a tie to the even result. `value` is not negative.
fn divide(value: i64, by: i64) -> i64 {
    let (whole, rest) = (value / by, value % by);
    whole + (rest * 2 > by || (rest * 2 == by && whole % 2 == 1)) as i64
}

fn text(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

fn main() {
    let invoices: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 107 };
    let rates = [1900, 700, 825];
    let mut totals = [(0i64, 0i64); 3];
    for invoice in 0..invoices {
        let kind = invoice % 3;
        let lines = 1 + rng.next() % 9;
        let mut net = 0;
        for _ in 0..lines {
            let price = 99 + rng.next() % 100000;
            let quantity = 1 + rng.next() % 12;
            let discount = 100 - rng.next() % 30;
            net += divide(price * quantity * discount, 100);
        }
        totals[kind].0 += net;
        totals[kind].1 += divide(net * rates[kind], 10000);
    }
    let parts: Vec<String> = totals
        .iter()
        .map(|&(net, tax)| format!("{}/{}/{}", text(net), text(tax), text(net + tax)))
        .collect();
    println!(
        "decimal_invoices invoices={invoices} totals={}",
        parts.join(",")
    );
}
