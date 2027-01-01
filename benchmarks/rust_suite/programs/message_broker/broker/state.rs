use super::*;

#[derive(Clone)]
pub(super) struct Event {
    pub id: i64,
    pub producer: String,
    pub seq: i64,
    pub topic: String,
    pub key: String,
    pub priority: i64,
    pub birth: i64,
    pub due: i64,
    pub expires: i64,
    pub body: String,
}
impl Event {
    pub fn new(p: &str, t: &str, k: &str, prio: &str, b: &str, now: i64) -> Answer<Self> {
        Ok(Self {
            id: 0,
            producer: name(p)?.into(),
            seq: 0,
            topic: topic(t, false)?.into(),
            key: name(k)?.into(),
            priority: priority(prio)?,
            birth: now,
            due: now,
            expires: 0,
            body: name(b)?.into(),
        })
    }
    pub fn expired(&self, now: i64) -> bool {
        self.expires != 0 && self.expires <= now
    }
}

#[derive(Clone)]
pub(super) struct Lease {
    pub owner: String,
    pub deadline: i64,
    pub receipt: i64,
}
#[derive(Clone)]
pub(super) struct Entry {
    pub event: Rc<Event>,
    pub due: i64,
    pub priority: i64,
    pub attempts: i64,
    pub dead: bool,
    pub lease: Option<Lease>,
}
impl Entry {
    pub fn new(event: Rc<Event>) -> Self {
        Self {
            due: event.due,
            priority: event.priority,
            event,
            attempts: 0,
            dead: false,
            lease: None,
        }
    }
    pub fn state(&self, now: i64) -> &'static str {
        if self.dead {
            "dead"
        } else if self.lease.is_some() {
            "leased"
        } else if self.due > now {
            "waiting"
        } else {
            "ready"
        }
    }
    pub fn owner(&self) -> &str {
        self.lease.as_ref().map_or("-", |l| &l.owner)
    }
    pub fn fail(&mut self, now: i64, config: Config, reject: bool, counters: &mut Counters) {
        self.lease = None;
        if reject || self.attempts >= config.attempts {
            self.dead = true;
            counters.buried += 1;
        } else {
            self.due = now + config.backoff * self.attempts;
        }
    }
    pub fn inspect(&self, now: i64) -> String {
        let ev = &self.event;
        let (receipt, deadline) = self
            .lease
            .as_ref()
            .map_or((0, 0), |l| (l.receipt, l.deadline));
        format!(
            "ITEM {} {} {} {} {} {} {} {} {} {} {}",
            ev.id,
            ev.topic,
            ev.key,
            self.priority,
            ev.body,
            self.state(now),
            self.attempts,
            self.owner(),
            receipt,
            deadline,
            ev.expires
        )
    }
}
#[derive(Clone, Copy)]
pub(super) struct Config {
    pub capacity: usize,
    pub attempts: i64,
    pub backoff: i64,
}
#[derive(Clone)]
pub(super) struct Binding {
    pub pattern: Pattern,
    pub selector: String,
}
pub(super) type Filters = HashMap<String, Expr>;
pub(super) fn passes(
    filters: &Filters,
    selector: &str,
    event: &Event,
    priority: i64,
    now: i64,
) -> bool {
    selector == "ALL" || filters[selector].evaluate(event, priority, now)
}
#[derive(Clone)]
pub(super) struct Queue {
    pub bindings: Vec<Binding>,
    pub entries: Vec<Entry>,
    pub config: Config,
    pub paused: bool,
}
impl Queue {
    pub fn routes(&self, filters: &Filters, event: &Event, now: i64) -> bool {
        self.bindings.iter().any(|b| {
            b.pattern.matches(&event.topic)
                && passes(filters, &b.selector, event, event.priority, now)
        })
    }
    pub fn index(&self, id: i64) -> Answer<usize> {
        self.entries
            .iter()
            .position(|e| e.event.id == id)
            .ok_or("missing")
    }
    pub fn full(&self) -> bool {
        self.entries.len() >= self.config.capacity
    }
    pub fn info(&self, name: &str, now: i64) -> String {
        let mut counts = [0; 4];
        for entry in &self.entries {
            counts[match entry.state(now) {
                "ready" => 0,
                "waiting" => 1,
                "leased" => 2,
                _ => 3,
            }] += 1;
        }
        let mode = if self.paused { "paused" } else { "running" };
        let Config {
            capacity,
            attempts,
            backoff,
        } = self.config;
        let [r, w, l, d] = counts;
        format!("INFO {name} {mode} {capacity} {attempts} {backoff} {r} {w} {l} {d}")
    }
    pub fn fetch(
        &mut self,
        now: i64,
        worker: &str,
        count: usize,
        duration: i64,
        counters: &mut Counters,
    ) -> String {
        if self.paused {
            return "DATA -".into();
        }
        if EXPERT {
            return fast::fetch(&mut self.entries, now, worker, count, duration, counters);
        }
        let mut ready: Vec<_> = self
            .entries
            .iter_mut()
            .filter(|e| e.state(now) == "ready")
            .collect();
        ready.sort_unstable_by_key(|e| (-e.priority, e.event.id));
        let rows = ready.into_iter().take(count).map(|entry| {
            entry.attempts += 1;
            counters.delivered += 1;
            let receipt = counters.delivered;
            entry.lease = Some(Lease {
                receipt,
                deadline: now + duration,
                owner: worker.into(),
            });
            let ev = &entry.event;
            format!(
                "{}:{}:{}:{}:{}:{}",
                receipt, ev.id, entry.attempts, ev.topic, ev.key, ev.body
            )
        });
        format!("DATA {}", list(rows))
    }
    pub fn resolve(
        &mut self,
        action: &str,
        worker: &str,
        receipt: i64,
        delta: i64,
        now: i64,
        counters: &mut Counters,
    ) -> Answer<()> {
        let idx = self
            .entries
            .iter()
            .position(|entry| entry.lease.as_ref().is_some_and(|l| l.receipt == receipt))
            .ok_or("receipt")?;
        let lease = self.entries[idx].lease.as_mut().unwrap();
        check(lease.owner == worker, "owner")?;
        match action {
            "ACK" => {
                if EXPERT {
                    self.entries.swap_remove(idx);
                } else {
                    self.entries.remove(idx);
                }
                counters.acked += 1;
            }
            "EXTEND" => lease.deadline += delta,
            _ => self.entries[idx].fail(now, self.config, action == "REJECT", counters),
        }
        Ok(())
    }
}
#[derive(Clone)]
pub(super) struct Quota {
    pub capacity: i64,
    pub refill: i64,
    pub balance: i64,
    pub updated: i64,
}
impl Quota {
    pub fn available(&self, now: i64) -> i64 {
        let elapsed = (now - self.updated).min(self.capacity);
        self.capacity.min(self.balance + elapsed * self.refill)
    }
}
#[derive(Clone, Default)]
pub(super) struct Producer {
    pub seq: i64,
    pub id: i64,
    pub rules: Vec<(bool, Pattern)>,
    pub quota: Option<Quota>,
}
#[derive(Default, Clone)]
pub(super) struct Counters {
    pub accepted: i64,
    pub copies: i64,
    pub delivered: i64,
    pub acked: i64,
    pub expired: i64,
    pub buried: i64,
    pub dropped: i64,
}
#[derive(Default, Clone)]
pub(super) struct State {
    pub queues: HashMap<String, Queue>,
    pub filters: Filters,
    pub producers: HashMap<String, Producer>,
    pub retained: HashMap<String, Rc<Event>>,
    pub now: i64,
    pub counts: Counters,
}
impl State {
    pub fn tick(&mut self, delta: i64) -> String {
        self.now += delta;
        let now = self.now;
        let mut expired = 0;
        let mut timed_out = 0;
        self.retained.retain(|_, e| !e.expired(now));
        for queue in self.queues.values_mut() {
            queue.entries.retain_mut(|entry| {
                if entry.event.expired(now) {
                    expired += 1;
                    return false;
                }
                if entry.lease.as_ref().is_some_and(|l| l.deadline <= now) {
                    timed_out += 1;
                    entry.fail(now, queue.config, false, &mut self.counts);
                }
                true
            });
        }
        self.counts.expired += expired;
        format!("TIME {now} {expired} {timed_out}")
    }
    pub fn publish(&mut self, mut event: Event, keep: bool) -> Answer {
        let producer = self.producers.entry(event.producer.clone()).or_default();
        if event.seq <= producer.seq {
            return Ok(format!("DUP {} {}", producer.seq, producer.id));
        }
        if let Some((allow, _)) = producer
            .rules
            .iter()
            .rev()
            .find(|(_, p)| p.matches(&event.topic))
        {
            check(*allow, "denied")?;
        }
        if let Some(quota) = &mut producer.quota {
            let available = quota.available(self.now);
            check(available > 0, "limited")?;
            quota.balance = available - 1;
            quota.updated = self.now;
        }
        self.counts.accepted += 1;
        event.id = self.counts.accepted;
        producer.id = event.id;
        producer.seq = event.seq;
        let shared = Rc::new(event);
        let (mut copies, mut drops) = (0, 0);
        for queue in self.queues.values_mut() {
            if queue.routes(&self.filters, &shared, self.now) {
                if queue.full() {
                    drops += 1
                } else {
                    queue.entries.push(Entry::new(Rc::clone(&shared)));
                    copies += 1;
                }
            }
        }
        self.counts.copies += copies;
        self.counts.dropped += drops;
        if keep {
            self.retained
                .insert(shared.topic.clone(), Rc::clone(&shared));
        }
        Ok(format!("PUB {} {copies} {drops}", shared.id))
    }
    pub fn replay(&mut self, q: &str) -> Answer {
        let queue = self.queues.get_mut(name(q)?).ok_or("missing")?;
        let mut offered: Vec<_> = self.retained.values().collect();
        offered.sort_unstable_by_key(|e| e.id);
        let (mut copies, mut duplicates, mut drops) = (0, 0, 0);
        for event in offered {
            if !queue.routes(&self.filters, event, self.now) {
                continue;
            }
            if queue.index(event.id).is_ok() {
                duplicates += 1
            } else if queue.full() {
                drops += 1
            } else {
                queue.entries.push(Entry::new(Rc::clone(event)));
                copies += 1
            }
        }
        self.counts.copies += copies;
        self.counts.dropped += drops;
        Ok(format!("REPLAY {copies} {duplicates} {drops}"))
    }
    pub fn audit(&self) -> Answer<()> {
        let c = &self.counts;
        let mut receipts = HashSet::new();
        let mut items = 0i64;
        let mut dead = 0;
        for queue in self.queues.values() {
            check(queue.entries.len() <= queue.config.capacity, "capacity")?;
            for binding in &queue.bindings {
                check(
                    binding.selector == "ALL" || self.filters.contains_key(&binding.selector),
                    "selector",
                )?;
            }
            let mut ids = HashSet::new();
            for entry in &queue.entries {
                let event = &entry.event;
                items += 1;
                dead += i64::from(entry.dead);
                check(!event.expired(self.now) && event.birth <= self.now, "age")?;
                check(
                    (1..=c.accepted).contains(&event.id) && ids.insert(event.id),
                    "identity",
                )?;
                check(
                    self.producers
                        .get(&event.producer)
                        .is_some_and(|p| p.seq >= event.seq),
                    "producer",
                )?;
                if let Some(lease) = &entry.lease {
                    check(
                        !entry.dead && entry.attempts > 0 && lease.deadline > self.now,
                        "lease",
                    )?;
                    check(
                        (1..=c.delivered).contains(&lease.receipt)
                            && receipts.insert(lease.receipt),
                        "receipt",
                    )?;
                }
            }
        }
        for (topic, event) in &self.retained {
            check(
                event.topic == *topic && !event.expired(self.now) && event.id <= c.accepted,
                "retained",
            )?;
        }
        check(
            c.acked + receipts.len() as i64 <= c.delivered
                && items + c.acked + c.expired <= c.copies
                && dead <= c.buried,
            "counts",
        )
    }
}
