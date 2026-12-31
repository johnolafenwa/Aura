//! Appends to a list held inside an enum value.
enum Column {
    Whole(Vec<i64>),
    Text(Vec<String>),
}

fn add(column: &mut Column, number: i64) {
    match column {
        Column::Whole(values) => values.push(number),
        Column::Text(values) => values.push(number.to_string()),
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut whole = Column::Whole(Vec::new());
    let mut text = Column::Text(Vec::new());
    for i in 0..n {
        add(&mut whole, i * 3 % 1000);
        if i % 4 == 0 {
            add(&mut text, i);
        }
    }
    let mut total = 0;
    let mut letters = 0;
    if let Column::Whole(values) = &whole {
        total = values.iter().sum::<i64>();
    }
    if let Column::Text(values) = &text {
        letters = values.iter().map(|value| value.len()).sum();
    }
    println!("enum_list_payload_write n={n} total={total} letters={letters}");
}
