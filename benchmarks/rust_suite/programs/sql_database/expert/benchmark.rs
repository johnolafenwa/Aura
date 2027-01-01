//! The benchmark of the specification: an order database.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::check;
use crate::database::Database;
use crate::error::Result;
use crate::value::print_integer;

const WORDS: [&str; 8] = [
    "red", "blue", "green", "small", "large", "round", "flat", "heavy",
];
const CITIES: [&str; 8] = [
    "paris", "lagos", "tokyo", "lima", "oslo", "cairo", "quito", "perth",
];

const TABLES: [&str; 7] = [
    "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, city TEXT, balance DECIMAL NOT NULL DEFAULT 0, email TEXT UNIQUE);",
    "CREATE TABLE products (id INTEGER PRIMARY KEY, sku TEXT NOT NULL UNIQUE, category TEXT, price DECIMAL NOT NULL, stock INTEGER CHECK (stock >= 0));",
    "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer INTEGER NOT NULL, day INTEGER NOT NULL, status TEXT NOT NULL, total DECIMAL);",
    "CREATE TABLE items (id INTEGER PRIMARY KEY, order_id INTEGER NOT NULL, product INTEGER NOT NULL, qty INTEGER NOT NULL, price DECIMAL NOT NULL);",
    "CREATE INDEX products_category ON products (category);",
    "CREATE INDEX orders_customer ON orders (customer, day);",
    "CREATE INDEX items_order ON items (order_id);",
];

const REPORTS: [&str; 8] = [
    "SELECT c.city, COUNT(*) AS orders, SUM(o.total) AS revenue FROM orders o JOIN customers c ON c.id = o.customer GROUP BY c.city ORDER BY revenue DESC;",
    "SELECT p.category, SUM(i.qty) AS units, SUM(i.qty * i.price) AS revenue, COUNT(DISTINCT i.order_id) FROM items i JOIN products p ON p.id = i.product GROUP BY p.category HAVING SUM(i.qty) > 10 ORDER BY 1;",
    "SELECT p.id, p.sku, COUNT(i.id) FROM products p LEFT JOIN items i ON i.product = p.id AND i.qty >= 4 GROUP BY p.id ORDER BY 3 DESC, 1 LIMIT 10;",
    "SELECT day / 30 AS month, COUNT(*), AVG(total), MAX(total) FROM orders WHERE status = 'paid' GROUP BY month ORDER BY month;",
    "SELECT t.city, MAX(t.spent), COUNT(*) FROM (SELECT c.id AS id, c.city AS city, SUM(o.total) AS spent FROM customers c JOIN orders o ON o.customer = c.id GROUP BY c.id) t WHERE t.spent > (SELECT AVG(total) FROM orders) GROUP BY t.city ORDER BY t.city;",
    "SELECT DISTINCT UPPER(SUBSTR(name, 1, 4)) || '-' || city AS tag FROM customers WHERE name LIKE '%r%d%' ORDER BY tag LIMIT 20;",
    "SELECT id FROM customers WHERE id NOT IN (SELECT customer FROM orders) UNION SELECT id FROM customers WHERE balance > 5000 ORDER BY 1 LIMIT 50;",
    "SELECT CASE WHEN total < 100 THEN 'small' WHEN total < 500 THEN 'medium' ELSE 'large' END AS size, COUNT(*), SUM(total) FROM orders GROUP BY size ORDER BY size;",
];

struct Random {
    state: i64,
}

impl Random {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Session {
    database: Database,
    statements: u64,
    rows: u64,
    checksum: u64,
    /// The next statement and what the last one printed. Both reuse their
    /// memory.
    sql: Vec<u8>,
    output: Vec<u8>,
}

/// Appends parts of a statement. A number stands for its digits.
macro_rules! sql {
    ($out:expr, $($part:expr),* $(,)?) => {{
        $(Part::append_to(&$part, &mut $out);)*
    }};
}

trait Part {
    fn append_to(&self, out: &mut Vec<u8>);
}

impl Part for &str {
    fn append_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.as_bytes());
    }
}

