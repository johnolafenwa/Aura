//! Matches enum values that hold whole objects.
struct Order {
    item: usize,
    amount: i64,
    note: String,
}

enum Change {
    Placed(Order),
    Cancelled(usize),
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut changes = Vec::new();
    let mut seed = 17;
    for _ in 0..n {
        seed = step(seed);
        if seed % 5 == 0 {
            changes.push(Change::Cancelled((seed % 100) as usize));
        } else {
            changes.push(Change::Placed(Order {
                item: (seed % 100) as usize,
                amount: seed / 128 % 20,
                note: format!("o{}", seed % 10),
            }));
        }
    }
    let mut stock = vec![0; 100];
    let mut letters = 0;
    for _ in 0..4 {
        for change in &changes {
            match change {
                Change::Placed(order) => {
                    stock[order.item] += order.amount;
                    letters += order.note.len();
                }
                Change::Cancelled(item) => stock[*item] /= 2,
            }
        }
    }
    println!(
        "enum_object_payload n={n} total={} letters={letters}",
        stock.iter().sum::<i64>()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
