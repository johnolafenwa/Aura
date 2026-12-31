use super::*;
use std::{
    env, fs,
    io::{self, Write},
};

fn number(s: &str, low: i64, high: i64) -> Check<i64> {
    require(
        !s.is_empty() && s.len() <= 9 && s.bytes().all(|c| c.is_ascii_digit()),
        "number",
    )?;
    let n = s.parse::<i64>().map_err(|_| "number")?;
    require((low..=high).contains(&n), "range")?;
    Ok(n)
}
fn cell(s: &str) -> Check<usize> {
    Ok(number(s, 0, 143)? as usize)
}
fn choice(s: &str, opts: &[&str]) -> Check<usize> {
    opts.iter().position(|o| o == &s).ok_or("name")
}

fn bundle(fields: &[(usize, i64)]) -> String {
    numbers(fields.iter().map(|&(g, v)| format!("{}:{v}", GOODS[g])))
}
fn inspect(k: usize) -> String {
    let plan = PLAN[k];
    format!(
        "{} {} {} {} {} {} {} {} {} {} {} {}",
        BUILDINGS[k],
        plan.terrain,
        plan.wood,
        plan.stone,
        plan.coins,
        plan.workers,
        plan.upkeep,
        plan.power,
        plan.pollution,
        plan.tech.map_or("-", |i| TECHNOLOGIES[i]),
        bundle(plan.inputs),
        bundle(plan.outputs)
    )
}
struct Session {
    town: Town,
    backup: Option<Town>,
    transaction: Option<Town>,
}
impl Session {
    fn execute(&mut self, line: &str) -> Check<String> {
        let words: Vec<_> = line.split_whitespace().collect();
        let cmd = words[0];
        let t = &mut self.town;
        match words.as_slice() {
            ["new", seed] => {
                require(self.transaction.is_none(), "transaction")?;
                self.town = Town::new(number(seed, 1, 1_000_000)?);
                self.backup = None;
            }
            ["save" | "restore" | "begin"] => {
                require(self.transaction.is_none(), "transaction")?;
                match cmd {
                    "begin" => self.transaction = Some(t.clone()),
                    "save" => self.backup = Some(t.clone()),
                    _ => self.town = self.backup.as_ref().ok_or("empty")?.clone(),
                }
            }
            ["rollback" | "commit"] => {
                let snapshot = self.transaction.take().ok_or("transaction")?;
                if cmd == "rollback" {
                    self.town = snapshot
                }
            }
            ["auto", state] => t.auto = choice(state, &["on", "off"])? == 0,
            ["policy", policy] => t.policy = choice(policy, &POLICIES)?,
            ["weather", weather] => t.next_weather = choice(weather, &WEATHER)? as i64,
            ["step" | "preview", days] => {
                let days = number(days, 1, 365)?;
                let mut simulation;
                let target = if cmd == "step" {
                    t
                } else {
                    simulation = t.clone();
                    &mut simulation
                };
                for _ in 0..days {
                    target.step()
                }
                return Ok(target.status());
            }
            ["build" | "quote", i, kind] => {
                let i = cell(i)?;
                let k = choice(kind, &BUILDINGS)?;
                if cmd == "quote" {
                    return Ok(numbers(t.quote(i, k, None)?));
                }
                t.build(i, k)?;
            }
            ["improve" | "repair" | "remove" | "toggle", i] => t.modify(cell(i)?, cmd, 0)?,
            ["priority", i, n] => t.modify(cell(i)?, cmd, number(n, 0, 9)?)?,
            ["site", kind] | ["zone", kind, _] => {
                let k = choice(kind, &BUILDINGS)?;
                let count = if cmd == "site" {
                    1
                } else {
                    number(words[2], 1, 144)? as usize
                };
                return Ok(numbers(t.sites(k).into_iter().take(count)));
            }
            ["route", i] => {
                let mut here = cell(i)?;
                let (dist, parent) = routes(&t.tiles);
                if dist[here] < 0 {
                    return Ok("blocked".into());
                }
                let mut path = vec![here];
                while here != 78 {
                    here = parent[here] as usize;
                    path.push(here)
                }
                return Ok(numbers(path.into_iter().rev()));
            }
            ["buy" | "sell" | "grant" | "supply", kind, qty] | ["order", kind, qty, _] => {
                let k = choice(kind, &GOODS)?;
                let qty = number(qty, 1, 1_000_000)?;
                match cmd {
                    "order" => t.post(k, qty, number(words[3], 1, 365)?)?,
                    "grant" => t.stock[k] += qty,
                    "supply" => return Ok(t.supply(k, qty)),
                    _ => t.trade(cmd == "buy", k, qty)?,
                }
            }
            ["fund", qty] => t.money += number(qty, 1, 1_000_000)?,
            ["study", qty] => t.science += number(qty, 1, 1_000_000)?,
            ["learn", topic] => t.learn(choice(topic, &TECHNOLOGIES)?)?,
            ["plan", topic] => return Ok(t.plan(choice(topic, &TECHNOLOGIES)?)),
            ["cancel"] => {
                t.order.take().ok_or("empty")?;
            }
            ["terrain", i, kind] => {
                let tile = &mut t.tiles[cell(i)?];
                let terrain = choice(kind, &GROUND)?;
                require(tile.kind == EMPTY, "occupied")?;
                tile.terrain = terrain;
            }
            ["storm", i, radius] => t.storm(cell(i)?, number(radius, 0, 6)?),
            ["ignite", i] | ["damage", i, _] => {
                let tile = &mut t.tiles[cell(i)?];
                require(!matches!(tile.kind, HALL | EMPTY), "kind")?;
                if cmd == "ignite" {
                    tile.fire = 3
                } else {
                    tile.hp = (tile.hp - number(words[2], 1, 100)?).max(0)
                }
            }
            ["raid", key] => return Ok(t.raid(number(key, 1, 100000)?)),
            ["battle", key, level] => {
                return Ok(numbers(
                    Battle::new(number(key, 1, 100000)?, number(level, 0, 18)?).run(),
                ))
            }
            ["drill", key, count] => {
                return Ok(t.drill(number(key, 1, 100000)?, number(count, 1, 64)?))
            }
            ["port", key] => return Ok(numbers(t.port(number(key, 1, 100000)?))),
            ["offer" | "export", key, capacity] => {
                return Ok(t.ship(
                    number(key, 1, 100000)?,
                    number(capacity, 1, 120)? as usize,
                    cmd == "export",
                ))
            }
            ["path", start, end] => return Ok(t.path(cell(start)?, cell(end)?)),
            ["district", i, radius] => return Ok(t.district(cell(i)?, number(radius, 0, 22)?)),
            ["cell", i] => return Ok(numbers(t.tiles[cell(i)?].data())),
            ["risk", i] => return Ok(t.risk(cell(i)?).to_string()),
            ["status"] => return Ok(t.status()),
            ["digest"] => return Ok(t.checksum().to_string()),
            ["score"] => return Ok(t.score().to_string()),
            ["map"] => {
                return Ok(t
                    .tiles
                    .chunks(12)
                    .map(|row| {
                        row.iter()
                            .map(|u| SYMBOLS[u.kind] as char)
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            ["stock", item] => {
                let k = choice(item, &GOODS)?;
                return Ok(numbers([t.stock[k], t.price[k], t.demand[k]]));
            }
            ["book"] => return Ok(numbers(t.stock)),
            ["prices"] => return Ok(numbers(t.price)),
            ["tech"] => {
                return Ok(numbers(
                    (0..TECHNOLOGIES.len())
                        .filter(|&i| t.known[i])
                        .map(|i| TECHNOLOGIES[i]),
                ))
            }
            ["sites"] => {
                let mut counts = [0; 32];
                for tile in &t.tiles {
                    counts[tile.kind] += 1
                }
                return Ok(numbers(counts));
            }
            ["services"] => return Ok(numbers(t.services())),
            ["goals"] => return Ok(numbers((0..16).filter(|&i| t.goals[i]))),
            ["labor"] => return Ok(numbers(t.labor)),
            ["trend", days] => return Ok(t.trend(number(days, 1, 365)? as usize)),
            ["history", days] => {
                let days = number(days, 1, 365)? as usize;
                let recent = &t.history[t.history.len().saturating_sub(days)..];
                if recent.is_empty() {
                    return Ok("none".into());
                }
                return Ok(recent.iter().map(numbers).collect::<Vec<_>>().join(" "));
            }
            ["inspect", kind] => return Ok(inspect(choice(kind, &BUILDINGS)?)),
            ["bridges"] => return Ok(t.bridges()),
            ["prospect", days] => return Ok(t.prospect(number(days, 1, 60)?)),
            _ => return Err("syntax"),
        }
        Ok("ok".into())
    }
}
fn script(file: &str) -> io::Result<()> {
    let mut session = Session {
        town: Town::new(97),
        backup: None,
        transaction: None,
    };
    let mut output = io::BufWriter::new(io::stdout().lock());
    for command in fs::read_to_string(file)?.lines().map(str::trim) {
        if !command.is_empty() && !command.starts_with('#') {
            match session.execute(command) {
                Ok(answer) => writeln!(output, "{answer}")?,
                Err(reason) => writeln!(output, "error {reason}")?,
            }
        }
    }
    output.flush()
}
fn benchmark(days: i64) {
    let (mut people, mut score, mut coins, mut buildings, mut checksum) = (0, 0, 0, 0, 17);
    for campaign in 0..(days + 119) / 120 {
        let mut town = Town::new(97 + campaign * 7919);
        town.auto = true;
        for _ in 0..120.min(days - 120 * campaign) {
            town.step();
            people += town.people;
            score += town.score();
            coins += town.money;
            buildings += town.standing();
            checksum = add(checksum, town.history.last().unwrap()[7]);
        }
    }
    println!("settlement_sim days={days} people={people} score={score} coins={coins} buildings={buildings} checksum={checksum}");
}
pub fn run() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, file] if cmd == "script" => script(file),
        [days] => {
            benchmark(
                number(days, 1, 1_000_000)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?,
            );
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: settlement_sim N | script PATH",
        )),
    }
}
