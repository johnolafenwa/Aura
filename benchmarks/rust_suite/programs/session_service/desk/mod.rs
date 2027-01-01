//! Dense row identifiers are one-based on the wire and zero-based in memory.
use std::collections::HashMap;
mod accounts;
mod inventory;
mod rentals;
mod reports;
mod transport;
pub use transport::run;

type Error = (u16, &'static str);
type Answer<T = String> = Result<T, Error>;
const FORM: Error = (400, "form");
const QUERY: Error = (400, "query");
const STATE: Error = (409, "state");
const RANGE: Error = (422, "range");
const STOCK: Error = (409, "stock");
const DISABLED: Error = (403, "disabled");
const FUNDS: Error = (409, "funds");
const SESSION: Error = (401, "session");
const DUPLICATE: Error = (409, "duplicate");
fn require(value: bool, err: Error) -> Answer<()> {
    if value {
        Ok(())
    } else {
        Err(err)
    }
}
fn owner(user: usize, target: usize) -> Answer<()> {
    require(user == 0 || user == target, (403, "owner"))
}
fn rev(actual: i64, expected: i64) -> Answer<()> {
    require(actual == expected, (409, "stale"))
}
fn decimal(text: &str) -> Option<i64> {
    if text.len() > 7
        || (text.starts_with('0') && text.len() > 1)
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok().filter(|x| *x <= 1_000_000)
}
fn flag(b: bool) -> i64 {
    i64::from(b)
}
fn list(rows: impl IntoIterator<Item = String>) -> String {
    let mut text = String::new();
    for row in rows {
        if !text.is_empty() {
            text.push(';')
        }
        text.push_str(&row)
    }
    if text.is_empty() {
        text.push('-')
    }
    text
}
fn route(path: &str) -> Option<(&'static str, bool, &'static str)> {
    Some(match path {
        "/health" => ("GET", false, ""),
        "/login" => ("POST", false, "user"),
        "/me" => ("GET", false, ""),
        "/refresh" => ("POST", false, ""),
        "/logout" => ("POST", false, ""),
        "/sessions" => ("GET", false, "user"),
        "/revoke" => ("POST", false, "sid"),
        "/logout-all" => ("POST", false, "user"),
        "/advance" => ("POST", true, "days"),
        "/sessions/all" => ("GET", true, ""),
        "/user/add" => ("POST", true, "name"),
        "/user" => ("GET", false, "user"),
        "/users" => ("GET", true, ""),
        "/user/name" => ("POST", false, "user,name"),
        "/user/status" => ("POST", true, "user,enabled"),
        "/user/limit" => ("POST", true, "user,limit"),
        "/credit" => ("POST", true, "user,amount"),
        "/withdraw" => ("POST", false, "user,amount"),
        "/pay" => ("POST", false, "user,to,amount"),
        "/redeem" => ("POST", false, "user,points"),
        "/ledger" => ("GET", false, "user"),
        "/statement" => ("GET", false, "user,from,until"),
        "/item/add" => ("POST", true, "name,rate,bond"),
        "/item" => ("GET", false, "item"),
        "/items" => ("GET", false, ""),
        "/item/price" => ("POST", true, "item,rev,rate,bond"),
        "/item/status" => ("POST", true, "item,rev,active"),
        "/stock/add" => ("POST", true, "item,depot,qty"),
        "/stock/take" => ("POST", true, "item,depot,qty"),
        "/stock" => ("GET", false, "item"),
        "/available" => ("GET", false, "depot"),
        "/inventory" => ("GET", true, ""),
        "/movements" => ("GET", true, "item"),
        "/transfer" => ("POST", true, "item,depot,to,qty"),
        "/receive" => ("POST", true, "transfer"),
        "/recall" => ("POST", true, "transfer"),
        "/transfers" => ("GET", true, ""),
        "/promo/add" => ("POST", true, "code,percent,days,uses"),
        "/promo/stop" => ("POST", true, "promo"),
        "/promos" => ("GET", false, ""),
        "/promo" => ("GET", true, "promo"),
        "/quote" => ("GET", false, "user,item,depot,qty,days,promo"),
        "/book" => ("POST", false, "user,item,depot,qty,days,promo"),
        "/rental" => ("GET", false, "rental"),
        "/rentals" => ("GET", false, "user"),
        "/cancel" => ("POST", false, "rental,rev"),
        "/collect" => ("POST", true, "rental,rev"),
        "/extend" => ("POST", false, "rental,rev,days"),
        "/return" => ("POST", true, "rental,rev,damaged,lost"),
        "/receipt" => ("GET", false, "rental"),
        "/overdue" => ("GET", true, ""),
        "/repair/open" => ("POST", true, "item,depot,qty,note"),
        "/ticket" => ("GET", true, "ticket"),
        "/tickets" => ("GET", true, ""),
        "/repair/note" => ("POST", true, "ticket,rev,note"),
        "/repair/fix" => ("POST", true, "ticket,rev"),
        "/repair/scrap" => ("POST", true, "ticket,rev"),
        "/watch" => ("POST", false, "user,item,depot,qty"),
        "/unwatch" => ("POST", false, "watch"),
        "/watches" => ("GET", false, "user"),
        "/alerts" => ("GET", false, "user"),
        "/review" => ("POST", false, "rental,score,note"),
        "/review/edit" => ("POST", false, "review,score,note"),
        "/review/remove" => ("POST", false, "review"),
        "/reviews" => ("GET", false, "item"),
        "/ratings" => ("GET", false, ""),
        "/sales" => ("GET", true, "from,until"),
        "/popular" => ("GET", true, ""),
        "/customers" => ("GET", true, ""),
        "/audit" => ("GET", true, ""),
        "/depot" => ("GET", true, "depot"),
        "/aging" => ("GET", true, ""),
        "/daily" => ("GET", true, "from,until"),
        "/schema" => ("GET", true, "table"),
        "/report" => ("GET", true, "table,where,select,group,order,skip,take"),
        _ => return None,
    })
}
struct Form<'a>(crate::Fields<'a>);
impl<'a> Form<'a> {
    fn parse(text: &'a str, fields: &str) -> Answer<Self> {
        let mut map = crate::Fields::new();
        if text != "-" {
            for pair in text.split('&') {
                let (k, v) = pair.split_once('=').ok_or(FORM)?;
                require(!v.is_empty() && map.insert(k, v).is_none(), FORM)?;
                if matches!(
                    k,
                    "name" | "code" | "note" | "table" | "where" | "select" | "group" | "order"
                ) {
                    require(
                        v.len() <= 32
                            && v.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)),
                        FORM,
                    )?;
                } else {
                    require(decimal(v).is_some(), FORM)?;
                }
            }
        }
        let mut expected = 0;
        for k in fields.split_terminator(',') {
            require(map.contains_key(k), FORM)?;
            expected += 1;
        }
        require(map.len() == expected, FORM)?;
        Ok(Self(map))
    }
    fn text(&self, key: &str) -> &'a str {
        self.0[key]
    }
    fn n(&self, key: &str) -> i64 {
        self.text(key).parse().unwrap()
    }
    fn id(&self, key: &'static str, count: usize) -> Answer<usize> {
        let id = self.n(key) as usize;
        require(id > 0 && id <= count, (404, key))?;
        Ok(id - 1)
    }
    fn bounded(&self, key: &str, min: i64, max: i64) -> Answer<i64> {
        let val = self.n(key);
        require((min..=max).contains(&val), RANGE)?;
        Ok(val)
    }
    fn span(&self) -> Answer<std::ops::Range<i64>> {
        let (start, end) = (self.n("from"), self.n("until"));
        require(start < end, RANGE)?;
        Ok(start..end)
    }
    fn depot(&self) -> Answer<usize> {
        self.id("depot", 3)
    }
    fn qty(&self) -> Answer<i64> {
        self.bounded("qty", 1, 1000)
    }
    fn days(&self) -> Answer<i64> {
        self.bounded("days", 1, 30)
    }
}

