//! Parses SQL queries into syntax trees and prints them back in one standard
//! form, giving the same text as the sqlparser crate.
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

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Number,
    Text,
    Symbol,
    End,
}

struct Token {
    kind: Kind,
    text: String,
    /// A word in capitals, to compare with keywords.
    upper: String,
}

fn is_letter(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn tokenize(sql: &str) -> Vec<Token> {
    let data = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let byte = data[at];
        let start = at;
        let (kind, text, upper) = if byte == b' ' || byte == b'\n' {
            at += 1;
            continue;
        } else if is_letter(byte) {
            while at < data.len() && (is_letter(data[at]) || data[at].is_ascii_digit()) {
                at += 1;
            }
            let text = &sql[start..at];
            (Kind::Word, text.to_string(), text.to_uppercase())
        } else if byte.is_ascii_digit() {
            while at < data.len() && (data[at].is_ascii_digit() || data[at] == b'.') {
                at += 1;
            }
            (Kind::Number, sql[start..at].to_string(), String::new())
        } else if byte == b'\'' {
            at += 1;
            // Two quotes stand for one inside a string.
            while data[at] != b'\'' || data.get(at + 1) == Some(&b'\'') {
                at += if data[at] == b'\'' { 2 } else { 1 };
            }
            at += 1;
            let text = sql[start + 1..at - 1].replace("\'\'", "\'");
            (Kind::Text, text, String::new())
        } else {
            at += 1;
            if let Some(next) = data.get(at) {
                if matches!((byte, next), (b'<', b'=' | b'>') | (b'>' | b'!', b'=')) {
                    at += 1;
                }
            }
            let text = &sql[start..at];
            let text = if text == "!=" { "<>" } else { text };
            (Kind::Symbol, text.to_string(), String::new())
        };
        tokens.push(Token { kind, text, upper });
    }
    tokens.push(Token {
        kind: Kind::End,
        text: String::new(),
        upper: String::new(),
    });
    tokens
}

/// LIKE, IN and BETWEEN are binary operators, with a list, a query or an AND
/// on their right, as in the Aura version.
enum Expr {
    /// A column, with its table when one is written.
    Name(Vec<String>),
    Number(String),
    Text(String),
    Star,
    Unary(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    Call {
        name: String,
        distinct: bool,
        arguments: Vec<Expr>,
    },
    Items(Vec<Expr>),
    Subquery(Box<Query>),
    IsNull {
        value: Box<Expr>,
        negated: bool,
    },
    Case {
        whens: Vec<(Expr, Expr)>,
        otherwise: Option<Box<Expr>>,
    },
    Nested(Box<Expr>),
}

struct Column {
    value: Expr,
    alias: String,
}

struct Table {
    name: String,
    alias: String,
}

struct Join {
    kind: String,
    table: Table,
    condition: Expr,
}

struct Order {
    value: Expr,
    direction: String,
}

struct Query {
    distinct: bool,
    columns: Vec<Column>,
    table: Table,
    joins: Vec<Join>,
    condition: Option<Expr>,
    group: Vec<Expr>,
    having: Option<Expr>,
    order: Vec<Order>,
    limit: Option<Expr>,
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn is_keyword(&self, word: &str) -> bool {
        self.tokens[self.at].upper == word
    }

    fn is_symbol(&self, symbol: &str) -> bool {
        let token = &self.tokens[self.at];
        token.kind == Kind::Symbol && token.text == symbol
    }

    fn accept(&mut self, word: &str) -> bool {
        let found = self.is_keyword(word) || self.is_symbol(word);
        if found {
            self.at += 1;
        }
        found
    }

    fn expect(&mut self, word: &str) -> Result<(), String> {
        if self.accept(word) {
            return Ok(());
        }
        let found = &self.tokens[self.at].text;
        Err(format!("expected {word}, found {found}"))
    }

    fn name(&mut self) -> Result<String, String> {
        let token = &self.tokens[self.at];
        if token.kind != Kind::Word {
            return Err(format!("expected a name, found {}", token.text));
        }
        self.at += 1;
        Ok(token.text.clone())
    }

    fn alias(&mut self) -> Result<String, String> {
        if self.accept("AS") {
            self.name()
        } else {
            Ok(String::new())
        }
    }

    fn table(&mut self) -> Result<Table, String> {
        Ok(Table {
            name: self.name()?,
            alias: self.alias()?,
        })
    }

    fn expressions(&mut self) -> Result<Vec<Expr>, String> {
        let mut result = vec![self.expression(0)?];
        while self.accept(",") {
            result.push(self.expression(0)?);
        }
        Ok(result)
    }

    fn optional(&mut self, word: &str) -> Result<Option<Expr>, String> {
        if self.accept(word) {
            Ok(Some(self.expression(0)?))
        } else {
            Ok(None)
        }
    }

