//! Updates the fields of objects held in a dictionary.
use std::collections::HashMap;

struct Account {
    owner: String,
    balance: i64,
    moves: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let accounts = n / 10 + 1;
    let mut table = HashMap::new();
    for i in 0..accounts {
        table.insert(
            i,
            Account {
                owner: format!("owner{i}"),
                balance: 100,
                moves: 0,
            },
        );
    }
    let mut seed = 59;
    for _ in 0..n {
        seed = step(seed);
        let key = seed % accounts;
        table.get_mut(&key).unwrap().balance += seed % 21 - 10;
        table.get_mut(&key).unwrap().moves += 1;
    }
    let mut richest = 0;
    let mut total = 0;
    let mut letters = 0;
    for i in 0..accounts {
        let account = &table[&i];
        richest = richest.max(account.balance);
        total += account.balance * (account.moves % 5);
        letters += account.owner.len();
    }
    println!("dict_of_objects n={n} richest={richest} total={total} letters={letters}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
