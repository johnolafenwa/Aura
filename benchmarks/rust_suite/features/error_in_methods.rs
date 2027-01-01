//! Runs account changes that can fail inside an object.
use std::collections::HashMap;

struct Bank {
    accounts: HashMap<i64, i64>,
    moves: i64,
}

impl Bank {
    fn take(&mut self, account: i64, amount: i64) -> Result<(), String> {
        match self.accounts.get(&account).copied() {
            Some(balance) => {
                if balance < amount {
                    return Err("too little money".to_string());
                }
                *self.accounts.get_mut(&account).unwrap() -= amount;
                Ok(())
            }
            None => Err("no such account".to_string()),
        }
    }

    fn move_money(&mut self, source: i64, target: i64, amount: i64) -> Result<(), String> {
        self.take(source, amount)?;
        *self.accounts.get_mut(&target).unwrap() += amount;
        self.moves += 1;
        Ok(())
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut bank = Bank {
        accounts: (0..200).map(|i| (i, 1000)).collect(),
        moves: 0,
    };
    let mut seed = 23;
    let mut failed = 0;
    for _ in 0..n {
        seed = step(seed);
        if let Err(message) = bank.move_money(seed % 210, seed / 256 % 200, seed / 65536 % 300) {
            failed += message.len();
        }
    }
    println!(
        "error_in_methods n={n} moves={} failed={failed} total={}",
        bank.moves,
        bank.accounts.values().sum::<i64>()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
