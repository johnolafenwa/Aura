use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Tile {
    pub terrain: usize,
    pub soil: i64,
    pub wet: i64,
    pub dirt: i64,
    pub fire: i64,
    pub kind: usize,
    pub level: i64,
    pub hp: i64,
    pub enabled: bool,
    pub priority: i64,
    pub worked: i64,
    pub idle: i64,
}
impl Tile {
    pub fn install(&mut self, kind: usize) {
        self.kind = kind;
        self.level = i64::from(kind != EMPTY);
        self.hp = 100 * self.level;
        self.enabled = true;
        self.priority = 5;
        self.worked = 0;
        self.idle = 0;
    }
    pub fn usable(&self) -> bool {
        self.hp >= 25 && self.fire == 0 && self.enabled
    }
    pub fn data(&self) -> [i64; 12] {
        [
            self.terrain as i64,
            self.soil,
            self.wet,
            self.dirt,
            self.fire,
            self.kind as i64,
            self.level,
            self.hp,
            i64::from(self.enabled),
            self.priority,
            self.worked,
            self.idle,
        ]
    }
}

pub(super) fn routes(tiles: &[Tile; 144]) -> ([i64; 144], [i64; 144]) {
    let mut distance = [-1; 144];
    let mut parent = [-1; 144];
    let mut queue = VecDeque::from([78]);
    distance[78] = 0;
    while let Some(here) = queue.pop_front() {
        for i in adjacent(here) {
            if distance[i] >= 0 {
                continue;
            }
            distance[i] = distance[here] + 1;
            parent[i] = here as i64;
            if tiles[i].kind == ROAD && tiles[i].usable() {
                queue.push_back(i)
            }
        }
    }
    (distance, parent)
}

#[derive(Clone)]
pub(super) struct Town {
    pub seed: i64,
    pub rng: Stream,
    pub tiles: [Tile; 144],
    pub stock: [i64; 20],
    pub price: [i64; 20],
    pub demand: [i64; 20],
    pub known: [bool; 15],
    pub goals: [bool; 16],
    pub day: i64,
    pub policy: usize,
    pub weather: usize,
    pub next_weather: i64,
    pub auto: bool,
    pub people: i64,
    pub money: i64,
    pub morale: i64,
    pub health: i64,
    pub science: i64,
    pub fame: i64,
    pub deaths: i64,
    pub sold: i64,
    pub wins: i64,
    pub defeats: i64,
    pub produced: i64,
    pub lost: i64,
    pub complete: i64,
    pub missed: i64,
    pub event: i64,
    pub combat: i64,
    pub order: Option<[i64; 4]>,
    pub labor: [i64; 7],
    pub history: Vec<[i64; 8]>,
}

