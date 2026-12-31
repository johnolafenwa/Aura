//! Parses SQL queries with sqlparser and prints them back, reusing the token
//! list and the output string.
use sqlparser::ast::{SetExpr, Statement};
use sqlparser::dialect::GenericDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Tokenizer;
use std::fmt::Write;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn condition(rng: &mut Rng) -> String {
    let r = rng.next();
    let n = r / 8 % 1000;
    match r % 8 {
        0 => format!(
            "o.total > {n}.{} and not (c.age between 18 and {})",
            n % 90 + 10,
            n % 60 + 20
        ),
        1 => format!("c.name like 'O''Neil{n}%'"),
        2 => format!("o.status in ('new', 'paid', 'sent{n}')"),
        3 => "c.deleted_at is null".to_string(),
        4 => format!(
            "(o.total * 2 - o.discount / {} >= -{n} or o.vip != 0)",
            n + 1
        ),
        5 => format!("o.region not in (select id from regions where size < {n} and open = 1)"),
        6 => format!("c.email is not null and c.score+{n} <= o.total % 7"),
        _ => format!("c.city not like 'San%' and  o.id <> {n}"),
    }
}

fn query(rng: &mut Rng) -> String {
    let r = rng.next();
    let conditions: Vec<String> = (0..1 + r % 5).map(|_| condition(rng)).collect();
    let joined = conditions.join(if r % 7 == 0 { " or " } else { " and " });
    let distinct = if r % 4 == 0 { "distinct " } else { "" };
    let kind = ["join", "left join", "inner join"][(r % 3) as usize];
    let mut text = format!(
        "select {distinct}c.id, c.name as customer, count(*) as orders,\n  sum(o.total * (1 - o.discount)) as revenue, case when c.age > {} then 'senior' when c.age is null then '?' else lower(c.segment) end as segment\nfrom customers as c {kind} orders as o on c.id = o.customer_id\nwhere {joined}",
        r % 80
    );
    if r % 3 != 0 {
        text += &format!(
            "\ngroup by c.id, c.name having count(distinct o.id) > {} order by revenue desc, c.name",
            r % 9
        );
    }
    if r % 2 == 0 {
        text += &format!(" limit {}", r % 500);
    }
    text
}

fn count_joins(statement: &Statement) -> usize {
    let Statement::Query(query) = statement else {
        return 0;
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return 0;
    };
    select.from.iter().map(|table| table.joins.len()).sum()
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 137 };
    let queries: Vec<String> = (0..1000).map(|_| query(&mut rng)).collect();
    let dialect = GenericDialect {};
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut read = 0;
    let mut written = 0;
    let mut joins = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        let sql = &queries[turn % 1000];
        read += sql.len();
        tokens.clear();
        Tokenizer::new(&dialect, sql)
            .tokenize_with_location_into_buf(&mut tokens)
            .unwrap();
        let mut parser = Parser::new(&dialect).with_tokens_with_locations(tokens);
        let statement = parser.parse_statement().unwrap();
        joins += count_joins(&statement);
        text.clear();
        write!(text, "{statement}").unwrap();
        tokens = parser.into_tokens();
        written += text.len();
        if turn < 1000 {
            for byte in text.bytes() {
                checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
            }
        }
    }
    println!(
        "sql_parse queries={count} read={read} written={written} joins={joins} checksum={checksum}"
    );
}
