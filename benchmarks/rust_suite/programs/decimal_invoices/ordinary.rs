//! Adds up invoices in exact decimals, with a discount and tax rounded on every line.
use bigdecimal::{BigDecimal, RoundingMode};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Totals {
    net: BigDecimal,
    tax: BigDecimal,
    gross: BigDecimal,
}

fn cents(value: i64) -> BigDecimal {
    BigDecimal::from(value) / BigDecimal::from(100)
}

fn add_invoice(totals: &mut Totals, lines: i64, rate: &BigDecimal, rng: &mut Rng) {
    let mut net = BigDecimal::from(0);
    for _ in 0..lines {
        let price = cents(99 + rng.next() % 100000);
        let quantity = BigDecimal::from(1 + rng.next() % 12);
        let discount = BigDecimal::from(1) - cents(rng.next() % 30);
        net += (price * quantity * discount).with_scale_round(2, RoundingMode::HalfEven);
    }
    let tax = (&net * rate).with_scale_round(2, RoundingMode::HalfEven);
    totals.net += &net;
    totals.tax += &tax;
    totals.gross += net + tax;
}

fn main() {
    let invoices: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 107 };
    let rates: Vec<BigDecimal> = ["0.19", "0.07", "0.0825"]
        .iter()
        .map(|text| text.parse().unwrap())
        .collect();
    let mut totals: Vec<Totals> = rates
        .iter()
        .map(|_| Totals {
            net: BigDecimal::from(0),
            tax: BigDecimal::from(0),
            gross: BigDecimal::from(0),
        })
        .collect();
    for invoice in 0..invoices {
        let kind = invoice % 3;
        let lines = 1 + rng.next() % 9;
        add_invoice(&mut totals[kind], lines, &rates[kind], &mut rng);
    }
    let parts: Vec<String> = totals
        .iter()
        .map(|total| format!("{:.2}/{:.2}/{:.2}", total.net, total.tax, total.gross))
        .collect();
    println!(
        "decimal_invoices invoices={invoices} totals={}",
        parts.join(",")
    );
}
