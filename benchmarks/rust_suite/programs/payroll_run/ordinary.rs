// Works out a month's pay for salaried, hourly and commission staff, in cents.
use std::collections::HashMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

enum Pay {
    Salary {
        annual: i64,
    },
    Hourly {
        rate: i64,
        weeks: Vec<i64>,
    },
    Commission {
        base: i64,
        percent: i64,
        sales: Vec<i64>,
    },
}

struct Employee {
    id: i64,
    name: String,
    department: String,
    pay: Pay,
}

struct Payslip {
    gross: i64,
    pension: i64,
    tax: i64,
}

impl Payslip {
    fn net(&self) -> i64 {
        self.gross - self.pension - self.tax
    }
}

#[derive(Default)]
struct Total {
    people: i64,
    gross: i64,
    net: i64,
}

fn make_employee(rng: &mut Rng, id: i64) -> Employee {
    let first = [
        "Ada", "Bola", "Chen", "Dara", "Emeka", "Freya", "Goran", "Hana",
    ];
    let last = [
        "Okafor", "Smith", "Ito", "Garcia", "Novak", "Haddad", "Larsen",
    ];
    let departments = [
        "Sales",
        "Support",
        "Research",
        "Finance",
        "Operations",
        "Legal",
    ];
    let name = format!(
        "{} {}",
        first[rng.next() as usize % 8],
        last[rng.next() as usize % 7]
    );
    let department = departments[rng.next() as usize % 6].to_string();
    let pay = match rng.next() % 3 {
        0 => Pay::Salary {
            annual: 2400000 + rng.next() % 9000000,
        },
        1 => {
            let rate = 1200 + rng.next() % 4000;
            Pay::Hourly {
                rate,
                weeks: (0..4).map(|_| 20 + rng.next() % 35).collect(),
            }
        }
        _ => {
            let base = 100000 + rng.next() % 100000;
            let percent = 2 + rng.next() % 9;
            let count = rng.next() % 12;
            let sales = (0..count).map(|_| 1000 + rng.next() % 900000).collect();
            Pay::Commission {
                base,
                percent,
                sales,
            }
        }
    };
    Employee {
        id,
        name,
        department,
        pay,
    }
}

fn gross_pay(pay: &Pay) -> i64 {
    match pay {
        Pay::Salary { annual } => annual / 12,
        Pay::Hourly { rate, weeks } => {
            let mut total = 0;
            for &hours in weeks {
                total += rate * hours.min(40);
                if hours > 40 {
                    total += rate * (hours - 40) * 3 / 2;
                }
            }
            total
        }
        Pay::Commission {
            base,
            percent,
            sales,
        } => base + sales.iter().map(|sale| sale * percent / 100).sum::<i64>(),
    }
}

fn tax_due(taxable: i64) -> i64 {
    let bands = [(100000, 0), (400000, 20), (1000000, 40)];
    let mut tax = 0;
    let mut lower = 0;
    for (limit, percent) in bands {
        if taxable <= lower {
            return tax;
        }
        tax += (taxable.min(limit) - lower) * percent / 100;
        lower = limit;
    }
    if taxable > lower {
        tax += (taxable - lower) * 45 / 100;
    }
    tax
}

fn make_payslip(employee: &Employee) -> Payslip {
    let gross = gross_pay(&employee.pay);
    let pension = gross * 5 / 100;
    Payslip {
        gross,
        pension,
        tax: tax_due(gross - pension),
    }
}

fn money(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

fn main() {
    let count: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 43 };
    let staff: Vec<Employee> = (0..count).map(|id| make_employee(&mut rng, id)).collect();
    let mut lines = Vec::new();
    let mut totals: HashMap<String, Total> = HashMap::new();
    for employee in &staff {
        let slip = make_payslip(employee);
        lines.push(format!(
            "{:06} {:<14} {:>10} {:>9} {:>10} {:>10}",
            employee.id,
            employee.name,
            money(slip.gross),
            money(slip.pension),
            money(slip.tax),
            money(slip.net())
        ));
        if !totals.contains_key(&employee.department) {
            totals.insert(employee.department.clone(), Total::default());
        }
        let total = totals.get_mut(&employee.department).unwrap();
        total.people += 1;
        total.gross += slip.gross;
        total.net += slip.net();
    }
    let text = lines.join("\n");
    let gross: i64 = totals.values().map(|total| total.gross).sum();
    let net: i64 = totals.values().map(|total| total.net).sum();
    let people: i64 = totals.values().map(|total| total.people).sum();
    assert_eq!(people, count);
    let (best, total) = totals.iter().max_by_key(|(_, total)| total.gross).unwrap();
    println!(
        "payroll_run employees={count} gross={} net={} best={best} best_gross={} text={}",
        money(gross),
        money(net),
        money(total.gross),
        text.len()
    );
}
