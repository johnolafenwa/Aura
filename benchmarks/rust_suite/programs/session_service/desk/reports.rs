use super::*;
use std::collections::BTreeMap;
type Row = Vec<i64>;
impl Desk {
    fn audit(&self) -> Answer {
        let error = (500, "invariant");
        let mut balances = vec![0; self.users.len()];
        for e in &self.ledger {
            balances[e.user] += e.amount;
        }
        require(
            self.users.iter().zip(balances).all(|(u, b)| u.balance == b),
            error,
        )?;
        let mut tally = vec![[Stock::default(); 3]; self.items.len()];
        for r in &self.rentals {
            let s = &mut tally[r.item][r.depot];
            match r.state {
                "held" => s.held += r.qty,
                "out" => s.out += r.qty,
                _ => (),
            }
        }
        for t in &self.tickets {
            if t.state == "open" {
                tally[t.item][t.depot].repair += t.qty
            }
        }
        for t in &self.transfers {
            if t.state == "sent" {
                tally[t.item][t.source].transit += t.qty
            }
        }
        for (item, expected) in self.items.iter().zip(tally) {
            for (s, e) in item.stock.iter().zip(expected) {
                require(
                    s.held == e.held
                        && s.out == e.out
                        && s.transit == e.transit
                        && s.repair == e.repair,
                    error,
                )?;
            }
        }
        Ok(format!(
            "items={} accounts={} rentals={} entries={}",
            self.items.len(),
            self.users.len(),
            self.rentals.len(),
            self.ledger.len()
        ))
    }
    pub(super) fn summary(&self, path: &str, f: &Form) -> Answer {
        match path {
            "/audit" => self.audit(),
            "/depot" => {
                let depot = f.depot()?;
                Ok(list(
                    self.items
                        .iter()
                        .enumerate()
                        .map(|(i, t)| t.stock[depot].line(i)),
                ))
            }
            "/sales" => {
                let range = f.span()?;
                let (mut booked, mut returned) = (0, 0);
                for e in &self.ledger {
                    if range.contains(&e.day) {
                        match e.kind {
                            "book" | "extend" => booked -= e.amount,
                            "cancel" | "return" => returned += e.amount,
                            _ => (),
                        }
                    }
                }
                Ok(format!(
                    "booked={booked} returned={returned} net={}",
                    booked - returned
                ))
            }
            "/daily" => {
                let range = f.span()?;
                let mut totals = BTreeMap::new();
                for e in &self.ledger {
                    if range.contains(&e.day) {
                        let t = totals.entry(e.day).or_insert((0, 0, 0));
                        t.0 += e.amount.max(0);
                        t.1 += (-e.amount).max(0);
                        t.2 += 1;
                    }
                }
                Ok(list(totals.into_iter().map(|(day, (inc, out, n))| {
                    format!("{day}:{inc}:{out}:{n}")
                })))
            }
            "/aging" => {
                let (mut current, mut week, mut older) = (0, 0, 0);
                for r in &self.rentals {
                    if r.state == "out" {
                        match r.late(self.day) {
                            0 => current += r.qty,
                            1..=7 => week += r.qty,
                            _ => older += r.qty,
                        }
                    }
                }
                Ok(format!("current={current} week={week} older={older}"))
            }
            "/popular" | "/customers" => {
                let mut sums = HashMap::new();
                for r in &self.rentals {
                    if r.state == "returned" {
                        let key = if path == "/popular" { r.item } else { r.user };
                        let v = sums.entry(key).or_insert((0, 0));
                        v.0 += r.qty;
                        v.1 += r.rent;
                    }
                }
                let mut rows: Vec<_> = sums.into_iter().collect();
                rows.sort_by_key(|&(id, (qty, _))| (-qty, id));
                Ok(list(rows.into_iter().map(|(id, (units, rent))| {
                    format!("{}:{units}:{rent}", id + 1)
                })))
            }
            _ => unreachable!(),
        }
    }
    fn rows(&self, table: &str) -> Vec<Row> {
        let mut rows = Vec::new();
        match table {
            "users" => {
                for (i, u) in self.users.iter().enumerate() {
                    rows.push(vec![id(i), flag(u.enabled), u.limit, u.balance, u.points])
                }
            }
            "sessions" => {
                for (i, s) in self.sessions.iter().enumerate() {
                    rows.push(vec![
                        id(i),
                        id(s.user),
                        s.start,
                        s.until,
                        flag(s.revoked),
                        flag(s.live(self.day)),
                    ])
                }
            }
            "ledger" => {
                for (i, e) in self.ledger.iter().enumerate() {
                    rows.push(vec![id(i), id(e.user), e.day, e.amount, e.after])
                }
            }
            "items" => {
                for (i, t) in self.items.iter().enumerate() {
                    rows.push(vec![id(i), t.rate, t.bond, flag(t.active), t.rev])
                }
            }
            "stock" => {
                for (i, t) in self.items.iter().enumerate() {
                    for (d, s) in t.stock.iter().enumerate() {
                        rows.push(vec![
                            id(i),
                            id(d),
                            s.free,
                            s.held,
                            s.out,
                            s.repair,
                            s.transit,
                            s.total(),
                        ])
                    }
                }
            }
            "movements" => {
                for (i, m) in self.movements.iter().enumerate() {
                    rows.push(vec![id(i), m.day, id(m.item), id(m.depot), m.qty])
                }
            }
            "transfers" => {
                for (i, t) in self.transfers.iter().enumerate() {
                    let code = match t.state {
                        "sent" => 1,
                        "received" => 2,
                        _ => 3,
                    };
                    rows.push(vec![
                        id(i),
                        id(t.item),
                        id(t.source),
                        id(t.destination),
                        t.qty,
                        code,
                    ])
                }
            }
            "promos" => {
                for (i, p) in self.promos.iter().enumerate() {
                    rows.push(vec![
                        id(i),
                        p.percent,
                        p.until,
                        p.remaining,
                        flag(p.stopped),
                        flag(p.available(self.day)),
                    ])
                }
            }
            "rentals" => {
                for (i, r) in self.rentals.iter().enumerate() {
                    let code = match r.state {
                        "held" => 1,
                        "out" => 2,
                        "returned" => 3,
                        _ => 4,
                    };
                    rows.push(vec![
                        id(i),
                        id(r.user),
                        id(r.item),
                        id(r.depot),
                        r.qty,
                        code,
                        r.rent,
                        r.bond,
                        r.due,
                        r.rev,
                        r.rate,
                        r.days,
                        r.refund,
                        r.points,
                        r.paid(),
                        r.paid() - r.refund,
                        r.late(self.day),
                    ])
                }
            }
            "tickets" => {
                for (i, t) in self.tickets.iter().enumerate() {
                    let code = match t.state {
                        "open" => 1,
                        "fixed" => 2,
                        _ => 3,
                    };
                    rows.push(vec![id(i), id(t.item), id(t.depot), t.qty, code, t.rev])
                }
            }
            "watches" => {
                for (i, w) in self.watches.iter().enumerate() {
                    rows.push(vec![
                        id(i),
                        id(w.user),
                        id(w.item),
                        id(w.depot),
                        w.qty,
                        flag(w.active),
                        flag(w.ready(&self.items)),
                    ])
                }
            }
            "reviews" => {
                for (i, r) in self.reviews.iter().enumerate() {
                    rows.push(vec![
                        id(i),
                        id(r.rental),
                        id(r.item),
                        id(r.user),
                        r.score,
                        flag(r.active),
                    ])
                }
            }
            _ => unreachable!(),
        }
        rows
    }
    pub(super) fn report(&self, path: &str, f: &Form) -> Answer {
        let table = f.text("table");
        let fields = schema(table)?;
        if path == "/schema" {
            return Ok(fields.replace(' ', "."));
        }
        let query = Query::parse(f, fields)?;
        Ok(query.run(self.rows(table)))
    }
}
fn id(i: usize) -> i64 {
    i as i64 + 1
}
fn schema(name: &str) -> Answer<&'static str> {
    Ok(match name{
"users"=>"id enabled limit balance points",
"sessions"=>"id user start until revoked live",
"ledger"=>"id user day amount after",
"items"=>"id rate bond active rev",
"stock"=>"item depot free held out repair transit total",
"movements"=>"id day item depot qty",
"transfers"=>"id item source destination qty state",
"promos"=>"id percent until remaining stopped available",
"rentals"=>"id user item depot qty state rent bond due rev rate days refund points paid retained late",
"tickets"=>"id item depot qty state rev",
"watches"=>"id user item depot qty active ready",
"reviews"=>"id rental item user score active",
 _=>return Err((404,"table"))
 })
}
struct Query<'a> {
    conditions: Vec<(usize, &'a str, i64)>,
    group: Option<Vec<usize>>,
    select: Vec<(&'a str, usize)>,
    order: Vec<(usize, bool)>,
    skip: usize,
    take: usize,
}
impl<'a> Query<'a> {
    fn parse(f: &Form<'a>, schema: &str) -> Answer<Self> {
        let column = |field: &str| {
            schema
                .split_whitespace()
                .position(|s| s == field)
                .ok_or(QUERY)
        };
        let mut conditions = Vec::new();
        let filter = f.text("where");
        if filter != "all" {
            for term in filter.split('_') {
                let (field, predicate) = term.split_once('.').ok_or(QUERY)?;
                let (op, value) = predicate.split_once('.').ok_or(QUERY)?;
                require(matches!(op, "eq" | "ne" | "lt" | "le" | "gt" | "ge"), QUERY)?;
                conditions.push((column(field)?, op, decimal(value).ok_or(QUERY)?));
            }
            require(conditions.len() <= 2, QUERY)?;
        }
        let group = match f.text("group") {
            "none" => None,
            "all" => Some(Vec::new()),
            terms => {
                let mut columns = Vec::new();
                for t in terms.split('.') {
                    let i = column(t)?;
                    require(!columns.contains(&i), QUERY)?;
                    columns.push(i)
                }
                Some(columns)
            }
        };
        let mut select = Vec::new();
        let projection = f.text("select");
        if group.is_none() && projection == "all" {
            select.extend(
                schema
                    .split_whitespace()
                    .enumerate()
                    .map(|(i, _)| ("first", i)),
            );
        } else {
            for term in projection.split('.') {
                if let Some(keys) = &group {
                    if term == "count" {
                        select.push(("count", 0))
                    } else if let Some((op, field)) = term.split_once('-') {
                        require(
                            matches!(op, "sum" | "min" | "max" | "first" | "last"),
                            QUERY,
                        )?;
                        select.push((op, column(field)?))
                    } else {
                        let i = column(term)?;
                        require(keys.contains(&i), QUERY)?;
                        select.push(("first", i))
                    }
                } else {
                    select.push(("first", column(term)?))
                }
            }
        }
        let mut order = Vec::new();
        if f.text("order") != "none" {
            for term in f.text("order").split('_') {
                let (number, dir) = term.split_once('.').ok_or(QUERY)?;
                let i = decimal(number).ok_or(QUERY)? as usize;
                require(
                    i > 0 && i <= select.len() && matches!(dir, "asc" | "desc"),
                    QUERY,
                )?;
                order.push((i - 1, dir == "desc"));
            }
            require(order.len() <= 2, QUERY)?;
        }
        Ok(Self {
            conditions,
            group,
            select,
            order,
            skip: f.n("skip") as usize,
            take: f.bounded("take", 1, 100)? as usize,
        })
    }
    fn matches(&self, row: &Row) -> bool {
        self.conditions.iter().all(|&(i, op, n)| match op {
            "eq" => row[i] == n,
            "ne" => row[i] != n,
            "lt" => row[i] < n,
            "le" => row[i] <= n,
            "gt" => row[i] > n,
            "ge" => row[i] >= n,
            _ => unreachable!(),
        })
    }
    fn project(&self, row: &Row) -> Row {
        self.select
            .iter()
            .map(|&(op, i)| if op == "count" { 1 } else { row[i] })
            .collect()
    }
    fn aggregate(&self, prev: &mut Row, row: &Row) {
        for (slot, &(op, i)) in prev.iter_mut().zip(&self.select) {
            *slot = match op {
                "count" => *slot + 1,
                "sum" => *slot + row[i],
                "min" => (*slot).min(row[i]),
                "max" => (*slot).max(row[i]),
                "last" => row[i],
                "first" => *slot,
                _ => unreachable!(),
            }
        }
    }
    fn run(&self, rows: Vec<Row>) -> String {
        let mut selected: Vec<Row> = Vec::new();
        let mut groups: HashMap<Row, usize> = HashMap::new();
        for row in rows.iter().filter(|row| self.matches(row)) {
            if let Some(columns) = &self.group {
                let key = columns.iter().map(|&i| row[i]).collect::<Row>();
                if let Some(&index) = groups.get(&key) {
                    self.aggregate(&mut selected[index], row);
                    continue;
                }
                groups.insert(key, selected.len());
            }
            selected.push(self.project(row));
        }
        if !self.order.is_empty() {
            selected.sort_by(|a, b| {
                for &(i, desc) in &self.order {
                    let ord = a[i].cmp(&b[i]);
                    if !ord.is_eq() {
                        return if desc { ord.reverse() } else { ord };
                    }
                }
                std::cmp::Ordering::Equal
            });
        }
        list(
            selected
                .into_iter()
                .skip(self.skip)
                .take(self.take)
                .map(|r| r.iter().map(i64::to_string).collect::<Vec<_>>().join(":")),
        )
    }
}