#[derive(PartialEq)]
struct Member {
    name: String,
    enabled: bool,
    limit: i64,
    balance: i64,
    points: i64,
}
#[derive(PartialEq)]
struct Session {
    user: usize,
    start: i64,
    until: i64,
    revoked: bool,
}
#[derive(PartialEq)]
struct Entry {
    user: usize,
    day: i64,
    kind: &'static str,
    amount: i64,
    after: i64,
}
#[derive(Default, Clone, Copy, PartialEq)]
struct Stock {
    free: i64,
    held: i64,
    out: i64,
    repair: i64,
    transit: i64,
}
#[derive(PartialEq)]
struct Item {
    name: String,
    rate: i64,
    bond: i64,
    active: bool,
    rev: i64,
    stock: [Stock; 3],
}
#[derive(PartialEq)]
struct Movement {
    item: usize,
    depot: usize,
    day: i64,
    kind: &'static str,
    qty: i64,
}
#[derive(PartialEq)]
struct Transfer {
    item: usize,
    source: usize,
    destination: usize,
    qty: i64,
    state: &'static str,
}
#[derive(PartialEq)]
struct Promo {
    code: String,
    percent: i64,
    until: i64,
    remaining: i64,
    stopped: bool,
}
#[derive(Clone, Copy, PartialEq)]
struct Rental {
    user: usize,
    item: usize,
    depot: usize,
    qty: i64,
    state: &'static str,
    rent: i64,
    bond: i64,
    due: i64,
    rev: i64,
    rate: i64,
    days: i64,
    refund: i64,
    points: i64,
}
#[derive(PartialEq)]
struct Ticket {
    item: usize,
    depot: usize,
    qty: i64,
    note: String,
    state: &'static str,
    rev: i64,
}
#[derive(PartialEq)]
struct Watch {
    user: usize,
    item: usize,
    depot: usize,
    qty: i64,
    active: bool,
}
#[derive(PartialEq)]
struct Review {
    rental: usize,
    item: usize,
    user: usize,
    score: i64,
    note: String,
    active: bool,
}

