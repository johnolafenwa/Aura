//! Deterministic tactical battle. Fighters keep their original array
//! indices even after they fall. Each trial owns its random stream.
use super::*;
use units::*;

#[derive(Clone, Copy)]
struct Fighter {
    kind: usize,
    pos: usize,
    hp: i64,
    full: i64,
    attack: i64,
    armor: i64,
    reach: i64,
    moves: usize,
    speed: i64,
    weak: bool,
    poison: i64,
    stun: bool,
}
impl Fighter {
    fn new(id: usize, kind: usize, strength: i64) -> Self {
        let [hp, attack, armor, reach, moves, speed, weak] = PROFILE[kind];
        Self {
            kind,
            pos: (id % 4 + 1) * 8 + (id / 4) * 7,
            hp: hp + strength,
            full: hp + strength,
            attack: attack + strength / 4,
            armor,
            reach,
            moves: moves as usize,
            speed,
            weak: weak != 0,
            poison: 0,
            stun: false,
        }
    }
}
pub(super) struct Battle {
    rng: Stream,
    ground: [u8; 48],
    units: [Fighter; 8],
    log: i64,
    rounds: i64,
    damage: i64,
    healing: i64,
    steps: i64,
}

impl Battle {
    pub fn new(key: i64, strength: i64) -> Self {
        let mut rng = Stream(key + 73);
        let ground = std::array::from_fn(|i| {
            let roll = rng.draw() % 12;
            if matches!(i % 8, 0 | 7) {
                0
            } else {
                match roll {
                    0 => 3,
                    1..=2 => 2,
                    3..=5 => 1,
                    _ => 0,
                }
            }
        });
        let units = std::array::from_fn(|i| {
            let kind = (rng.draw() % 6) as usize + 6 * (i / 4);
            Fighter::new(i, kind, if i < 4 { strength } else { key % 9 })
        });
        Self {
            rng,
            ground,
            units,
            log: 17,
            rounds: 0,
            damage: 0,
            healing: 0,
            steps: 0,
        }
    }
    fn record<const N: usize>(&mut self, values: [i64; N]) {
        self.log = values.into_iter().fold(self.log, add);
    }
    fn living(&self, side: usize) -> impl Iterator<Item = usize> + '_ {
        (side * 4..side * 4 + 4).filter(|&i| self.units[i].hp > 0)
    }
    fn visible(&self, a: usize, b: usize) -> bool {
        let stride = if a / 8 == b / 8 {
            1
        } else if a % 8 == b % 8 {
            8
        } else {
            return true;
        };
        (a.min(b) + stride..a.max(b))
            .step_by(stride)
            .all(|p| self.ground[p] != 3)
    }
    fn target(&self, actor: usize, pos: usize) -> Option<usize> {
        let u = self.units[actor];
        self.living(1 - actor / 4)
            .filter_map(|i| {
                let v = self.units[i];
                let d = distance::<8>(pos, v.pos);
                (d <= u.reach && self.visible(pos, v.pos)).then_some((
                    if u.weak { v.hp } else { 0 },
                    d,
                    i,
                ))
            })
            .min()
            .map(|(_, _, i)| i)
    }
    fn advance(&mut self, id: usize) {
        let unit = self.units[id];
        let mut parent = [usize::MAX; 48];
        for fighter in &self.units {
            if fighter.hp > 0 {
                parent[fighter.pos] = fighter.pos
            }
        }
        let mut queue = VecDeque::from([unit.pos]);
        while let Some(at) = queue.pop_front() {
            if self.target(id, at).is_some() {
                let mut path = Vec::new();
                let mut cell = at;
                while cell != unit.pos {
                    path.push(cell);
                    cell = parent[cell];
                }
                for cell in path.into_iter().rev().take(unit.moves) {
                    self.record([1, id as i64, cell as i64]);
                    self.steps += 1;
                    self.units[id].pos = cell;
                    if self.ground[cell] == 2 && !matches!(unit.kind, SCOUT | WOLF) {
                        break;
                    }
                }
                return;
            }
            for cell in neighbors::<8, 6>(at) {
                if parent[cell] == usize::MAX && self.ground[cell] != 3 {
                    parent[cell] = at;
                    queue.push_back(cell);
                }
            }
        }
    }
    fn heal(&mut self, id: usize, target: usize, amount: i64) {
        let patient = &mut self.units[target];
        let restored = amount.min(patient.full - patient.hp);
        patient.hp += restored;
        self.healing += restored;
        self.record([2, id as i64, target as i64, restored]);
    }
    fn wound(&mut self, target: usize, amount: i64) {
        let loss = amount.min(self.units[target].hp);
        self.damage += loss;
        self.units[target].hp -= loss;
        self.record([3, target as i64, loss]);
    }
    fn turn(&mut self, id: usize) {
        if self.units[id].poison > 0 {
            self.wound(id, 2);
            self.units[id].poison -= 1;
            if self.units[id].hp == 0 {
                return;
            }
        }
        if self.units[id].kind == BRUTE && self.units[id].hp < self.units[id].full {
            self.heal(id, id, 1)
        }
        if self.units[id].stun {
            self.units[id].stun = false;
            self.record([4, id as i64]);
            return;
        }
        if self.units[id].kind == MEDIC {
            let patient = self
                .living(id / 4)
                .filter_map(|i| {
                    let v = self.units[i];
                    (v.hp < v.full && distance::<8>(v.pos, self.units[id].pos) <= 2)
                        .then_some((v.hp - v.full, i))
                })
                .min();
            if let Some((_, i)) = patient {
                self.units[i].poison = 0;
                self.heal(id, i, 6);
                return;
            }
        }
        let mut target = self.target(id, self.units[id].pos);
        let moved = target.is_none();
        if moved {
            self.advance(id);
            target = self.target(id, self.units[id].pos);
        }
        let Some(enemy) = target else { return };
        let u = self.units[id];
        let v = self.units[enemy];
        let roll = self.rng.draw();
        let mut power = u.attack + roll % 3;
        if u.kind == KNIGHT && moved {
            power += 3
        }
        if u.kind == WOLF && v.hp * 2 < v.full {
            power += 2
        }
        for ally in self.living(id / 4) {
            let friend = self.units[ally];
            if friend.kind == CAPTAIN && distance::<8>(friend.pos, u.pos) == 1 {
                power += 2
            }
        }
        if roll % 11 == 0 {
            power += 4
        }
        let mut defense = v.armor;
        if u.reach > 1 {
            if self.ground[v.pos] == 1 {
                defense += 2
            }
            if v.kind == SHIELD {
                defense += 2
            }
        }
        self.record([5, id as i64, enemy as i64, roll % 11]);
        self.wound(enemy, (power - defense).max(1));
        if u.kind == SHAMAN {
            self.units[enemy].poison = 3
        }
        if u.kind == BRUTE && roll % 4 == 0 {
            self.units[enemy].stun = true
        }
    }
    pub fn run(mut self) -> [i64; 8] {
        let mut order: [usize; 8] = std::array::from_fn(|i| i);
        order.sort_unstable_by_key(|&i| (-self.units[i].speed, i));
        for _ in 0..12 {
            if self.living(0).next().is_none() || self.living(1).next().is_none() {
                break;
            }
            self.rounds += 1;
            self.record([6, self.rounds]);
            for i in order {
                if self.units[i].hp > 0 && self.living(1 - i / 4).next().is_some() {
                    self.turn(i)
                }
            }
        }
        let hp = |side| self.living(side).map(|i| self.units[i].hp).sum::<i64>();
        let (a, b) = (hp(0), hp(1));
        [
            i64::from(a > b),
            self.rounds,
            a,
            b,
            self.damage,
            self.healing,
            self.steps,
            self.log,
        ]
    }
}