    fn query(&mut self) -> Result<Query, String> {
        self.expect("SELECT")?;
        let distinct = self.accept("DISTINCT");
        let mut columns = Vec::new();
        loop {
            columns.push(Column {
                value: self.expression(0)?,
                alias: self.alias()?,
            });
            if !self.accept(",") {
                break;
            }
        }
        self.expect("FROM")?;
        let table = self.table()?;
        let mut joins = Vec::new();
        loop {
            let kind = if self.accept("LEFT") {
                "LEFT JOIN"
            } else if self.accept("INNER") {
                "INNER JOIN"
            } else if self.is_keyword("JOIN") {
                "JOIN"
            } else {
                break;
            };
            self.expect("JOIN")?;
            let table = self.table()?;
            self.expect("ON")?;
            joins.push(Join {
                kind: kind.to_string(),
                table,
                condition: self.expression(0)?,
            });
        }
        let condition = self.optional("WHERE")?;
        let mut group = Vec::new();
        if self.accept("GROUP") {
            self.expect("BY")?;
            group = self.expressions()?;
        }
        let having = self.optional("HAVING")?;
        let mut order = Vec::new();
        if self.accept("ORDER") {
            self.expect("BY")?;
            loop {
                let value = self.expression(0)?;
                let direction = if self.accept("DESC") {
                    " DESC"
                } else if self.accept("ASC") {
                    " ASC"
                } else {
                    ""
                };
                order.push(Order {
                    value,
                    direction: direction.to_string(),
                });
                if !self.accept(",") {
                    break;
                }
            }
        }
        let limit = self.optional("LIMIT")?;
        Ok(Query {
            distinct,
            columns,
            table,
            joins,
            condition,
            group,
            having,
            order,
            limit,
        })
    }

    /// Reads operators that bind tighter than `power`.
    fn expression(&mut self, power: u8) -> Result<Expr, String> {
        let mut left = self.prefix()?;
        loop {
            let next = self.next_power();
            if next <= power {
                return Ok(left);
            }
            left = self.infix(left, next)?;
        }
    }

    fn next_power(&self) -> u8 {
        let token = &self.tokens[self.at];
        match token.kind {
            Kind::Word => match token.upper.as_str() {
                "OR" => 5,
                "AND" => 10,
                "IS" => 17,
                "LIKE" => 19,
                "BETWEEN" | "IN" | "NOT" => 20,
                _ => 0,
            },
            Kind::Symbol => match token.text.as_str() {
                "=" | "<" | ">" | "<=" | ">=" | "<>" => 20,
                "+" | "-" => 30,
                "*" | "/" | "%" => 40,
                _ => 0,
            },
            _ => 0,
        }
    }

    fn prefix(&mut self) -> Result<Expr, String> {
        let token = &self.tokens[self.at];
        let text = token.text.clone();
        let upper = token.upper.clone();
        let kind = token.kind;
        self.at += 1;
        match kind {
            Kind::Number => return Ok(Expr::Number(text)),
            Kind::Text => return Ok(Expr::Text(text)),
            Kind::Symbol => match text.as_str() {
                "*" => return Ok(Expr::Star),
                "-" => return Ok(Expr::Unary(text, Box::new(self.expression(45)?))),
                "(" => {
                    let inner = self.expression(0)?;
                    self.expect(")")?;
                    return Ok(Expr::Nested(Box::new(inner)));
                }
                _ => return Err(format!("expected an expression, found {text}")),
            },
            Kind::End => return Err("expected an expression, found the end".to_string()),
            Kind::Word => {}
        }
        if upper == "NOT" {
            let value = Box::new(self.expression(15)?);
            return Ok(Expr::Unary("NOT ".to_string(), value));
        }
        if upper == "CASE" {
            return self.case_expression();
        }
        if self.accept("(") {
            let distinct = self.accept("DISTINCT");
            let arguments = if self.is_symbol(")") {
                Vec::new()
            } else {
                self.expressions()?
            };
            self.expect(")")?;
            return Ok(Expr::Call {
                name: text,
                distinct,
                arguments,
            });
        }
        let mut path = vec![text];
        while self.accept(".") {
            path.push(self.name()?);
        }
        Ok(Expr::Name(path))
    }

    fn case_expression(&mut self) -> Result<Expr, String> {
        let mut whens = Vec::new();
        while self.accept("WHEN") {
            let condition = self.expression(0)?;
            self.expect("THEN")?;
            whens.push((condition, self.expression(0)?));
        }
        let otherwise = self.optional("ELSE")?.map(Box::new);
        self.expect("END")?;
        Ok(Expr::Case { whens, otherwise })
    }

