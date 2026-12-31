use super::*;

impl Promo {
    pub(super) fn available(&self, day: i64) -> bool {
        !self.stopped && self.remaining > 0 && day < self.until
    }
    fn line(&self, id: usize) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            id + 1,
            self.code,
            self.percent,
            self.until,
            self.remaining
        )
    }
}
impl Rental {
    pub(super) fn late(&self, day: i64) -> i64 {
        if self.state == "out" {
            (day - self.due).max(0)
        } else {
            0
        }
    }
    pub(super) fn paid(&self) -> i64 {
        self.rent + self.bond
    }
    fn fee(&self, day: i64, damage: i64, lost: i64) -> i64 {
        let per_unit = self.bond / self.qty;
        (self.late(day) * self.rate * self.qty + per_unit * lost + per_unit / 2 * damage)
            .min(self.bond)
    }
    fn receipt(&self) -> String {
        format!(
            "paid={} refund={} retained={} points={}",
            self.paid(),
            self.refund,
            self.paid() - self.refund,
            self.points
        )
    }
    fn line(&self, id: usize) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            id + 1,
            self.user + 1,
            self.item + 1,
            self.depot + 1,
            self.qty,
            self.state,
            self.rent,
            self.bond,
            self.due,
            self.rev
        )
    }
}
impl Desk {
    pub(super) fn promotion(&mut self, path: &str, f: &Form) -> Answer {
        if path == "/promos" {
            return Ok(list(
                self.promos
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.available(self.day))
                    .map(|(i, p)| p.line(i)),
            ));
        }
        if path == "/promo/add" {
            let code = f.text("code");
            require(!self.promos.iter().any(|p| p.code == code), DUPLICATE)?;
            self.promos.push(Promo {
                code: code.into(),
                percent: f.bounded("percent", 1, 90)?,
                until: self.day + f.bounded("days", 1, 365)?,
                remaining: f.bounded("uses", 1, 1_000_000)?,
                stopped: false,
            });
            return Ok(format!("promo={}", self.promos.len()));
        }
        let id = f.id("promo", self.promos.len())?;
        let promo = &mut self.promos[id];
        if path == "/promo" {
            return Ok(format!("{}:{}", promo.line(id), flag(promo.stopped)));
        }
        require(!promo.stopped, STATE)?;
        promo.stopped = true;
        Ok("ok".into())
    }
    fn book(&mut self, f: &Form, actor: usize, quote: bool) -> Answer {
        let user = f.id("user", self.users.len())?;
        let item = f.id("item", self.items.len())?;
        let depot = f.depot()?;
        let qty = f.qty()?;
        let days = f.days()?;
        owner(actor, user)?;
        let member = &self.users[user];
        let product = &self.items[item];
        require(member.enabled, DISABLED)?;
        require(product.active, (409, "inactive"))?;
        let on_loan: i64 = if crate::INDEXED {
            self.checked_out.get(user).copied().unwrap_or_default()
        } else {
            self.rentals
                .iter()
                .filter(|r| r.user == user && matches!(r.state, "held" | "out"))
                .map(|r| r.qty)
                .sum()
        };
        require(on_loan + qty <= member.limit, (409, "limit"))?;
        require(product.stock[depot].free >= qty, STOCK)?;
        let promo = if f.n("promo") == 0 {
            None
        } else {
            Some(f.id("promo", self.promos.len())?)
        };
        let percent = if let Some(i) = promo {
            require(self.promos[i].available(self.day), (409, "promo"))?;
            self.promos[i].percent
        } else {
            0
        };
        let rate = product.rate;
        let gross = qty * rate * days;
        let rent = gross - gross * percent / 100;
        let bond = qty * product.bond;
        let total = rent + bond;
        if quote {
            return Ok(format!("rent={rent} bond={bond} total={total}"));
        }
        require(member.balance >= total, FUNDS)?;
        if let Some(i) = promo {
            self.promos[i].remaining -= 1;
        }
        if crate::INDEXED {
            self.checked_out.resize(self.users.len(), 0);
            self.checked_out[user] += qty;
            self.reviewed.push(false);
        }
        self.money(user, "book", -total);
        let s = &mut self.items[item].stock[depot];
        s.free -= qty;
        s.held += qty;
        self.movement(item, depot, "hold", qty);
        self.rentals.push(Rental {
            user,
            item,
            depot,
            qty,
            state: "held",
            rent,
            bond,
            due: 0,
            rev: 1,
            rate,
            days,
            refund: 0,
            points: 0,
        });
        Ok(format!("rental={} total={total}", self.rentals.len()))
    }
    fn finish(&mut self, f: &Form, index: usize, mut r: Rental) -> Answer {
        let damaged = f.n("damaged");
        let lost = f.n("lost");
        require(damaged + lost <= r.qty, RANGE)?;
        let good = r.qty - damaged - lost;
        let fee = r.fee(self.day, damaged, lost);
        r.refund = r.bond - fee;
        r.points = r.rent / 10;
        r.state = "returned";
        if crate::INDEXED {
            self.checked_out[r.user] -= r.qty;
        }
        self.money(r.user, "return", r.refund);
        self.users[r.user].points += r.points;
        let stock = &mut self.items[r.item].stock[r.depot];
        stock.out -= r.qty;
        stock.free += good;
        stock.repair += damaged;
        self.movement(r.item, r.depot, "good", good);
        self.movement(r.item, r.depot, "damage", damaged);
        self.movement(r.item, r.depot, "lost", lost);
        if damaged > 0 {
            self.open_ticket(r.item, r.depot, damaged, "damaged")
        }
        self.rentals[index] = r;
        Ok(format!("refund={} fee={fee}", r.refund))
    }
    pub(super) fn rent(&mut self, path: &str, f: &Form, actor: usize) -> Answer {
        match path {
            "/book" | "/quote" => return self.book(f, actor, path == "/quote"),
            "/rentals" => {
                let user = f.id("user", self.users.len())?;
                owner(actor, user)?;
                return Ok(list(
                    self.rentals
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.user == user)
                        .map(|(i, r)| {
                            format!("{}:{}:{}:{}:{}", i + 1, r.item + 1, r.qty, r.state, r.rev)
                        }),
                ));
            }
            "/overdue" => {
                return Ok(list(
                    self.rentals
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.late(self.day) > 0)
                        .map(|(i, r)| {
                            format!(
                                "{}:{}:{}:{}",
                                i + 1,
                                r.user + 1,
                                r.late(self.day),
                                r.fee(self.day, 0, 0)
                            )
                        }),
                ))
            }
            _ => (),
        }
        let index = f.id("rental", self.rentals.len())?;
        let mut r = self.rentals[index];
        owner(actor, r.user)?;
        if path == "/rental" {
            return Ok(r.line(index));
        }
        if path == "/receipt" {
            return Ok(r.receipt());
        }
        let expected = if matches!(path, "/cancel" | "/collect") {
            "held"
        } else {
            "out"
        };
        require(r.state == expected, STATE)?;
        rev(r.rev, f.n("rev"))?;
        r.rev += 1;
        let answer = match path {
            "/cancel" => {
                r.refund = r.paid();
                r.state = "cancelled";
                if crate::INDEXED {
                    self.checked_out[r.user] -= r.qty;
                }
                self.money(r.user, "cancel", r.refund);
                let s = &mut self.items[r.item].stock[r.depot];
                s.held -= r.qty;
                s.free += r.qty;
                self.movement(r.item, r.depot, "cancel", r.qty);
                format!("refund={}", r.refund)
            }
            "/collect" => {
                r.due = self.day + r.days;
                r.state = "out";
                let s = &mut self.items[r.item].stock[r.depot];
                s.held -= r.qty;
                s.out += r.qty;
                self.movement(r.item, r.depot, "collect", r.qty);
                format!("due={}", r.due)
            }
            "/extend" => {
                require(self.day <= r.due, (409, "overdue"))?;
                let days = f.days()?;
                let charge = r.rate * r.qty * days;
                require(self.users[r.user].balance >= charge, FUNDS)?;
                self.money(r.user, "extend", -charge);
                r.rent += charge;
                r.due += days;
                format!("due={} charge={charge}", r.due)
            }
            "/return" => return self.finish(f, index, r),
            _ => unreachable!(),
        };
        self.rentals[index] = r;
        Ok(answer)
    }
    pub(super) fn review(&mut self, path: &str, f: &Form, actor: usize) -> Answer {
        match path {
            "/review" => {
                let rental = f.id("rental", self.rentals.len())?;
                let loan = self.rentals[rental];
                owner(actor, loan.user)?;
                require(loan.state == "returned", STATE)?;
                let duplicate = if crate::INDEXED {
                    self.reviewed[rental]
                } else {
                    self.reviews.iter().any(|r| r.rental == rental)
                };
                require(!duplicate, DUPLICATE)?;
                let score = f.bounded("score", 1, 5)?;
                if crate::INDEXED {
                    self.reviewed[rental] = true;
                }
                self.reviews.push(Review {
                    rental,
                    item: loan.item,
                    user: loan.user,
                    score,
                    note: f.text("note").into(),
                    active: true,
                });
                Ok(format!("review={}", self.reviews.len()))
            }
            "/reviews" => {
                let item = f.id("item", self.items.len())?;
                Ok(list(
                    self.reviews
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.active && r.item == item)
                        .map(|(i, r)| format!("{}:{}:{}:{}", i + 1, r.user + 1, r.score, r.note)),
                ))
            }
            "/ratings" => {
                let mut ratings = vec![(0, 0); self.items.len()];
                for r in self.reviews.iter().filter(|r| r.active) {
                    ratings[r.item].0 += 1;
                    ratings[r.item].1 += r.score;
                }
                Ok(list(
                    ratings
                        .into_iter()
                        .enumerate()
                        .filter(|(_, v)| v.0 > 0)
                        .map(|(i, (n, sum))| format!("{}:{n}:{}", i + 1, sum * 100 / n)),
                ))
            }
            _ => {
                let i = f.id("review", self.reviews.len())?;
                let review = &mut self.reviews[i];
                owner(actor, review.user)?;
                require(review.active, STATE)?;
                if path == "/review/edit" {
                    review.score = f.bounded("score", 1, 5)?;
                    review.note = f.text("note").into();
                } else {
                    review.active = false
                }
                Ok("ok".into())
            }
        }
    }
}
