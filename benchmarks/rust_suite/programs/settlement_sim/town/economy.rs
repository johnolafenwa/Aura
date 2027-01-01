//! Weather, production and the end-of-day settlement run in that order.
//! Only the climate stage observes neighboring tiles through a snapshot.
use super::*;
type Draws = [i64; 6];
type Services = [i64; 32];

impl Town {
    fn climate(&mut self, season: usize, draws: Draws) {
        let calendar = [b"0011112355", b"0001222235", b"0001112335", b"0044444155"];
        let roll = (draws[0] % 10) as usize;
        self.weather = if self.next_weather < 0 {
            (calendar[season][roll] - b'0') as usize
        } else {
            self.next_weather as usize
        };
        self.next_weather = -1;
        let w = self.weather;
        let change = [1, 9, -10, 17, -4, 3][w] + [2, -3, 1, -1][season];
        let old = self.tiles.map(|tile| (tile.dirt, tile.fire));
        for (i, tile) in self.tiles.iter_mut().enumerate() {
            if i == 78 {
                continue;
            }
            let bias = match tile.terrain {
                3 | 4 => 3,
                5 => -2,
                _ => 0,
            };
            tile.wet = (tile.wet + change + bias).clamp(0, 100);
            let mut dirt = 4 * tile.dirt;
            let mut divisor = 4;
            let mut burning = false;
            for j in adjacent(i) {
                dirt += old[j].0;
                divisor += 1;
                burning |= old[j].1 > 0;
            }
            tile.dirt = (dirt / divisor - if w == 1 { 3 } else { 1 }).max(0);
            let mut grow = if (35..=80).contains(&tile.wet) { 2 } else { -2 };
            if tile.kind == PARK {
                grow += 3;
                tile.dirt = (tile.dirt - 5).max(0)
            }
            tile.soil = (tile.soil + grow - tile.dirt / 20).clamp(0, 100);
            let rain = matches!(w, 1 | 3);
            if rain {
                tile.fire = (tile.fire - 2).max(0)
            }
            if tile.fire > 0 {
                tile.hp = (tile.hp - 12).max(0);
                tile.fire -= 1;
                tile.dirt = (tile.dirt + 6).min(100);
            } else if tile.kind != EMPTY
                && tile.wet < 60
                && !rain
                && burning
                && (draws[1] + i as i64 * 19) % 7 < 2
            {
                tile.fire = 2;
            }
            if w == 3 && (draws[2] + i as i64 * 23) % 13 == 0 {
                tile.hp = (tile.hp - 8).max(0)
            }
        }
    }
    fn event_of_day(&mut self, draws: Draws) {
        self.event = 0;
        if self.day % 5 != 0 {
            return;
        }
        self.event = 1 + draws[3] % 12;
        let k = (draws[4] % 20) as usize;
        let power = 3 + draws[5] % 7;
        let target = (draws[2] % 144) as usize;
        match self.event {
            1 => self.stock[k] += 2 * power,
            2 => self.storm(target, 2),
            3 => {
                self.people += power / 2;
                self.fame += 1
            }
            4 => {
                self.money += 3 * power;
                self.science += power
            }
            5 => {
                self.health =
                    (self.health - (power * 2 - 4 * self.services()[CLINIC]).max(0)).max(0)
            }
            6 => {
                if !matches!(self.tiles[target].kind, HALL | EMPTY) {
                    self.tiles[target].fire = 3
                }
            }
            7 => self.price[k] = (self.price[k] + power).min(100),
            8 => {
                self.morale = (self.morale + power).min(100);
                self.stock[g::BREAD] = (self.stock[g::BREAD] - power).max(0)
            }
            9 => self.money = (self.money - 4 * power).max(0),
            10 => {
                for tile in &mut self.tiles {
                    if matches!(tile.kind, FARM | GARDEN | FLAX) {
                        tile.soil = (tile.soil - 3 * power).max(0)
                    }
                }
            }
            11 => {
                self.stock[g::ARMS] += power;
                self.stock[g::TOOLS] += power
            }
            _ => {
                let _ = self.post(k, power, 4);
            }
        }
    }
    fn governor(&mut self, draws: Draws) {
        let services = self.services();
        self.policy = if self.health < 55 || self.morale < 45 {
            p::WELFARE
        } else if self.day % 12 >= 10 {
            p::DEFENSE
        } else if self.people < 35 {
            p::GROWTH
        } else if self.learned() < 7 {
            p::LEARNING
        } else if self.day % 3 != 0 {
            p::INDUSTRY
        } else {
            0
        };
        let broken = self
            .tiles
            .iter()
            .enumerate()
            .filter(|(_, t)| !matches!(t.kind, EMPTY | HALL) && (t.hp < 65 || t.fire > 0))
            .map(|(i, t)| (t.hp - 15 * t.fire, i))
            .min();
        if let Some((_, i)) = broken {
            let _ = self.modify(i, "repair", 0);
        }
        for topic in 0..STUDY.len() {
            if self.learn(topic).is_ok() {
                break;
            }
        }
        if self.order.is_none() && self.day % 4 == 0 {
            self.post((draws[3] % 20) as usize, 2 + draws[4] % 10, 3)
                .unwrap();
        }
        let market = EXPERT.then(|| fast::Market::new(self));
        for (k, item) in ITEM.iter().enumerate() {
            let excess = self.stock[k] - 2 * item[2];
            if excess > 0 && !matches!(k, g::STONE | g::WOOD) {
                self.trade_at(false, k, excess.min(8), market.as_ref())
                    .unwrap();
            }
        }
        for k in [g::WATER, g::BREAD, g::WOOD, g::STONE, g::TOOLS, g::COAL] {
            if self.stock[k] < ITEM[k][2] / 3 && self.money > 80 {
                let _ = self.trade_at(
                    true,
                    k,
                    12.min((self.money - 50) / (self.price[k] + 3)),
                    market.as_ref(),
                );
            }
        }
        if self.day % 2 != 0 {
            return;
        }
        let mut wants = Vec::new();
        if self.people >= services[HOUSE] * 9 {
            wants.push(HOUSE)
        }
        for (kind, good) in [
            (WELL, g::WATER),
            (OVEN, g::BREAD),
            (MILL, g::FLOUR),
            (FARM, g::GRAIN),
            (CAMP, g::WOOD),
            (PIT, g::STONE),
        ] {
            if self.stock[good] < ITEM[good][2] && services[kind] < 3 {
                wants.push(kind)
            }
        }
        for kind in [
            MINE, FORGE, SMITH, KILN, FLAX, WEAVER, CLINIC, WATCH, TOWER, PRESS, GLASSWORKS,
            ARMORY, PUMP, LAB, INN, GUILD, PARK,
        ] {
            if services[kind] == 0 {
                wants.push(kind)
            }
        }
        wants.push(DRAW_ORDER[draws[5] as usize % DRAW_ORDER.len()]);
        for kind in wants {
            if PLAN[kind].tech.is_some_and(|k| !self.known[k]) {
                continue;
            }
            let i = market
                .as_ref()
                .map_or_else(|| self.site(kind), |m| m.choose(self, kind));
            if i >= 0 && self.build(i as usize, kind).is_ok() {
                return;
            }
        }
        for kind in UPGRADES {
            for i in 0..self.tiles.len() {
                if self.tiles[i].kind == kind
                    && self.tiles[i].level < 3
                    && self.modify(i, "improve", 0).is_ok()
                {
                    return;
                }
            }
        }
    }
    fn bonus(&self, tile: Tile) -> i64 {
        match tile.kind {
            FARM | GARDEN | FLAX => {
                tile.soil / 30 - 3 * i64::from(self.weather == 4) - 4 * i64::from(tile.wet < 25)
                    + 2 * i64::from(self.known[t::IRRIGATION])
            }
            PIER => {
                2 * i64::from(self.known[t::NAVIGATION])
                    - 4 * i64::from(matches!(self.weather, 3 | 5))
            }
            WELL | PUMP => tile.wet / 20 - 3,
            PIT | MINE if tile.terrain == 5 => 2,
            MILL | OVEN | FORGE | SMITH | WEAVER | KILN | ARMORY => BONUS[self.policy][3],
            _ => 0,
        }
    }
    fn production(&mut self) {
        let (dist, _) = routes(&self.tiles);
        let mut work: Vec<_> = self
            .tiles
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                !matches!(t.kind, EMPTY | ROAD | HALL | HOUSE | DEPOT | PARK)
                    && t.usable()
                    && dist[*i] >= 0
            })
            .map(|(i, t)| (t.priority, dist[i], i))
            .collect();
        work.sort_unstable();
        let available = self.people * (60 + self.health / 3) / 100;
        let mut staff = available;
        let mut power = 0;
        let (mut active, mut short, mut cash, mut energy, mut supplies) = (0, 0, 0, 0, 0);
        for (_, _, i) in work {
            let level = self.tiles[i].level;
            let plan = PLAN[self.tiles[i].kind];
            self.tiles[i].idle += 1;
            if plan.workers * level > staff {
                short += 1;
                continue;
            }
            if plan.upkeep * level > self.money {
                cash += 1;
                continue;
            }
            if plan.power * level > power {
                energy += 1;
                continue;
            }
            let mut missing = false;
            for &(k, amount) in plan.inputs {
                if self.stock[k] < amount * level {
                    self.demand[k] += amount * level - self.stock[k];
                    missing = true;
                }
            }
            if missing {
                supplies += 1;
                continue;
            }
            for &(k, amount) in plan.inputs {
                self.stock[k] -= amount * level
            }
            active += 1;
            self.money -= plan.upkeep * level;
            power -= plan.power * level;
            staff -= plan.workers * level;
            let extra = self.bonus(self.tiles[i]);
            let tile = &mut self.tiles[i];
            tile.idle -= 1;
            tile.worked += 1;
            for &(k, amount) in plan.outputs {
                let quantity = (amount + extra).max(0) * level;
                self.stock[k] += quantity;
                self.produced += quantity;
            }
            match tile.kind {
                TOWER => power += 10 * level,
                SCHOOL => self.science += 3 * level,
                LAB => self.science += 9 * level,
                MARKET => self.money += 4 * level,
                INN => self.money += (6 + self.fame / 20) * level,
                GUILD => {
                    self.fame += level;
                    self.money += 10 * level
                }
                FARM | FLAX | GARDEN => {
                    tile.soil = (tile.soil - 3 * level).max(0);
                    tile.wet = (tile.wet - 6 * level).max(0)
                }
                _ => {}
            }
            tile.dirt = (tile.dirt + plan.pollution * level).clamp(0, 100);
            let wear = if self.known[t::ENGINEERING] { 6 } else { 4 };
            if tile.worked % wear == 0 {
                tile.hp = (tile.hp - 3).max(0)
            }
        }
        self.science += BONUS[self.policy][4] + 1 + 3 * i64::from(self.known[t::ACADEMY]);
        self.labor = [available, staff, active, short, cash, energy, supplies];
    }
    fn consume(&mut self, k: usize, qty: i64) -> i64 {
        let used = self.stock[k].min(qty);
        self.stock[k] -= used;
        self.demand[k] += qty - used;
        qty - used
    }
    fn households(&mut self, season: usize, s: &Services) {
        let [tax, mood, _, _, _, arrival] = BONUS[self.policy];
        let capacity = 8 + 10 * s[HOUSE];
        let crowd = (self.people - capacity).max(0);
        let thirsty = self.consume(g::WATER, (self.people + 1) / 2);
        let hungry = self.consume(g::BREAD, (self.people + 2) / 3);
        let hungry = self.consume(g::FISH, hungry);
        let cold = if season == 3 {
            self.consume(g::WOOD, (self.people + 7) / 8)
        } else {
            0
        };
        let medicine = if self.health < 80 && self.stock[g::TONIC] > 0 {
            self.stock[g::TONIC] -= 1;
            4
        } else {
            0
        };
        let clothed = if self.day % 5 != 0 {
            0
        } else if self.consume(g::CLOTH, (self.people + 19) / 20) == 0 {
            2
        } else {
            -2
        };
        let filth = self.tiles.iter().map(|tile| tile.dirt).sum::<i64>() / 240;
        let care = s[CLINIC] + 2 * i64::from(self.known[t::SANITATION]);
        self.health =
            (self.health + 1 + care + medicine - thirsty - hungry - cold - filth - crowd / 4)
                .clamp(0, 100);
        self.morale =
            (self.morale + mood + clothed + s[PARK].min(3) + i64::from(self.health >= 75)
                - 3 * i64::from(self.health < 50)
                - hungry * 2
                - thirsty
                - cold
                - crowd / 3)
                .clamp(0, 100);
        self.money += self.people * tax / 10;
        if self.health < 35 {
            let deaths = self.people.min(1 + (35 - self.health) / 10);
            self.people -= deaths;
            self.deaths += deaths;
        }
        if self.morale < 30 {
            self.people = (self.people - 2).max(0)
        } else if self.morale >= 65 && self.health >= 60 {
            self.people += (capacity - self.people)
                .max(0)
                .min(1 + arrival + self.fame / 50)
        }
    }
    fn settle(&mut self, s: &Services, draws: Draws) {
        if let Some([item, qty, deadline, reward]) = self.order {
            let k = item as usize;
            if self.stock[k] >= qty {
                self.stock[k] -= qty;
                self.money += reward;
                self.fame += 3;
                self.complete += 1;
                self.order = None;
            } else if deadline <= self.day {
                self.missed += 1;
                self.fame = (self.fame - 2).max(0);
                self.order = None;
            }
        }
        for (i, &[_, base, reserve, room, spoil]) in ITEM.iter().enumerate() {
            let mut amount = self.stock[i];
            let mut change = if amount < reserve {
                2
            } else if amount > 2 * reserve {
                -1
            } else {
                0
            };
            change += self.demand[i].div_euclid(4).clamp(-3, 3);
            change += (draws[1] + i as i64 * 31) % 3 - 1;
            change += (base - self.price[i]).signum();
            self.price[i] = (self.price[i] + change).clamp(2, base * 3 + 2);
            self.demand[i] = 0;
            if self.day % 7 == 0 {
                amount -= amount * spoil / 100
            }
            amount = amount.min(reserve * 3 + room * s[DEPOT]);
            self.lost += self.stock[i] - amount;
            self.stock[i] = amount;
        }
    }
    pub fn raid(&mut self, key: i64) -> String {
        let strength = (2 * self.services()[WATCH]
            + self.stock[g::ARMS] / 6
            + BONUS[self.policy][2]
            + 2 * i64::from(self.known[t::GUARD]))
        .min(18);
        let result = Battle::new(key, strength).run();
        self.combat = add(self.combat, result[7]);
        self.stock[g::ARMS] = (self.stock[g::ARMS] - 2).max(0);
        if result[0] != 0 {
            self.wins += 1;
            self.money += 28;
            self.fame += 5;
            self.stock[g::SPICE] += 3;
        } else {
            self.defeats += 1;
            self.money = (self.money - 20).max(0);
            self.morale = (self.morale - 8).max(0);
            self.storm((key % 144) as usize, 1);
        }
        numbers(result)
    }
    fn milestones(&mut self) {
        let achieved = [
            self.people >= 50,
            self.people >= 85,
            self.stock[g::BREAD] >= 120,
            self.money >= 400,
            self.health == 100,
            self.morale == 100,
            self.science >= 100,
            self.fame >= 50,
            self.wins >= 3,
            self.sold >= 300,
            self.complete >= 8,
            self.produced >= 3000,
            self.standing() >= 30,
            self.learned() >= 10,
            self.day >= 60,
            self.day >= 120 && self.deaths == 0,
        ];
        for (i, met) in achieved.into_iter().enumerate() {
            if met && !self.goals[i] {
                self.goals[i] = true;
                self.fame += i as i64 % 4 + 1;
                self.money += 5 + i as i64
            }
        }
    }
    pub fn step(&mut self) {
        self.day += 1;
        let season = ((self.day - 1) / 15 % 4) as usize;
        let draws = std::array::from_fn(|_| self.rng.draw());
        self.climate(season, draws);
        self.event_of_day(draws);
        if self.auto {
            self.governor(draws)
        }
        let services = self.services();
        self.production();
        self.households(season, &services);
        self.settle(&services, draws);
        if self.auto && self.day % 10 == 0 {
            self.ship(
                draws[2] % 100000 + 1,
                (24 + 2 * services[PIER]) as usize,
                true,
            );
        }
        if self.day % 12 == 0 {
            self.raid(draws[0] % 100000 + 1);
        }
        self.milestones();
        self.history.push([
            self.day,
            self.people,
            self.money,
            self.health,
            self.morale,
            self.produced,
            self.score(),
            self.checksum(),
        ]);
    }
}
