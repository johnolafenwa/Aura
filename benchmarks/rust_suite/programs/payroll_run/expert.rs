// Works out a month's pay for salaried, hourly and commission staff, in cents.
// Names and departments are numbers, all hours and sales share one list, and
// the report is written into one buffer.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

const FIRST: [&str; 8] = [
    "Ada", "Bola", "Chen", "Dara", "Emeka", "Freya", "Goran", "Hana",
];
const LAST: [&str; 7] = [
    "Okafor", "Smith", "Ito", "Garcia", "Novak", "Haddad", "Larsen",
];
const DEPARTMENTS: [&str; 6] = [
    "Sales",
    "Support",
    "Research",
    "Finance",
    "Operations",
    "Legal",
];

#[derive(Clone, Copy)]
enum Pay {
    Salary {
        annual: i32,
    },
    /// Four weeks of hours, from `start`.
    Hourly {
        rate: i32,
        start: u32,
    },
    Commission {
        base: i32,
        percent: u8,
        count: u8,
        start: u32,
    },
}

#[derive(Clone, Copy)]
struct Employee {
    pay: Pay,
    name: u8,
    department: u8,
}

#[derive(Default, Clone, Copy)]
struct Total {
    people: i64,
    gross: i64,
    net: i64,
}

fn make_employee(rng: &mut Rng, amounts: &mut Vec<i32>) -> Employee {
    let first = rng.next() % 8;
    let last = rng.next() % 7;
    let department = (rng.next() % 6) as u8;
    let start = amounts.len() as u32;
    let pay = match rng.next() % 3 {
        0 => Pay::Salary {
            annual: (2400000 + rng.next() % 9000000) as i32,
        },
        1 => {
            let rate = (1200 + rng.next() % 4000) as i32;
            amounts.extend((0..4).map(|_| (20 + rng.next() % 35) as i32));
            Pay::Hourly { rate, start }
        }
        _ => {
            let base = (100000 + rng.next() % 100000) as i32;
            let percent = (2 + rng.next() % 9) as u8;
            let count = (rng.next() % 12) as u8;
            amounts.extend((0..count).map(|_| (1000 + rng.next() % 900000) as i32));
            Pay::Commission {
                base,
                percent,
                count,
                start,
            }
        }
    };
    Employee {
        pay,
        name: (first * 7 + last) as u8,
        department,
    }
}

fn gross_pay(pay: Pay, amounts: &[i32]) -> i64 {
    match pay {
        Pay::Salary { annual } => annual as i64 / 12,
        Pay::Hourly { rate, start } => {
            let rate = rate as i64;
            let weeks = &amounts[start as usize..start as usize + 4];
            weeks
                .iter()
                .map(|&hours| {
                    let hours = hours as i64;
                    rate * hours.min(40) + rate * (hours - 40).max(0) * 3 / 2
                })
                .sum()
        }
        Pay::Commission {
            base,
            percent,
            count,
            start,
        } => {
            // A sale is below a million, so each product fits in 32 bits.
            let sales = &amounts[start as usize..start as usize + count as usize];
            let percent = percent as u32;
            base as i64
                + sales
                    .iter()
                    .map(|&sale| (sale as u32 * percent / 100) as i64)
                    .sum::<i64>()
        }
    }
}

fn tax_due(taxable: i64) -> i64 {
    let band =
        |lower: i64, limit: i64, percent: i64| (taxable.min(limit) - lower).max(0) * percent / 100;
    band(100000, 400000, 20) + band(400000, 1000000, 40) + band(1000000, i64::MAX, 45)
}

const PAIRS: [[u8; 2]; 100] = {
    let mut pairs = [[0; 2]; 100];
    let mut i = 0;
    while i < 100 {
        pairs[i] = [b'0' + (i / 10) as u8, b'0' + (i % 10) as u8];
        i += 1;
    }
    pairs
};

/// Writes `value` so that it ends before `end`, and returns where it starts.
fn write_number(line: &mut [u8], mut end: usize, mut value: u64) -> usize {
    while value >= 100 {
        end -= 2;
        line[end..end + 2].copy_from_slice(&PAIRS[(value % 100) as usize]);
        value /= 100;
    }
    if value >= 10 {
        end -= 2;
        line[end..end + 2].copy_from_slice(&PAIRS[value as usize]);
    } else {
        end -= 1;
        line[end] = b'0' + value as u8;
    }
    end
}

const ROOM: usize = 96;

/// Appends a space and an amount, padded on the left to `width`.
fn write_money(line: &mut [u8; ROOM], at: usize, width: usize, cents: i64) -> usize {
    // No pay is negative or takes more than 20 digits.
    let mut digits = [b' '; 32];
    let cents = cents as u64;
    digits[30..].copy_from_slice(&PAIRS[(cents % 100) as usize]);
    digits[29] = b'.';
    let start = write_number(&mut digits, 29, cents / 100).min(32 - width) - 1;
    let size = 32 - start;
    line[at..at + size].copy_from_slice(&digits[start..]);
    at + size
}

fn money(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

fn main() {
    let count: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 43 };
    let mut amounts = Vec::new();
    let staff: Vec<Employee> = (0..count)
        .map(|_| make_employee(&mut rng, &mut amounts))
        .collect();
    // Every full name, padded to 14.
    let names: Vec<[u8; 14]> = FIRST
        .iter()
        .flat_map(|first| LAST.iter().map(move |last| format!("{first} {last}")))
        .map(|name| std::array::from_fn(|i| *name.as_bytes().get(i).unwrap_or(&b' ')))
        .collect();
    let mut text: Vec<u8> = Vec::with_capacity(count * 70);
    let mut totals = [Total::default(); 6];
    let mut line = [b' '; ROOM];
    for (id, employee) in staff.iter().enumerate() {
        let gross = gross_pay(employee.pay, &amounts);
        let pension = gross * 5 / 100;
        let tax = tax_due(gross - pension);
        let net = gross - pension - tax;
        let mut at = 6;
        if id < 1000000 {
            line[..2].copy_from_slice(&PAIRS[id / 10000]);
            line[2..4].copy_from_slice(&PAIRS[id / 100 % 100]);
            line[4..6].copy_from_slice(&PAIRS[id % 100]);
        } else {
            let digits = id.to_string();
            at = digits.len();
            line[..at].copy_from_slice(digits.as_bytes());
        }
        line[at] = b' ';
        line[at + 1..at + 15].copy_from_slice(&names[employee.name as usize]);
        at = write_money(&mut line, at + 15, 10, gross);
        at = write_money(&mut line, at, 9, pension);
        at = write_money(&mut line, at, 10, tax);
        at = write_money(&mut line, at, 10, net);
        line[at] = b'\n';
        text.extend_from_slice(&line[..at + 1]);
        let total = &mut totals[employee.department as usize];
        total.people += 1;
        total.gross += gross;
        total.net += net;
    }
    text.pop();
    let gross: i64 = totals.iter().map(|total| total.gross).sum();
    let net: i64 = totals.iter().map(|total| total.net).sum();
    let people: i64 = totals.iter().map(|total| total.people).sum();
    assert_eq!(people, count as i64);
    let best = (0..6).max_by_key(|&i| totals[i].gross).unwrap();
    println!(
        "payroll_run employees={count} gross={} net={} best={} best_gross={} text={}",
        money(gross),
        money(net),
        DEPARTMENTS[best],
        money(totals[best].gross),
        std::hint::black_box(&text).len()
    );
}
