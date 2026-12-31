use super::*;

impl Item {
    fn line(&self, id: usize) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}",
            id + 1,
            self.name,
            self.rate,
            self.bond,
            flag(self.active),
            self.rev
        )
    }
}
impl Stock {
    pub(super) fn line(&self, id: usize) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}",
            id + 1,
            self.free,
            self.held,
            self.out,
            self.repair,
            self.transit
        )
    }
    pub(super) fn total(&self) -> i64 {
        self.free + self.held + self.out + self.repair + self.transit
    }
}
impl Watch {
    pub(super) fn ready(&self, items: &[Item]) -> bool {
        self.active
            && items[self.item].active
            && items[self.item].stock[self.depot].free >= self.qty
    }
}
impl Desk {
    pub(super) fn movement(&mut self, item: usize, depot: usize, kind: &'static str, qty: i64) {
        if qty > 0 {
            self.movements.push(Movement {
                day: self.day,
                item,
                depot,
                kind,
                qty,
            })
        }
    }
    pub(super) fn inventory(&mut self, path: &str, f: &Form) -> Answer {
        match path {
            "/item/add" => {
                let name = f.text("name");
                let duplicate = if crate::INDEXED {
                    self.item_names.contains(name)
                } else {
                    self.items.iter().any(|i| i.name == name)
                };
                require(!duplicate, DUPLICATE)?;
                let rate = f.n("rate");
                require(rate > 0, RANGE)?;
                if crate::INDEXED {
                    self.item_names.insert(name.to_owned());
                }
                self.items.push(Item {
                    name: name.into(),
                    rate,
                    bond: f.n("bond"),
                    active: true,
                    rev: 1,
                    stock: [Stock::default(); 3],
                });
                return Ok(format!("item={}", self.items.len()));
            }
            "/items" => return Ok(list(self.items.iter().enumerate().map(|(i, t)| t.line(i)))),
            "/available" => {
                let d = f.depot()?;
                return Ok(list(
                    self.items
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| t.active && t.stock[d].free > 0)
                        .map(|(i, t)| format!("{}:{}:{}", i + 1, t.stock[d].free, t.rate)),
                ));
            }
            "/inventory" => {
                let mut totals = Stock::default();
                for s in self.items.iter().flat_map(|i| &i.stock) {
                    totals.free += s.free;
                    totals.held += s.held;
                    totals.out += s.out;
                    totals.repair += s.repair;
                    totals.transit += s.transit;
                }
                return Ok(format!(
                    "free={} held={} out={} repair={} transit={}",
                    totals.free, totals.held, totals.out, totals.repair, totals.transit
                ));
            }
            "/transfers" => {
                return Ok(list(self.transfers.iter().enumerate().map(|(i, t)| {
                    format!(
                        "{}:{}:{}:{}:{}:{}",
                        i + 1,
                        t.item + 1,
                        t.source + 1,
                        t.destination + 1,
                        t.qty,
                        t.state
                    )
                })))
            }
            "/receive" | "/recall" => return self.receive(path, f),
            _ => (),
        }
        let item = f.id("item", self.items.len())?;
        let t = &mut self.items[item];
        match path {
            "/item" => Ok(t.line(item)),
            "/item/price" | "/item/status" => {
                rev(t.rev, f.n("rev"))?;
                if path == "/item/status" {
                    t.active = f.bounded("active", 0, 1)? == 1
                } else {
                    let rate = f.n("rate");
                    require(rate > 0, RANGE)?;
                    t.rate = rate;
                    t.bond = f.n("bond")
                }
                t.rev += 1;
                Ok(format!("rev={}", t.rev))
            }
            "/stock" => Ok(list(t.stock.iter().enumerate().map(|(i, s)| s.line(i)))),
            "/movements" => Ok(list(
                self.movements
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.item == item)
                    .map(|(i, m)| {
                        format!("{}:{}:{}:{}:{}", i + 1, m.day, m.depot + 1, m.kind, m.qty)
                    }),
            )),
            "/stock/add" | "/stock/take" => {
                let depot = f.depot()?;
                let qty = f.qty()?;
                let s = &mut t.stock[depot];
                let kind = if path == "/stock/add" {
                    s.free += qty;
                    "add"
                } else {
                    require(s.free >= qty, STOCK)?;
                    s.free -= qty;
                    "take"
                };
                let free = s.free;
                self.movement(item, depot, kind, qty);
                Ok(format!("free={free}"))
            }
            "/transfer" => {
                let source = f.depot()?;
                let destination = f.id("to", 3)?;
                require(source != destination, (409, "self"))?;
                let qty = f.qty()?;
                let s = &mut t.stock[source];
                require(s.free >= qty, STOCK)?;
                s.free -= qty;
                s.transit += qty;
                self.transfers.push(Transfer {
                    item,
                    source,
                    destination,
                    qty,
                    state: "sent",
                });
                self.movement(item, source, "send", qty);
                Ok(format!("transfer={}", self.transfers.len()))
            }
            _ => unreachable!(),
        }
    }
    fn receive(&mut self, path: &str, f: &Form) -> Answer {
        let id = f.id("transfer", self.transfers.len())?;
        let transfer = &mut self.transfers[id];
        require(transfer.state == "sent", STATE)?;
        let (item, qty) = (transfer.item, transfer.qty);
        let (depot, kind) = if path == "/receive" {
            transfer.state = "received";
            (transfer.destination, "receive")
        } else {
            transfer.state = "recalled";
            (transfer.source, "recall")
        };
        self.items[item].stock[transfer.source].transit -= qty;
        self.items[item].stock[depot].free += qty;
        self.movement(item, depot, kind, qty);
        Ok("ok".into())
    }
    pub(super) fn open_ticket(&mut self, item: usize, depot: usize, qty: i64, note: &str) {
        self.tickets.push(Ticket {
            item,
            depot,
            qty,
            note: note.into(),
            state: "open",
            rev: 1,
        })
    }
    pub(super) fn repair(&mut self, path: &str, f: &Form) -> Answer {
        if path == "/tickets" {
            return Ok(list(self.tickets.iter().enumerate().map(|(i, t)| {
                format!("{}:{}:{}:{}", i + 1, t.item + 1, t.qty, t.state)
            })));
        }
        if path == "/repair/open" {
            let item = f.id("item", self.items.len())?;
            let depot = f.depot()?;
            let qty = f.qty()?;
            let stock = &mut self.items[item].stock[depot];
            require(stock.free >= qty, STOCK)?;
            stock.free -= qty;
            stock.repair += qty;
            self.movement(item, depot, "repair", qty);
            self.open_ticket(item, depot, qty, f.text("note"));
            return Ok(format!("ticket={}", self.tickets.len()));
        }
        let id = f.id("ticket", self.tickets.len())?;
        let t = &mut self.tickets[id];
        if path == "/ticket" {
            return Ok(format!(
                "{}:{}:{}:{}:{}:{}:{}",
                id + 1,
                t.item + 1,
                t.depot + 1,
                t.qty,
                t.note,
                t.state,
                t.rev
            ));
        }
        require(t.state == "open", STATE)?;
        rev(t.rev, f.n("rev"))?;
        t.rev += 1;
        if path == "/repair/note" {
            t.note = f.text("note").into();
            return Ok(format!("rev={}", t.rev));
        }
        let (item, depot, qty) = (t.item, t.depot, t.qty);
        let s = &mut self.items[item].stock[depot];
        s.repair -= qty;
        let kind = if path == "/repair/fix" {
            t.state = "fixed";
            s.free += qty;
            "fix"
        } else {
            t.state = "scrapped";
            "scrap"
        };
        self.movement(item, depot, kind, qty);
        Ok("ok".into())
    }

    pub(super) fn watch(&mut self, path: &str, f: &Form, actor: usize) -> Answer {
        if path == "/unwatch" {
            let id = f.id("watch", self.watches.len())?;
            let watch = &mut self.watches[id];
            owner(actor, watch.user)?;
            require(watch.active, STATE)?;
            watch.active = false;
            return Ok("ok".into());
        }
        let user = f.id("user", self.users.len())?;
        owner(actor, user)?;
        if path == "/watch" {
            let item = f.id("item", self.items.len())?;
            let depot = f.depot()?;
            let qty = f.qty()?;
            require(
                !self
                    .watches
                    .iter()
                    .any(|w| w.active && w.item == item && w.depot == depot && w.user == user),
                DUPLICATE,
            )?;
            self.watches.push(Watch {
                user,
                item,
                depot,
                qty,
                active: true,
            });
            return Ok(format!("watch={}", self.watches.len()));
        }
        Ok(list(
            self.watches
                .iter()
                .enumerate()
                .filter(|(_, w)| w.active && w.user == user)
                .filter_map(|(i, w)| {
                    let ready = w.ready(&self.items);
                    let row = format!("{}:{}:{}", i + 1, w.item + 1, w.depot + 1);
                    if path == "/watches" {
                        Some(format!("{row}:{}:{}", w.qty, flag(ready)))
                    } else if ready {
                        Some(format!("{row}:{}", self.items[w.item].stock[w.depot].free))
                    } else {
                        None
                    }
                }),
        ))
    }
}