impl Part for i64 {
    fn append_to(&self, out: &mut Vec<u8>) {
        print_integer(*self, out);
    }
}

impl Session {
    /// Runs the statement in `sql` and empties it.
    fn run(&mut self) -> Result<()> {
        self.output.clear();
        let result = self.database.execute(&self.sql, &mut self.output);
        self.sql.clear();
        self.checksum = self.output.iter().fold(self.checksum, |hash, &byte| {
            (hash ^ byte as u64).wrapping_mul(1099511628211)
        });
        self.statements += 1;
        self.rows += result?;
        Ok(())
    }

    fn run_text(&mut self, sql: &str) -> Result<()> {
        sql!(self.sql, sql);
        self.run()
    }

    /// Runs `INSERT`s of ten rows each.
    fn insert_all(
        &mut self,
        insert: &str,
        count: i64,
        mut values: impl FnMut(i64, &mut Vec<u8>),
    ) -> Result<()> {
        for first in (1..=count).step_by(10) {
            sql!(self.sql, insert);
            for id in first..=count.min(first + 9) {
                sql!(self.sql, if id == first { " " } else { ", " });
                values(id, &mut self.sql);
            }
            self.run()?;
        }
        Ok(())
    }
}

/// Runs the benchmark and returns its result line.
pub fn run(orders: i64, directory: &Path) -> Result<String> {
    for name in ["data.db", "data.wal"] {
        match fs::remove_file(directory.join(name)) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    let customers = orders / 10 + 10;
    let products = orders / 20 + 20;
    let mut random = Random { state: 97 };
    let mut session = Session {
        database: Database::open(directory)?,
        statements: 0,
        rows: 0,
        checksum: 14695981039346656037,
        sql: Vec::new(),
        output: Vec::new(),
    };
    for sql in TABLES {
        session.run_text(sql)?;
    }

    session.run_text("BEGIN")?;
    session.insert_all(
        "INSERT INTO customers (id, name, city, email) VALUES",
        customers,
        |id, sql| {
            let r = random.next();
            let (first, second) = (pick(&WORDS, r), pick(&WORDS, r / 8));
            let city = pick(&CITIES, r / 64);
            sql!(
                *sql,
                "(",
                id,
                ", '",
                first,
                " ",
                second,
                "', '",
                city,
                "', 'user",
                id,
                "@example.com')"
            );
        },
    )?;
    session.insert_all("INSERT INTO products VALUES", products, |id, sql| {
        let r = random.next();
        let category = pick(&WORDS, r / 7);
        let (units, cents, stock) = (r % 90 + 10, r / 90 % 90 + 10, r / 8100 % 500 + 500);
        sql!(
            *sql,
            "(",
            id,
            ", 'sku-",
            r % 100000,
            "-",
            id,
            "', '",
            category,
            "', ",
            units,
            ".",
            cents,
            ", ",
            stock,
            ")"
        );
    })?;
    session.run_text("COMMIT")?;

    for order in 1..=orders {
        place_order(
            &mut session,
            &mut random,
            order,
            orders,
            customers,
            products,
        )?;
        if order == orders / 2 {
            session.run_text("CHECKPOINT")?;
        }
    }
    for k in 0..orders / 2 {
        let r = random.next();
        lookup(k, r, orders, customers, &mut session.sql);
        session.run()?;
    }
    for sql in REPORTS {
        session.run_text(sql)?;
    }

    let quarter = orders / 4;
    sql!(session.sql, "DELETE FROM items WHERE order_id <= ", quarter);
    session.run()?;
    sql!(session.sql, "DELETE FROM orders WHERE id <= ", quarter);
    session.run()?;
    session.run_text("CREATE INDEX items_product ON items (product, qty)")?;

    let pages = session.database.pager().page_count();
    let frames = session.database.pager().frame_count();
    session.database = Database::open(directory)?;
    check::check(&session.database)?;
    session.run_text("SELECT COUNT(*), SUM(total) FROM orders")?;
    session.run_text("SELECT product, SUM(qty) FROM items WHERE product <= 20 GROUP BY product")?;

    let Session {
        statements,
        rows,
        checksum,
        ..
    } = session;
    Ok(format!(
        "sql_database orders={orders} statements={statements} rows={rows} pages={pages} frames={frames} checksum={checksum}"
    ))
}

fn pick(list: &[&'static str; 8], number: i64) -> &'static str {
    list[(number % 8) as usize]
}

/// One transaction: an order, its lines, the stock and the balance.
fn place_order(
    session: &mut Session,
    random: &mut Random,
    order: i64,
    orders: i64,
    customers: i64,
    products: i64,
) -> Result<()> {
    let customer = random.next() % customers + 1;
    let day = order * 365 / orders;
    let lines = random.next() % 4 + 1;
    session.run_text("BEGIN")?;
    sql!(
        session.sql,
        "INSERT INTO orders VALUES (",
        order,
        ", ",
        customer,
        ", ",
        day,
        ", 'new', NULL)"
    );
    session.run()?;
    for _ in 0..lines {
        let product = random.next() % products + 1;
        let quantity = random.next() % 5 + 1;
        sql!(
            session.sql,
            "INSERT INTO items (order_id, product, qty, price) SELECT ",
            order,
            ", id, ",
            quantity,
            ", price FROM products WHERE id = ",
            product
        );
        session.run()?;
        sql!(
            session.sql,
            "UPDATE products SET stock = CASE WHEN stock >= ",
            quantity,
            " THEN stock - ",
            quantity,
            " ELSE stock + 500 END WHERE id = ",
            product
        );
        session.run()?;
    }
    sql!(
        session.sql,
        "UPDATE orders SET total = (SELECT SUM(qty * price) FROM items WHERE order_id = ",
        order,
        "), status = 'paid' WHERE id = ",
        order
    );
    session.run()?;
    sql!(
        session.sql,
        "UPDATE customers SET balance = balance + (SELECT total FROM orders WHERE id = ",
        order,
        ") WHERE id = ",
        customer
    );
    session.run()?;
    session.run_text(if order % 20 == 0 {
        "ROLLBACK"
    } else {
        "COMMIT"
    })
}

/// Appends the `k`th of the short statements after the orders.
fn lookup(k: i64, r: i64, orders: i64, customers: i64, sql: &mut Vec<u8>) {
    match k % 5 {
        0 => sql!(
            *sql, "SELECT name, city, balance FROM customers WHERE email = 'user",
            r % customers + 1, "@example.com'"
        ),
        1 => {
            let day = r / 1000 % 300;
            sql!(
                *sql, "SELECT o.id, o.day, o.total FROM orders o WHERE o.customer = ",
                r % customers + 1, " AND o.day BETWEEN ", day, " AND ", day + 60,
                " ORDER BY o.total DESC, o.id LIMIT 5"
            )
        }
        2 => sql!(
            *sql, "SELECT o.id, p.sku, i.qty * i.price AS amount FROM orders o JOIN items i ON i.order_id = o.id JOIN products p ON p.id = i.product WHERE o.id = ",
            r % orders + 1, " ORDER BY amount, p.sku"
        ),
        3 if k % 25 == 3 => sql!(
            *sql, "SELECT COUNT(*), MIN(price), MAX(price), AVG(price) FROM products WHERE category = '",
            pick(&WORDS, r), "' AND price > ", r / 8 % 90 + 10
        ),
        3 => sql!(*sql, "SELECT status, total FROM orders WHERE id = ", r % orders + 1),
        _ => sql!(
            *sql, "UPDATE customers SET city = '", pick(&CITIES, r), "' WHERE id = ",
            r / 8 % customers + 1, " AND balance > 0"
        ),
    }
}
