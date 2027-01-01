//! Calls a trait method on a list that mixes two classes.
trait Priced {
    fn price(&self) -> i64;
}

struct Book {
    pages: i64,
    title: String,
}

struct Coffee {
    shots: i64,
}

impl Priced for Book {
    fn price(&self) -> i64 {
        500 + self.pages * 2 + self.title.len() as i64
    }
}

impl Priced for Coffee {
    fn price(&self) -> i64 {
        300 + self.shots * 75
    }
}

enum Item {
    Book(Book),
    Coffee(Coffee),
}

impl Priced for Item {
    fn price(&self) -> i64 {
        match self {
            Item::Book(book) => book.price(),
            Item::Coffee(coffee) => coffee.price(),
        }
    }
}

fn total<T: Priced>(items: &[T]) -> i64 {
    items.iter().map(|item| item.price()).sum()
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut items = Vec::new();
    let mut seed = 19;
    for _ in 0..n {
        seed = step(seed);
        items.push(if seed % 2 == 0 {
            Item::Book(Book {
                pages: seed % 400,
                title: format!("t{}", seed % 50),
            })
        } else {
            Item::Coffee(Coffee { shots: seed % 4 })
        });
    }
    let mut sum = 0;
    for _ in 0..5 {
        sum += total(&items);
    }
    println!("union_of_objects n={n} total={sum}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
