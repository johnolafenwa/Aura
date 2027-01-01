mod catalogue;
mod combat;
mod console;
mod economy;
mod fast;
mod planning;
mod world;
use crate::EXPERT;
use catalogue::{buildings::*, goods as g, policies as p, technologies as t, *};
use combat::Battle;
pub use console::run;
use std::collections::VecDeque;
use world::*;

const GROUND: [&str; 6] = ["plain", "forest", "hill", "coast", "marsh", "basalt"];
const WEATHER: [&str; 6] = ["mild", "rain", "dry", "storm", "frost", "fog"];
const SYMBOLS: &[u8; 32] = b".@+HFWMOCLQNKISGATXDVRUPZBYJEnlg";
const UPGRADES: [usize; 11] = [
    HOUSE, OVEN, MILL, FARM, PIER, WELL, CAMP, PIT, SCHOOL, MARKET, DEPOT,
];
const DRAW_ORDER: [usize; 12] = [
    FARM, WELL, MILL, OVEN, PIER, CAMP, PIT, HOUSE, SCHOOL, MARKET, DEPOT, GARDEN,
];
const START: [(usize, usize, usize); 19] = [
    (13, FARM, 0),
    (15, WELL, 0),
    (16, MILL, 0),
    (17, OVEN, 0),
    (19, CAMP, 1),
    (20, PIT, 2),
    (23, PIER, 3),
    (37, GARDEN, 1),
    (39, DEPOT, 0),
    (40, SCHOOL, 0),
    (41, MARKET, 0),
    (43, HOUSE, 0),
    (44, HOUSE, 0),
    (46, HOUSE, 0),
    (49, HOUSE, 0),
    (53, HOUSE, 0),
    (55, FARM, 0),
    (56, WELL, 4),
    (59, PIER, 3),
];

type Check<T = ()> = Result<T, &'static str>;
fn require(ok: bool, reason: &'static str) -> Check {
    if ok {
        Ok(())
    } else {
        Err(reason)
    }
}
fn add(h: i64, x: i64) -> i64 {
    (h * 65599 + x).rem_euclid(1_000_000_007)
}
fn numbers<T: ToString>(values: impl IntoIterator<Item = T>) -> String {
    let strings: Vec<_> = values.into_iter().map(|v| v.to_string()).collect();
    if strings.is_empty() {
        "-".into()
    } else {
        strings.join(",")
    }
}
fn neighbors<const W: usize, const H: usize>(i: usize) -> impl Iterator<Item = usize> {
    [
        i.checked_sub(W),
        (i % W != 0).then_some(i.wrapping_sub(1)),
        (i % W + 1 < W).then_some(i + 1),
        (i + W < W * H).then_some(i + W),
    ]
    .into_iter()
    .flatten()
}
fn adjacent(i: usize) -> impl Iterator<Item = usize> {
    neighbors::<12, 12>(i)
}
fn distance<const W: usize>(a: usize, b: usize) -> i64 {
    ((a % W).abs_diff(b % W) + (a / W).abs_diff(b / W)) as i64
}
#[derive(Clone, Copy)]
struct Stream(i64);
impl Stream {
    fn draw(&mut self) -> i64 {
        self.0 = (self.0 * 48271 + 11) % 2147483647;
        self.0
    }
}
