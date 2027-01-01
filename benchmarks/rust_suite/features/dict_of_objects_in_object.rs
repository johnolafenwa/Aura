//! A store object adds and changes objects in its own dictionary.
use std::collections::HashMap;

struct Item {
    name: String,
    stock: i64,
}

struct Store {
    items: HashMap<i64, Item>,
    sold: i64,
}

impl Store {
    fn receive(&mut self, code: i64, amount: i64) {
        if let Some(item) = self.items.get_mut(&code) {
            item.stock += amount;
        } else {
            self.items.insert(
                code,
                Item {
                    name: format!("item{code}"),
                    stock: amount,
                },
            );
        }
    }

    fn sell(&mut self, code: i64) -> bool {
        let Some(item) = self.items.get_mut(&code) else {
            return false;
        };
        if item.stock == 0 {
            return false;
        }
        item.stock -= 1;
        self.sold += 1;
        true
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let codes = n / 5 + 1;
    let mut seed = 61;
    let mut store = Store {
        items: HashMap::new(),
        sold: 0,
    };
    let mut refused = 0;
    for _ in 0..n {
        seed = step(seed);
        store.receive(seed % codes, seed % 3);
        seed = step(seed);
        if !store.sell(seed % codes) {
            refused += 1;
        }
    }
    let left: i64 = store.items.values().map(|item| item.stock).sum();
    let letters: usize = store.items.values().map(|item| item.name.len()).sum();
    println!(
        "dict_of_objects_in_object n={n} sold={} refused={refused} left={left} letters={letters}",
        store.sold
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
