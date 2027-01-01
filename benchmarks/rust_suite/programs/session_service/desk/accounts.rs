use super::*;

impl Member {
    pub(super) fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            enabled: true,
            limit: 10,
            balance: 0,
            points: 0,
        }
    }
    fn line(&self, id: usize) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}",
            id + 1,
            self.name,
            flag(self.enabled),
            self.limit,
            self.balance,
            self.points
        )
    }
}
impl Session {
    pub(super) fn live(&self, day: i64) -> bool {
        !self.revoked && day < self.until
    }
}
impl Desk {
    fn revoke_all(&mut self, user: usize) -> usize {
        let mut count = 0;
        for s in &mut self.sessions {
            if s.user == user && s.live(self.day) {
                s.revoked = true;
                count += 1
            }
        }
        count
    }
    fn login(&mut self, user: usize) -> Answer {
        require(self.users[user].enabled, DISABLED)?;
        let mut live = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, s)| s.user == user && s.live(self.day));
        if let Some((oldest, _)) = live.next() {
            if live.count() >= 2 {
                self.sessions[oldest].revoked = true
            }
        }
        let until = self.day + 7;
        self.sessions.push(Session {
            user,
            start: self.day,
            until,
            revoked: false,
        });
        Ok(format!("sid={} until={until}", self.sessions.len()))
    }
    pub(super) fn auth(&mut self, path: &str, f: &Form, sid: usize, actor: usize) -> Answer {
        match path {
            "/health" => Ok(format!(
                "day={} users={} items={} rentals={}",
                self.day,
                self.users.len(),
                self.items.len(),
                self.rentals.len()
            )),
            "/login" => self.login(f.id("user", self.users.len())?),
            "/me" => Ok(format!(
                "user={} name={} until={}",
                actor + 1,
                self.users[actor].name,
                self.sessions[sid].until
            )),
            "/refresh" => {
                self.sessions[sid].revoked = true;
                self.login(actor)
            }
            "/logout" => {
                self.sessions[sid].revoked = true;
                Ok("ok".into())
            }
            "/revoke" => {
                let index = f.id("sid", self.sessions.len())?;
                let s = &mut self.sessions[index];
                owner(actor, s.user)?;
                require(s.live(self.day), STATE)?;
                s.revoked = true;
                Ok("ok".into())
            }
            "/advance" => {
                self.day += f.days()?;
                Ok(format!("day={}", self.day))
            }
            "/sessions/all" => Ok(list(
                self.sessions
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.live(self.day))
                    .map(|(i, s)| format!("{}:{}:{}:{}", i + 1, s.user + 1, s.start, s.until)),
            )),
            _ => {
                let user = f.id("user", self.users.len())?;
                owner(actor, user)?;
                if path == "/logout-all" {
                    return Ok(format!("revoked={}", self.revoke_all(user)));
                }
                Ok(list(
                    self.sessions
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.user == user && s.live(self.day))
                        .map(|(i, s)| format!("{}:{}:{}", i + 1, s.start, s.until)),
                ))
            }
        }
    }
    pub(super) fn money(&mut self, user: usize, kind: &'static str, amount: i64) {
        if amount == 0 {
            return;
        }
        self.users[user].balance += amount;
        self.ledger.push(Entry {
            user,
            day: self.day,
            kind,
            amount,
            after: self.users[user].balance,
        });
    }
    pub(super) fn accounts(&mut self, path: &str, f: &Form, actor: usize) -> Answer {
        if path == "/users" {
            return Ok(list(
                self.users.iter().enumerate().map(|(id, u)| u.line(id)),
            ));
        }
        if path == "/user/add" {
            let name = f.text("name");
            require(!self.users.iter().any(|u| u.name == name), DUPLICATE)?;
            self.users.push(Member::new(name));
            return Ok(format!("user={}", self.users.len()));
        }
        let id = f.id("user", self.users.len())?;
        owner(actor, id)?;
        let user = &self.users[id];
        match path {
            "/user" => return Ok(user.line(id)),
            "/user/name" => {
                let name = f.text("name");
                require(
                    !self
                        .users
                        .iter()
                        .enumerate()
                        .any(|(i, u)| i != id && u.name == name),
                    DUPLICATE,
                )?;
                self.users[id].name = name.into();
            }
            "/user/status" => {
                let enabled = f.bounded("enabled", 0, 1)? == 1;
                require(enabled || id != 0, (409, "admin"))?;
                self.users[id].enabled = enabled;
                if !enabled {
                    self.revoke_all(id);
                }
            }
            "/user/limit" => self.users[id].limit = f.bounded("limit", 1, 100)?,
            "/ledger" => {
                return Ok(list(
                    self.ledger
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| e.user == id)
                        .map(|(i, e)| {
                            format!("{}:{}:{}:{}:{}", i + 1, e.day, e.kind, e.amount, e.after)
                        }),
                ))
            }
            "/statement" => {
                let range = f.span()?;
                let (mut credit, mut debit, mut count) = (0, 0, 0);
                for e in &self.ledger {
                    if e.user == id && range.contains(&e.day) {
                        credit += e.amount.max(0);
                        debit += (-e.amount).max(0);
                        count += 1
                    }
                }
                return Ok(format!(
                    "in={credit} out={debit} net={} entries={count}",
                    credit - debit
                ));
            }
            _ => {
                require(user.enabled || path == "/credit", DISABLED)?;
                if path == "/redeem" {
                    let p = f.n("points");
                    require(p > 0 && p % 10 == 0, RANGE)?;
                    require(user.points >= p, (409, "points"))?;
                    self.users[id].points -= p;
                    self.money(id, "redeem", p / 10);
                } else {
                    let amount = f.n("amount");
                    require(amount > 0, RANGE)?;
                    match path {
                        "/credit" => self.money(id, "credit", amount),
                        "/withdraw" => {
                            require(user.balance >= amount, FUNDS)?;
                            self.money(id, "withdraw", -amount)
                        }
                        "/pay" => {
                            let to = f.id("to", self.users.len())?;
                            require(id != to, (409, "self"))?;
                            require(self.users[to].enabled, DISABLED)?;
                            require(user.balance >= amount, FUNDS)?;
                            self.money(id, "send", -amount);
                            self.money(to, "receive", amount)
                        }
                        _ => unreachable!(),
                    }
                }
                return Ok(format!("balance={}", self.users[id].balance));
            }
        }
        Ok("ok".into())
    }
}
