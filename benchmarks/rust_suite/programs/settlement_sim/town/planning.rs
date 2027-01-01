use super::*;

impl Town {
    pub fn port(&self, key: i64) -> [i64; 20] {
        let mut rng = Stream(key * 41 + self.day + 1);
        std::array::from_fn(|k| {
            (ITEM[k][1] + rng.draw() % 16 - 6 + 2 * i64::from(self.known[t::NAVIGATION])).max(1)
        })
    }
    pub fn ship(&mut self, key: i64, capacity: usize, apply: bool) -> String {
        let quotes = self.port(key);
        let mut gains = vec![0; capacity + 1];
        let mut chosen = Vec::new();
        for i in 0..GOODS.len() {
            let available = (self.stock[i] - ITEM[i][2]).max(0) as usize;
            let weight = 1 + i % 4;
            let mut change = gains.clone();
            let mut picked = vec![0; capacity + 1];
            if EXPERT {
                fast::cargo_row(
                    &gains,
                    weight,
                    available,
                    quotes[i],
                    &mut change,
                    &mut picked,
                )
            } else {
                for space in 0..=capacity {
                    for copies in 1..=available.min(space / weight) {
                        let money = gains[space - weight * copies] + quotes[i] * copies as i64;
                        if money > change[space] {
                            change[space] = money;
                            picked[space] = copies;
                        }
                    }
                }
            }
            chosen.push(picked);
            gains = change;
        }
        let net = gains[capacity] - if self.known[t::TRADE] { 5 } else { 12 };
        let mut load = [0; 20];
        if net > 0 {
            let mut space = capacity;
            for i in (0..GOODS.len()).rev() {
                let copies = chosen[i][space];
                load[i] = copies as i64;
                space -= copies * (1 + i % 4);
            }
            if apply {
                self.money += net;
                self.sold += load.iter().sum::<i64>();
                self.fame += 1;
                for (stock, qty) in self.stock.iter_mut().zip(load) {
                    *stock -= qty
                }
            }
        }
        format!("net={} cargo={}", net.max(0), numbers(load))
    }
    fn foot_cost(&self, i: usize) -> Option<i64> {
        let t = self.tiles[i];
        if t.fire > 0 || (t.terrain == 4 && t.wet >= 90) || (t.kind != EMPTY && t.hp == 0) {
            return None;
        }
        if matches!(t.kind, ROAD | HALL) && t.usable() {
            return Some(1);
        }
        Some([2, 4, 5, 3, 6, 7][t.terrain] + t.dirt / 25 + i64::from(t.kind != EMPTY))
    }
    pub fn path(&self, start: usize, end: usize) -> String {
        if self.foot_cost(start).is_none() {
            return "blocked".into();
        }
        let mut best = [1_000_000; 144];
        best[start] = 0;
        let mut done = [false; 144];
        let mut parent = [0; 144];
        while let Some(u) = (0..144)
            .filter(|&i| !done[i] && best[i] < 1_000_000)
            .min_by_key(|&i| (best[i], i))
        {
            done[u] = true;
            if u == end {
                let mut path = vec![u];
                let mut here = u;
                while here != start {
                    here = parent[here];
                    path.push(here)
                }
                return format!("cost={} path={}", best[u], numbers(path.into_iter().rev()));
            }
            for v in adjacent(u) {
                if let Some(cost) = self.foot_cost(v) {
                    if best[u] + cost < best[v] {
                        best[v] = best[u] + cost;
                        parent[v] = u
                    }
                }
            }
        }
        "blocked".into()
    }
    pub fn bridges(&mut self) -> String {
        let dist = routes(&self.tiles).0;
        let serviced: Vec<_> = (0..144)
            .filter(|&i| self.tiles[i].kind > ROAD && self.tiles[i].usable() && dist[i] >= 0)
            .collect();
        let mut bridges = Vec::new();
        for (i, d) in dist.into_iter().enumerate() {
            let tile = self.tiles[i];
            if tile.kind == ROAD && tile.usable() && d >= 0 {
                self.tiles[i].enabled = false;
                let disconnected = routes(&self.tiles).0;
                self.tiles[i].enabled = true;
                let loss = serviced.iter().filter(|&&k| disconnected[k] < 0).count();
                if loss > 0 {
                    bridges.push(format!("{i}:{loss}"))
                }
            }
        }
        numbers(bridges)
    }
    pub fn district(&self, center: usize, radius: i64) -> String {
        let dist = routes(&self.tiles).0;
        let (mut area, mut built, mut reached, mut wet, mut soil, mut dirt, mut damage) =
            (0, 0, 0, 0, 0, 0, 0);
        for (i, tile) in self.tiles.iter().enumerate() {
            if distance::<12>(i, center) > radius {
                continue;
            }
            area += 1;
            built += i64::from(tile.kind > ROAD);
            reached += i64::from(dist[i] >= 0);
            wet += tile.wet;
            soil += tile.soil;
            dirt += tile.dirt;
            if tile.kind != EMPTY {
                damage += 100 - tile.hp
            }
        }
        format!("area={area} built={built} reached={reached} moisture={} soil={} dirt={} damage={damage}",wet/area,soil/area,dirt/area)
    }
    pub fn supply(&self, item: usize, wanted: i64) -> String {
        let mut work = Supply {
            stock: self.stock,
            missing: [0; 20],
            cycles: [0; 32],
        };
        work.make(item, wanted, 0);
        let price = work
            .missing
            .iter()
            .zip(self.price)
            .map(|(n, cost)| n * cost)
            .sum::<i64>();
        let (mut jobs, mut coins, mut power) = (0, price, 0);
        for (plan, cycles) in PLAN.iter().zip(work.cycles) {
            jobs += plan.workers * cycles;
            coins += plan.upkeep * cycles;
            power += plan.power * cycles;
        }
        format!(
            "staff={jobs} coins={coins} energy={power} cycles={} buy={}",
            numbers(work.cycles),
            numbers(work.missing)
        )
    }
    pub fn plan(&self, topic: usize) -> String {
        let mut needed = Vec::new();
        let mut current = Some(topic);
        let mut materials = [0; 20];
        let (mut science, mut money) = (0, 0);
        while let Some(i) = current {
            if self.known[i] {
                break;
            }
            let study = STUDY[i];
            needed.push(TECHNOLOGIES[i]);
            science += study.science;
            money += study.coins;
            materials[study.good] += study.amount;
            current = study.parent;
        }
        format!(
            "topics={} science={science} coins={money} goods={}",
            numbers(needed.into_iter().rev()),
            numbers(materials)
        )
    }
    pub fn drill(&self, key: i64, count: i64) -> String {
        let strength = (2 * self.services()[WATCH]
            + self.stock[g::ARMS] / 6
            + BONUS[self.policy][2]
            + 2 * i64::from(self.known[t::GUARD]))
        .min(18);
        let (mut wins, mut worst, mut rounds, mut log) = (0, i64::MAX, 0, 17);
        for i in 0..count {
            let result = Battle::new(key + i, strength).run();
            wins += result[0];
            worst = worst.min(result[2] - result[3]);
            rounds += result[1];
            log = add(log, result[7]);
        }
        format!("wins={wins} worst={worst} rounds={rounds} checksum={log}")
    }
    pub fn prospect(&self, days: i64) -> String {
        let mut scores = Vec::new();
        for policy in 0..POLICIES.len() {
            let mut island = self.clone();
            island.auto = false;
            island.policy = policy;
            for _ in 0..days {
                island.step()
            }
            scores.push(island.score());
        }
        let best = (0..scores.len()).min_by_key(|&i| -scores[i]).unwrap();
        format!("best={} scores={}", POLICIES[best], numbers(scores))
    }
    pub fn trend(&self, days: usize) -> String {
        let recent = &self.history[self.history.len().saturating_sub(days)..];
        if recent.is_empty() {
            return "none".into();
        }
        let mut result = Vec::new();
        for field in 1..7 {
            let values = recent.iter().map(|r| r[field]);
            let low = values.clone().min().unwrap();
            let high = values.clone().max().unwrap();
            let average = values.sum::<i64>().div_euclid(recent.len() as i64);
            let delta = recent.last().unwrap()[field] - recent[0][field];
            result.push(numbers([low, high, average, delta]));
        }
        result.join(" ")
    }
}

struct Supply {
    stock: [i64; 20],
    missing: [i64; 20],
    cycles: [i64; 32],
}
impl Supply {
    fn make(&mut self, k: usize, n: i64, chain: u32) {
        let used = self.stock[k].min(n);
        self.stock[k] -= used;
        let remaining = n - used;
        if remaining == 0 {
            return;
        }
        let recipe = PLAN.iter().enumerate().find_map(|(i, p)| {
            p.outputs
                .iter()
                .find(|(good, _)| *good == k)
                .map(|&(_, amount)| (i, amount))
        });
        let Some((plan, amount)) = recipe.filter(|_| chain & (1 << k) == 0) else {
            self.missing[k] += remaining;
            return;
        };
        let batches = (remaining + amount - 1) / amount;
        self.cycles[plan] += batches;
        for &(raw, n) in PLAN[plan].inputs {
            self.make(raw, n * batches, chain | (1 << k));
        }
        for &(output, n) in PLAN[plan].outputs {
            self.stock[output] += n * batches;
        }
        self.stock[k] -= remaining;
    }
}