    fn infix(&mut self, left: Expr, power: u8) -> Result<Expr, String> {
        let left = Box::new(left);
        let prefix = if self.accept("NOT") { "NOT " } else { "" };
        if self.accept("IS") {
            let negated = self.accept("NOT");
            self.expect("NULL")?;
            return Ok(Expr::IsNull {
                value: left,
                negated,
            });
        }
        if self.accept("BETWEEN") {
            let low = Box::new(self.expression(20)?);
            self.expect("AND")?;
            let high = Box::new(self.expression(20)?);
            let bounds = Box::new(Expr::Binary("AND".to_string(), low, high));
            return Ok(Expr::Binary(format!("{prefix}BETWEEN"), left, bounds));
        }
        if self.accept("LIKE") {
            let pattern = Box::new(self.expression(19)?);
            return Ok(Expr::Binary(format!("{prefix}LIKE"), left, pattern));
        }
        if self.accept("IN") {
            self.expect("(")?;
            let choices = if self.is_keyword("SELECT") {
                Expr::Subquery(Box::new(self.query()?))
            } else {
                Expr::Items(self.expressions()?)
            };
            self.expect(")")?;
            return Ok(Expr::Binary(format!("{prefix}IN"), left, Box::new(choices)));
        }
        let token = &self.tokens[self.at];
        let operator = if token.kind == Kind::Word {
            token.upper.clone()
        } else {
            token.text.clone()
        };
        self.at += 1;
        let right = Box::new(self.expression(power)?);
        Ok(Expr::Binary(operator, left, right))
    }
}

fn write_list(out: &mut String, items: &[Expr]) {
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        write_expression(out, item);
    }
}

fn write_optional(out: &mut String, word: &str, value: Option<&Expr>) {
    if let Some(value) = value {
        out.push_str(word);
        write_expression(out, value);
    }
}

fn write_expression(out: &mut String, expression: &Expr) {
    match expression {
        Expr::Name(path) => out.push_str(&path.join(".")),
        Expr::Number(text) => out.push_str(text),
        Expr::Text(text) => out.push_str(&format!("\'{}\'", text.replace('\'', "\'\'"))),
        Expr::Star => out.push('*'),
        Expr::Unary(operator, value) => {
            out.push_str(operator);
            write_expression(out, value);
        }
        Expr::Binary(operator, left, right) => {
            write_expression(out, left);
            out.push_str(&format!(" {operator} "));
            write_expression(out, right);
        }
        Expr::Call {
            name,
            distinct,
            arguments,
        } => {
            out.push_str(name);
            out.push_str(if *distinct { "(DISTINCT " } else { "(" });
            write_list(out, arguments);
            out.push(')');
        }
        Expr::Items(items) => {
            out.push('(');
            write_list(out, items);
            out.push(')');
        }
        Expr::Subquery(query) => {
            out.push('(');
            write_query(out, query);
            out.push(')');
        }
        Expr::IsNull { value, negated } => {
            write_expression(out, value);
            out.push_str(if *negated { " IS NOT NULL" } else { " IS NULL" });
        }
        Expr::Case { whens, otherwise } => {
            out.push_str("CASE");
            for (condition, result) in whens {
                out.push_str(" WHEN ");
                write_expression(out, condition);
                out.push_str(" THEN ");
                write_expression(out, result);
            }
            write_optional(out, " ELSE ", otherwise.as_deref());
            out.push_str(" END");
        }
        Expr::Nested(inner) => {
            out.push('(');
            write_expression(out, inner);
            out.push(')');
        }
    }
}

fn write_table(out: &mut String, table: &Table) {
    out.push_str(&table.name);
    if !table.alias.is_empty() {
        out.push_str(&format!(" AS {}", table.alias));
    }
}

fn write_query(out: &mut String, query: &Query) {
    out.push_str(if query.distinct {
        "SELECT DISTINCT "
    } else {
        "SELECT "
    });
    for (index, column) in query.columns.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        write_expression(out, &column.value);
        if !column.alias.is_empty() {
            out.push_str(&format!(" AS {}", column.alias));
        }
    }
    out.push_str(" FROM ");
    write_table(out, &query.table);
    for join in &query.joins {
        out.push_str(&format!(" {} ", join.kind));
        write_table(out, &join.table);
        out.push_str(" ON ");
        write_expression(out, &join.condition);
    }
    write_optional(out, " WHERE ", query.condition.as_ref());
    if !query.group.is_empty() {
        out.push_str(" GROUP BY ");
        write_list(out, &query.group);
    }
    write_optional(out, " HAVING ", query.having.as_ref());
    for (index, order) in query.order.iter().enumerate() {
        out.push_str(if index > 0 { ", " } else { " ORDER BY " });
        write_expression(out, &order.value);
        out.push_str(&order.direction);
    }
    write_optional(out, " LIMIT ", query.limit.as_ref());
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 137 };
    let queries: Vec<String> = (0..1000).map(|_| query(&mut rng)).collect();
    let mut read = 0;
    let mut written = 0;
    let mut joins = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        let sql = &queries[turn % 1000];
        read += sql.len();
        let mut parser = Parser {
            tokens: tokenize(sql),
            at: 0,
        };
        let tree = parser.query().unwrap();
        joins += tree.joins.len();
        let mut text = String::new();
        write_query(&mut text, &tree);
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
