//! Collects different cards, each a copy class with an enum inside.
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Suit {
    Clubs,
    Hearts,
    Spades,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Card {
    suit: Suit,
    rank: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let ranks = n / 6 + 1;
    let mut seed = 113;
    let mut cards = HashSet::new();
    for _ in 0..n {
        seed = step(seed);
        let suit = match seed / 4096 % 3 {
            0 => Suit::Clubs,
            1 => Suit::Hearts,
            _ => Suit::Spades,
        };
        cards.insert(Card {
            suit,
            rank: seed % ranks,
        });
    }
    let mut hearts = 0;
    let mut total = 0;
    for card in &cards {
        total += card.rank;
        if card.suit == Suit::Hearts {
            hearts += 1;
        }
    }
    println!(
        "set_of_objects n={n} cards={} hearts={hearts} total={total}",
        cards.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
