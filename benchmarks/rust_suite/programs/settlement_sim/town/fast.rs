use super::*;

const MOD: i64 = 1_000_000_007;
const POWERS: [i64; 13] = {
    let mut weights = [1; 13];
    let mut index = 1;
    while index < weights.len() {
        weights[index] = (weights[index - 1] * 65599) % MOD;
        index += 1;
    }
    weights
};

// The 12-field polynomial uses the same powers as repeated appends.
// Each tile field is at most 50,000, even for a full-length script.
// The reduced previous hash times its factor is below 1.01e18.
pub(super) fn tiles_digest(mut h: i64, tiles: &[Tile; 144]) -> i64 {
    for tile in tiles {
        let mut total = h * POWERS[12];
        for (i, value) in tile.data().into_iter().enumerate() {
            total += value * POWERS[11 - i];
        }
        h = total % MOD;
    }
    h
}

// For a fixed weight residue, capacity advances in whole item weights.
// Keep the best gains[j] - price*j over the eligible previous capacities.
// Prefer the newest j on ties to minimize the quantity of the current good.
pub(super) fn cargo_row(
    gains: &[i64],
    weight: usize,
    available: usize,
    price: i64,
    change: &mut [i64],
    picked: &mut [usize],
) {
    if available == 0 {
        return;
    }
    let mut deque = VecDeque::<(usize, i64)>::new();
    for residue in 0..weight {
        deque.clear();
        for (i, space) in (residue..gains.len()).step_by(weight).enumerate() {
            let offset = price * i as i64;
            let value = gains[space] - offset;
            while deque.front().is_some_and(|(j, _)| j + available < i) {
                deque.pop_front();
            }
            while deque.back().is_some_and(|(_, v)| *v <= value) {
                deque.pop_back();
            }
            deque.push_back((i, value));
            let (j, best) = deque[0];
            picked[space] = i - j;
            change[space] = best + offset;
        }
    }
}

// One BFS per decision phase. The governor can try several proposals,
// but the first successful construction ends the phase immediately.
pub(super) struct Market {
    pub access: [i64; 144],
    pub stalls: i64,
}
impl Market {
    pub fn new(town: &Town) -> Self {
        let access = routes(&town.tiles).0;
        let stalls = town
            .tiles
            .iter()
            .zip(access)
            .filter(|(t, d)| t.kind == MARKET && t.usable() && *d >= 0)
            .map(|(t, _)| t.level)
            .sum();
        Self { access, stalls }
    }
    pub fn choose(&self, town: &Town, kind: usize) -> i64 {
        let site = PLAN[kind].terrain;
        town.tiles
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                t.kind == EMPTY
                    && t.fire == 0
                    && self.access[*i] >= 0
                    && site.contains(b"pfhcmb"[t.terrain] as char)
            })
            .map(|(i, t)| {
                let bonus = match kind {
                    FARM | GARDEN | FLAX => t.soil + t.wet / 2,
                    HOUSE | INN | SCHOOL | MARKET => {
                        20 * adjacent(i).filter(|&j| town.tiles[j].kind == PARK).count() as i64
                    }
                    PIT | MINE if t.terrain == 5 => 20,
                    _ => 0,
                };
                (3 * self.access[i] + t.dirt - bonus, i)
            })
            .min()
            .map_or(-1, |(_, i)| i as i64)
    }
}