impl Town {
    pub fn new(seed: i64) -> Self {
        let mut rng = Stream(seed);
        let mut tiles = std::array::from_fn(|i| {
            let (x, y) = (i % 12, i / 12);
            let r = rng.draw() % 20;
            let terrain = if matches!(x, 0 | 11) || matches!(y, 0 | 11) {
                3
            } else {
                match r {
                    0..=7 => 0,
                    8..=11 => 1,
                    12..=15 => 2,
                    16..=17 => 4,
                    _ => 5,
                }
            };
            let mut tile = Tile {
                terrain,
                soil: 20 + rng.draw() % 71,
                wet: 50,
                ..Tile::default()
            };
            tile.install(if matches!(x, 2 | 6 | 9) || matches!(y, 2 | 6 | 9) {
                ROAD
            } else {
                EMPTY
            });
            tile
        });
        for (i, kind, terrain) in START {
            tiles[i].terrain = terrain;
            tiles[i].install(kind)
        }
        tiles[78].install(HALL);
        Self {
            seed,
            rng,
            tiles,
            stock: ITEM.map(|g| g[0]),
            price: ITEM.map(|g| g[1]),
            demand: [0; 20],
            known: [false; 15],
            goals: [false; 16],
            day: 0,
            policy: 0,
            weather: 0,
            next_weather: -1,
            auto: false,
            people: 42,
            money: 200,
            morale: 70,
            health: 80,
            science: 0,
            fame: 0,
            deaths: 0,
            sold: 0,
            wins: 0,
            defeats: 0,
            produced: 0,
            lost: 0,
            complete: 0,
            missed: 0,
            event: 0,
            combat: 17,
            order: None,
            labor: [0; 7],
            history: Vec::new(),
        }
    }
    pub fn services(&self) -> [i64; 32] {
        let (dist, _) = routes(&self.tiles);
        let mut totals = [0; 32];
        for (tile, d) in self.tiles.iter().zip(dist) {
            if tile.usable() && d >= 0 {
                totals[tile.kind] += tile.level
            }
        }
        totals
    }
    pub fn standing(&self) -> i64 {
        self.tiles
            .iter()
            .filter(|t| t.kind > ROAD && t.hp > 0)
            .count() as i64
    }
    pub fn learned(&self) -> i64 {
        self.known.iter().filter(|x| **x).count() as i64
    }
    pub fn score(&self) -> i64 {
        self.people * 8
            + self.money.div_euclid(10)
            + self.fame * 5
            + self.health
            + self.morale
            + self.standing() * 3
            + self.learned() * 25
            + self.goals.iter().filter(|x| **x).count() as i64 * 40
            + self.complete * 15
            + self.wins * 30
    }
    pub fn checksum(&self) -> i64 {
        let head = [
            self.seed,
            self.rng.0,
            self.day,
            self.policy as i64,
            self.weather as i64,
            self.next_weather + 1,
            self.auto as i64,
            self.people,
            self.money,
            self.morale,
            self.health,
            self.science,
            self.fame,
            self.deaths,
            self.sold,
            self.wins,
            self.defeats,
            self.produced,
            self.lost,
            self.complete,
            self.missed,
            self.event,
            self.combat,
        ];
        let goods = (0..20).flat_map(|k| [self.stock[k], self.price[k], self.demand[k]]);
        let h = head
            .into_iter()
            .chain(self.labor)
            .chain(self.order.unwrap_or_default())
            .chain(goods)
            .chain(self.known.map(i64::from))
            .chain(self.goals.map(i64::from))
            .fold(17, add);
        if EXPERT {
            fast::tiles_digest(h, &self.tiles)
        } else {
            self.tiles.iter().flat_map(Tile::data).fold(h, add)
        }
    }
    pub fn status(&self) -> String {
        format!("day={} people={} coins={} morale={} health={} science={} fame={} score={} weather={} policy={}",
            self.day,self.people,self.money,self.morale,self.health,self.science,self.fame,self.score(),WEATHER[self.weather],POLICIES[self.policy])
    }
    pub fn learn(&mut self, k: usize) -> Check {
        let study = STUDY[k];
        require(!self.known[k], "known")?;
        require(study.parent.is_none_or(|p| self.known[p]), "prerequisite")?;
        require(self.science >= study.science, "science")?;
        require(
            self.money >= study.coins && self.stock[study.good] >= study.amount,
            "cost",
        )?;
        self.science -= study.science;
        self.money -= study.coins;
        self.stock[study.good] -= study.amount;
        self.fame += study.fame;
        self.known[k] = true;
        Ok(())
    }
    pub fn quote(&self, i: usize, k: usize, dist: Option<&[i64; 144]>) -> Check<[i64; 3]> {
        let tile = self.tiles[i];
        require(!matches!(k, HALL | EMPTY), "kind")?;
        require(tile.kind == EMPTY, "occupied")?;
        require(tile.fire == 0, "fire")?;
        let plan = PLAN[k];
        require(plan.tech.is_none_or(|t| self.known[t]), "locked")?;
        require(
            plan.terrain == "." || plan.terrain.contains(b"pfhcmb"[tile.terrain] as char),
            "terrain",
        )?;
        if k != ROAD {
            require(
                dist.map_or_else(|| routes(&self.tiles).0[i], |d| d[i]) >= 0,
                "route",
            )?
        }
        let stone = plan.stone + 2 * i64::from(matches!(tile.terrain, 2 | 5));
        let wood = plan.wood + 2 * i64::from(tile.terrain == 4);
        let coins = if self.known[t::ENGINEERING] {
            (plan.coins - 4).max(1)
        } else {
            plan.coins
        };
        Ok([wood, stone, coins])
    }
    fn pay(&mut self, [wood, stone, cost]: [i64; 3]) -> Check {
        require(
            self.stock[g::WOOD] >= wood && self.stock[g::STONE] >= stone && self.money >= cost,
            "cost",
        )?;
        self.stock[g::WOOD] -= wood;
        self.stock[g::STONE] -= stone;
        self.money -= cost;
        Ok(())
    }
    pub fn build(&mut self, i: usize, k: usize) -> Check {
        let costs = self.quote(i, k, None)?;
        self.pay(costs)?;
        self.tiles[i].install(k);
        Ok(())
    }
    pub fn modify(&mut self, i: usize, op: &str, priority: i64) -> Check {
        let tile = self.tiles[i];
        require(!matches!(tile.kind, HALL | EMPTY), "kind")?;
        let plan = PLAN[tile.kind];
        match op {
            "repair" => {
                require(tile.hp < 100 || tile.fire > 0, "intact")?;
                let cost = (109 - tile.hp) / 10;
                self.pay([cost, cost / 2, cost + 2 * tile.fire])?;
                self.tiles[i].hp = 100;
                self.tiles[i].fire = 0;
            }
            "improve" => {
                require(tile.kind != ROAD, "kind")?;
                require(tile.level < 3, "limit")?;
                require(tile.usable(), "inactive")?;
                require(self.stock[g::TOOLS] >= tile.level, "tools")?;
                self.pay([
                    plan.wood * tile.level,
                    plan.stone * tile.level,
                    plan.coins * 2,
                ])?;
                self.stock[g::TOOLS] -= tile.level;
                self.tiles[i].level += 1;
                self.tiles[i].hp = 100;
            }
            "remove" => {
                self.stock[g::WOOD] += plan.wood * tile.level / 2;
                self.stock[g::STONE] += plan.stone * tile.level / 2;
                self.tiles[i].install(EMPTY);
            }
            "toggle" => self.tiles[i].enabled = !tile.enabled,
            "priority" => self.tiles[i].priority = priority,
            _ => unreachable!(),
        }
        Ok(())
    }
    pub fn sites(&self, k: usize) -> Vec<usize> {
        let (dist, _) = routes(&self.tiles);
        let mut candidates = Vec::new();
        for (i, tile) in self.tiles.iter().enumerate() {
            if tile.kind != EMPTY || tile.fire != 0 || self.quote(i, k, Some(&dist)).is_err() {
                continue;
            }
            let mut value = 100 - 3 * dist[i] - tile.dirt;
            match k {
                FARM | GARDEN | FLAX => value += tile.soil + tile.wet / 2,
                HOUSE | INN | SCHOOL | MARKET => {
                    value += 20 * adjacent(i).filter(|&j| self.tiles[j].kind == PARK).count() as i64
                }
                PIT | MINE if tile.terrain == 5 => value += 20,
                ROAD => {
                    if dist[i] < 0 {
                        continue;
                    }
                    value += 10 * adjacent(i).filter(|&j| dist[j] < 0).count() as i64;
                }
                _ => {}
            }
            candidates.push((-value, i));
        }
        candidates.sort_unstable();
        candidates.into_iter().map(|(_, i)| i).collect()
    }
    pub fn site(&self, k: usize) -> i64 {
        self.sites(k).first().map_or(-1, |&i| i as i64)
    }
    pub fn trade(&mut self, buy: bool, k: usize, qty: i64) -> Check {
        self.trade_at(buy, k, qty, None)
    }
    pub fn trade_at(
        &mut self,
        buy: bool,
        k: usize,
        qty: i64,
        market: Option<&fast::Market>,
    ) -> Check {
        let markets = market.map_or_else(|| self.services()[MARKET], |m| m.stalls);
        let rate = (self.price[k] / (8 + markets + 3 * i64::from(self.known[t::TRADE]))).max(1);
        if buy {
            let charge = (self.price[k] + rate) * qty;
            require(self.money >= charge, "coins")?;
            self.money -= charge;
            self.stock[k] += qty;
            self.demand[k] += qty;
        } else {
            require(self.stock[k] >= qty, "stock")?;
            self.stock[k] -= qty;
            self.money += (self.price[k] - rate).max(1) * qty;
            self.demand[k] -= qty;
            self.sold += qty;
        }
        Ok(())
    }
    pub fn post(&mut self, k: usize, qty: i64, days: i64) -> Check {
        require(self.order.is_none(), "busy")?;
        self.order = Some([k as i64, qty, self.day + days, (self.price[k] + 4) * qty]);
        Ok(())
    }
    pub fn storm(&mut self, center: usize, radius: i64) {
        for (i, tile) in self.tiles.iter_mut().enumerate() {
            let d = distance::<12>(i, center);
            if i != 78 && d <= radius {
                tile.wet = (tile.wet + 20).clamp(0, 100);
                tile.fire = 0;
                tile.hp = (tile.hp - (radius - d + 1) * 7).max(0);
            }
        }
    }
    pub fn risk(&self, i: usize) -> i64 {
        let tile = self.tiles[i];
        if i == 78 || tile.kind == EMPTY {
            return 0;
        }
        let nearby = adjacent(i).filter(|&j| self.tiles[j].fire > 0).count() as i64;
        (40 - tile.wet / 2 + tile.dirt / 4 + 18 * nearby + 12 * i64::from(tile.terrain == 1)
            - self.services()[WATCH] * 4)
            .clamp(0, 100)
    }
}