#[derive(Default, PartialEq)]
struct Desk {
    // These secondary indexes stay empty in the scan-based service.
    item_names: std::collections::HashSet<String>,
    checked_out: Vec<i64>,
    reviewed: Vec<bool>,
    day: i64,
    users: Vec<Member>,
    sessions: Vec<Session>,
    ledger: Vec<Entry>,
    items: Vec<Item>,
    movements: Vec<Movement>,
    transfers: Vec<Transfer>,
    promos: Vec<Promo>,
    rentals: Vec<Rental>,
    tickets: Vec<Ticket>,
    watches: Vec<Watch>,
    reviews: Vec<Review>,
}
impl Desk {
    fn new() -> Self {
        Self {
            users: ["admin", "amy", "ben"]
                .into_iter()
                .map(Member::new)
                .collect(),
            ..Self::default()
        }
    }
    fn request(&mut self, method: &str, path: &str, cookie: &str, body: &str) -> Answer {
        let (expected, staff, fields) = route(path).ok_or((404, "route"))?;
        require(method == expected, (405, "method"))?;
        let (sid, user) = if matches!(path, "/health" | "/login") {
            (0, 0)
        } else {
            let sid = cookie
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .ok_or(SESSION)?;
            let s = self.sessions.get(sid).ok_or(SESSION)?;
            require(s.live(self.day), SESSION)?;
            require(!staff || s.user == 0, (403, "staff"))?;
            (sid, s.user)
        };
        let f = Form::parse(body, fields)?;
        match path {
            "/health" | "/login" | "/me" | "/refresh" | "/logout" | "/sessions" | "/revoke"
            | "/logout-all" | "/advance" | "/sessions/all" => self.auth(path, &f, sid, user),
            "/user/add" | "/user" | "/users" | "/user/name" | "/user/status" | "/user/limit"
            | "/credit" | "/withdraw" | "/pay" | "/redeem" | "/ledger" | "/statement" => {
                self.accounts(path, &f, user)
            }
            "/promo/add" | "/promo/stop" | "/promos" | "/promo" => self.promotion(path, &f),
            "/quote" | "/book" | "/rental" | "/rentals" | "/cancel" | "/collect" | "/extend"
            | "/return" | "/receipt" | "/overdue" => self.rent(path, &f, user),
            "/repair/open" | "/ticket" | "/tickets" | "/repair/note" | "/repair/fix"
            | "/repair/scrap" => self.repair(path, &f),
            "/watch" | "/unwatch" | "/watches" | "/alerts" => self.watch(path, &f, user),
            "/review" | "/review/edit" | "/review/remove" | "/reviews" | "/ratings" => {
                self.review(path, &f, user)
            }
            "/sales" | "/popular" | "/customers" | "/audit" | "/depot" | "/aging" | "/daily" => {
                self.summary(path, &f)
            }
            "/schema" | "/report" => self.report(path, &f),
            _ => self.inventory(path, &f),
        }
    }
}
