use super::*;

fn state_name(value: &str) -> Answer<()> {
    syntax(matches!(
        value,
        "any" | "ready" | "waiting" | "leased" | "dead"
    ))
}
fn mutable_entry(queue: &mut Queue, id: i64) -> Answer<&mut Entry> {
    let idx = queue.index(id)?;
    check(queue.entries[idx].lease.is_none(), "busy")?;
    Ok(&mut queue.entries[idx])
}

impl State {
    fn queue(&self, q: &str) -> Answer<&Queue> {
        self.queues.get(name(q)?).ok_or("missing")
    }
    fn queue_mut(&mut self, q: &str) -> Answer<&mut Queue> {
        self.queues.get_mut(name(q)?).ok_or("missing")
    }
    fn selector(&self, sel: &str) -> Answer<()> {
        check(
            sel == "ALL" || self.filters.contains_key(name(sel)?),
            "missing",
        )
    }
    fn producer(&mut self, p: &str) -> Answer<&mut Producer> {
        Ok(self.producers.entry(name(p)?.to_string()).or_default())
    }
    fn selected<'a>(&'a self, q: &str, sel: &str) -> Answer<Vec<&'a Entry>> {
        self.selector(sel)?;
        Ok(self
            .queue(q)?
            .entries
            .iter()
            .filter(|e| passes(&self.filters, sel, &e.event, e.priority, self.now))
            .collect())
    }
    fn report(&self, q: &str, sel: &str) -> Answer {
        let mut ages = Vec::new();
        let (mut size, mut attempts) = (0, 0);
        for entry in self.selected(q, sel)? {
            ages.push(self.now - entry.event.birth);
            size += entry.event.body.len();
            attempts += entry.attempts;
        }
        let n = ages.len();
        if n == 0 {
            return Ok("REPORT 0 0 0 0 0 0 0".into());
        }
        ages.sort_unstable();
        Ok(format!(
            "REPORT {n} {size} {} {} {} {} {attempts}",
            ages[0],
            ages[n - 1],
            ages[n / 2],
            ages[n * 99 / 100]
        ))
    }
    fn group(&self, q: &str, sel: &str, field: &str) -> Answer {
        syntax(matches!(
            field,
            "topic" | "key" | "producer" | "state" | "priority" | "worker"
        ))?;
        let mut grouped = BTreeMap::new();
        for entry in self.selected(q, sel)? {
            let key = match field {
                "topic" => entry.event.topic.clone(),
                "key" => entry.event.key.clone(),
                "producer" => entry.event.producer.clone(),
                "state" => entry.state(self.now).into(),
                "priority" => entry.priority.to_string(),
                _ => entry.owner().into(),
            };
            let agg = grouped.entry(key).or_insert((0, 0, 0));
            agg.0 += 1;
            agg.1 += entry.event.body.len();
            agg.2 += entry.priority;
        }
        let rows = grouped
            .into_iter()
            .map(|(key, (count, bytes, sum))| format!("{key}:{count}:{bytes}:{sum}"));
        Ok(format!("GROUP {}", list(rows)))
    }
    fn scan(&self, q: &str, state: &str, sel: &str, order: &str, limit: &str) -> Answer {
        let count = positive(limit)? as usize;
        state_name(state)?;
        syntax(matches!(order, "id" | "priority" | "age" | "attempts"))?;
        let mut rows = self.selected(q, sel)?;
        rows.retain(|e| state == "any" || e.state(self.now) == state);
        rows.sort_unstable_by_key(|e| {
            let rank = match order {
                "id" => 0,
                "priority" => -e.priority,
                "age" => e.event.birth,
                _ => -e.attempts,
            };
            (rank, e.event.id)
        });
        let result = rows.into_iter().take(count).map(|e| {
            format!(
                "{}:{}:{}:{}",
                e.event.id,
                e.state(self.now),
                e.priority,
                e.attempts
            )
        });
        Ok(format!("ROWS {}", list(result)))
    }
    fn route_command(&self, words: &[&str]) -> Answer {
        let [_, prefix @ .., p, t, k, prio, b] = words else {
            return Err("syntax");
        };
        let event = Event::new(p, t, k, prio, b, self.now)?;
        match (words[0], prefix) {
            ("TEST", [sel]) => {
                self.selector(sel)?;
                Ok(format!(
                    "MATCH {}",
                    u8::from(passes(&self.filters, sel, &event, event.priority, self.now))
                ))
            }
            ("WHY", [q]) => {
                let result = self.queue(q)?.bindings.iter().map(|binding| {
                    if !binding.pattern.matches(t) {
                        "P".to_string()
                    } else if passes(
                        &self.filters,
                        &binding.selector,
                        &event,
                        event.priority,
                        self.now,
                    ) {
                        "Y".into()
                    } else {
                        "F".into()
                    }
                });
                Ok(format!("WHY {}", list(result)))
            }
            ("ROUTE", []) => {
                let routes = self
                    .queues
                    .iter()
                    .filter(|(_, queue)| queue.routes(&self.filters, &event, self.now))
                    .map(|(q, _)| q);
                Ok(format!("ROUTE {}", names(routes)))
            }
            _ => Err("syntax"),
        }
    }
    pub fn execute(&mut self, words: &[&str]) -> Answer {
        let now = self.now;
        match words {
            ["QUEUE" | "CONFIG", q, cap, attempts, backoff] => {
                let config = Config {
                    capacity: bounded(cap, 1, 4096)? as usize,
                    attempts: bounded(attempts, 1, 32)?,
                    backoff: number(backoff)?,
                };
                if words[0] == "QUEUE" {
                    check(!self.queues.contains_key(name(q)?), "exists")?;
                    self.queues.insert(
                        (*q).into(),
                        Queue {
                            bindings: Vec::new(),
                            entries: Vec::new(),
                            config,
                            paused: false,
                        },
                    );
                } else {
                    let queue = self.queue_mut(q)?;
                    check(queue.entries.len() <= config.capacity, "full")?;
                    queue.config = config;
                }
            }
            ["REMOVE", q] => {
                check(self.queue(q)?.entries.is_empty(), "busy")?;
                self.queues.remove(*q);
            }
            ["PAUSE" | "RESUME", q] => self.queue_mut(q)?.paused = words[0] == "PAUSE",
            ["QUEUES"] => return Ok(format!("QUEUES {}", names(self.queues.keys()))),
            ["INFO", q] => return Ok(self.queue(q)?.info(q, now)),
            ["STATS"] => {
                let c = &self.counts;
                return Ok(format!(
                    "STATS {now} {} {} {} {} {} {} {} {}",
                    c.accepted,
                    c.copies,
                    c.delivered,
                    c.acked,
                    c.expired,
                    c.buried,
                    c.dropped,
                    self.retained.len()
                ));
            }
            ["TICK", delta] => return Ok(self.tick(number(delta)?)),
            ["FILTER", sel, expr @ ..] => {
                name(sel)?;
                check(*sel != "ALL" && !self.filters.contains_key(*sel), "exists")?;
                self.filters.insert((*sel).into(), Expr::parse(expr)?);
            }
            ["UNFILTER", sel] => {
                self.selector(sel)?;
                check(
                    *sel != "ALL"
                        && !self
                            .queues
                            .values()
                            .any(|q| q.bindings.iter().any(|b| b.selector == *sel)),
                    "busy",
                )?;
                self.filters.remove(*sel);
            }
            ["FILTERS"] => return Ok(format!("FILTERS {}", names(self.filters.keys()))),
            ["BIND" | "UNBIND", q, p, sel] => {
                let pattern = Pattern::new(p)?;
                self.selector(sel)?;
                let bindings = &mut self.queue_mut(q)?.bindings;
                let found = bindings
                    .iter()
                    .position(|b| b.pattern.text == *p && b.selector == *sel);
                if words[0] == "BIND" {
                    check(found.is_none(), "exists")?;
                    bindings.push(Binding {
                        pattern,
                        selector: (*sel).into(),
                    });
                } else {
                    bindings.remove(found.ok_or("missing")?);
                }
            }
            ["BINDINGS", q] => {
                let rows = self
                    .queue(q)?
                    .bindings
                    .iter()
                    .map(|b| format!("{}:{}", b.pattern.text, b.selector));
                return Ok(format!("BINDINGS {}", list(rows)));
            }
            ["MATCH", p, t] => {
                return Ok(format!(
                    "MATCH {}",
                    u8::from(Pattern::new(p)?.matches(topic(t, false)?))
                ))
            }
            ["TEST" | "WHY" | "ROUTE", ..] => return self.route_command(words),
            ["PUB", p, seq, t, k, prio, delay, ttl, keep, b] => {
                let mut event = Event::new(p, t, k, prio, b, now)?;
                event.seq = positive(seq)?;
                event.due += number(delay)?;
                let ttl = number(ttl)?;
                if ttl > 0 {
                    event.expires = now + ttl
                }
                return self.publish(event, bounded(keep, 0, 1)? != 0);
            }
            ["PRODUCER", p] => {
                let (seq, id) = self
                    .producers
                    .get(name(p)?)
                    .map_or((0, 0), |p| (p.seq, p.id));
                return Ok(format!("PRODUCER {seq} {id}"));
            }
            ["RULE", p, action, pattern] => {
                syntax(matches!(*action, "ALLOW" | "DENY"))?;
                let rule = Pattern::new(pattern)?;
                self.producer(p)?.rules.push((*action == "ALLOW", rule));
            }
            ["RULES", p] => {
                let rules = self
                    .producers
                    .get(name(p)?)
                    .into_iter()
                    .flat_map(|p| p.rules.iter())
                    .map(|(allow, p)| {
                        format!("{}:{}", if *allow { "ALLOW" } else { "DENY" }, p.text)
                    });
                return Ok(format!("RULES {}", list(rules)));
            }
            ["CLEAR", p] => self.producer(p)?.rules.clear(),
            ["QUOTA", p, cap, rate] => {
                let capacity = positive(cap)?;
                let quota = Quota {
                    capacity,
                    refill: number(rate)?,
                    balance: capacity,
                    updated: now,
                };
                self.producer(p)?.quota = Some(quota);
            }
            ["UNLIMIT", p] => self.producer(p)?.quota = None,
            ["BALANCE", p] => {
                let quota = self.producers.get(name(p)?).and_then(|p| p.quota.as_ref());
                let value = quota.map_or_else(|| "-".into(), |q| q.available(now).to_string());
                return Ok(format!("BALANCE {value}"));
            }
            ["RETAINED", p] => {
                let pattern = Pattern::new(p)?;
                let mut rows: Vec<_> = self
                    .retained
                    .iter()
                    .filter(|(t, _)| pattern.matches(t))
                    .collect();
                rows.sort_unstable_by_key(|(t, _)| *t);
                return Ok(format!(
                    "RETAINED {}",
                    list(rows.into_iter().map(|(t, e)| format!("{t}:{}", e.id)))
                ));
            }
            ["FORGET", p] => {
                let pattern = Pattern::new(p)?;
                let before = self.retained.len();
                self.retained.retain(|t, _| !pattern.matches(t));
                return Ok(format!("FORGOT {}", before - self.retained.len()));
            }
            ["REPLAY", q] => return self.replay(q),
            ["FETCH", q, worker, count, duration] => {
                let queue = self.queues.get_mut(name(q)?).ok_or("missing")?;
                return Ok(queue.fetch(
                    now,
                    name(worker)?,
                    positive(count)? as usize,
                    positive(duration)?,
                    &mut self.counts,
                ));
            }
            ["ACK" | "NACK" | "REJECT", q, w, r] | ["EXTEND", q, w, r, _] => {
                let delta = if words.len() == 5 {
                    positive(words[4])?
                } else {
                    0
                };
                let queue = self.queues.get_mut(name(q)?).ok_or("missing")?;
                queue.resolve(words[0], name(w)?, number(r)?, delta, now, &mut self.counts)?;
            }
            ["ACKTO", q, w, r] => {
                name(w)?;
                let cutoff = number(r)?;
                let queue = self.queue_mut(q)?;
                let before = queue.entries.len();
                queue.entries.retain(|e| {
                    !e.lease
                        .as_ref()
                        .is_some_and(|l| l.owner == *w && l.receipt <= cutoff)
                });
                let acked = before - queue.entries.len();
                self.counts.acked += acked as i64;
                return Ok(format!("ACKED {acked}"));
            }
            ["DISCONNECT", w] => {
                name(w)?;
                let mut count = 0;
                for queue in self.queues.values_mut() {
                    for entry in &mut queue.entries {
                        if entry.lease.as_ref().is_some_and(|l| l.owner == *w) {
                            entry.fail(now, queue.config, false, &mut self.counts);
                            count += 1;
                        }
                    }
                }
                return Ok(format!("RELEASED {count}"));
            }
            ["LEASES", w] => {
                name(w)?;
                let mut leases = Vec::new();
                for (q, queue) in &self.queues {
                    for entry in &queue.entries {
                        if let Some(l) = &entry.lease {
                            if l.owner == *w {
                                leases.push((l.receipt, q, entry.event.id, l.deadline))
                            }
                        }
                    }
                }
                leases.sort_unstable();
                return Ok(format!(
                    "LEASES {}",
                    list(
                        leases
                            .into_iter()
                            .map(|(r, q, id, d)| format!("{r}:{q}:{id}:{d}"))
                    )
                ));
            }
            ["INSPECT", q, id] => {
                let queue = self.queue(q)?;
                return Ok(queue.entries[queue.index(number(id)?)?].inspect(now));
            }
            ["RETRY", q, id, delay] => {
                let due = now + number(delay)?;
                let queue = self.queue_mut(q)?;
                let idx = queue.index(number(id)?)?;
                let entry = &mut queue.entries[idx];
                check(entry.dead, "state")?;
                entry.dead = false;
                entry.attempts = 0;
                entry.due = due;
            }
            ["PRIORITY", q, id, prio] => {
                mutable_entry(self.queue_mut(q)?, number(id)?)?.priority = priority(prio)?
            }
            ["CANCEL", q, id] => {
                let queue = self.queue_mut(q)?;
                let i = queue.index(number(id)?)?;
                check(queue.entries[i].lease.is_none(), "busy")?;
                queue.entries.remove(i);
            }
            ["PURGE", q, state] => {
                state_name(state)?;
                check(*state != "leased", "busy")?;
                let queue = self.queue_mut(q)?;
                let before = queue.entries.len();
                queue
                    .entries
                    .retain(|e| e.lease.is_some() || (*state != "any" && *state != e.state(now)));
                return Ok(format!("PURGED {}", before - queue.entries.len()));
            }
            ["MOVE" | "COPY", src, dst, id] => {
                syntax(src != dst)?;
                let id = number(id)?;
                let source = self.queue(src)?;
                let index = source.index(id)?;
                let entry = &source.entries[index];
                check(entry.lease.is_none(), "busy")?;
                let target = self.queue(dst)?;
                check(target.index(id).is_err(), "exists")?;
                check(!target.full(), "full")?;
                let mut copy = Entry::new(Rc::clone(&entry.event));
                copy.priority = entry.priority;
                copy.due = now;
                if words[0] == "MOVE" {
                    self.queue_mut(src)?.entries.remove(index);
                }
                self.queue_mut(dst)?.entries.push(copy);
                self.counts.copies += 1;
            }
            ["SCAN", q, state, sel, order, limit] => return self.scan(q, state, sel, order, limit),
            ["GROUP", q, sel, field] => return self.group(q, sel, field),
            ["REPORT", q, sel] => return self.report(q, sel),
            ["AUDIT"] => self.audit()?,
            _ => return Err("syntax"),
        }
        Ok("OK".into())
    }
}
