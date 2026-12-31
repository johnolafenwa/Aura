//! A bank object passes each call on to the account and its history.
struct History {
    entries: Vec<i64>,
}

impl History {
    fn add(&mut self, amount: i64) {
        if self.entries.len() == 32 {
            self.entries.clear();
        }
        self.entries.push(amount);
    }
}

struct Account {
    balance: i64,
    history: History,
}

impl Account {
    fn pay(&mut self, amount: i64) -> bool {
        if self.balance + amount < 0 {
            return false;
        }
        self.balance += amount;
        self.history.add(amount);
        true
    }
}

struct Bank {
    accounts: Vec<Account>,
}

impl Bank {
    fn transfer(&mut self, source: usize, target: usize, amount: i64) -> bool {
        if !self.accounts[source].pay(-amount) {
            return false;
        }
        self.accounts[target].pay(amount)
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut bank = Bank {
        accounts: Vec::new(),
    };
    for _ in 0..1000 {
        bank.accounts.push(Account {
            balance: 500,
            history: History {
                entries: Vec::new(),
            },
        });
    }
    let mut seed = 37;
    let mut refused = 0;
    for _ in 0..n {
        seed = step(seed);
        if !bank.transfer(
            (seed % 1000) as usize,
            (seed / 1024 % 1000) as usize,
            seed % 300,
        ) {
            refused += 1;
        }
    }
    let mut total = 0;
    let mut kept = 0;
    for account in &bank.accounts {
        total += account.balance;
        kept += account.history.entries.iter().sum::<i64>().rem_euclid(97);
    }
    println!("object_delegating_calls n={n} refused={refused} total={total} kept={kept}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
