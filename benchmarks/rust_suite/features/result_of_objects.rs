//! Returns objects or text errors from a function.
struct Order {
    item: String,
    count: i64,
}

fn make_order(number: i64) -> Result<Order, String> {
    if number % 10 == 3 {
        return Err(format!("order {number} has no item"));
    }
    Ok(Order {
        item: format!("item{}", number % 50),
        count: number % 7,
    })
}

fn price(number: i64) -> Result<i64, String> {
    let order = make_order(number)?;
    Ok(order.count * 5 + order.item.len() as i64)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut errors = 0;
    for i in 0..n {
        match price(i) {
            Ok(value) => total += value,
            Err(message) => errors += message.len(),
        }
    }
    println!("result_of_objects n={n} total={total} errors={errors}");
}
