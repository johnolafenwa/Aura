use crate::{changes, codec, history, pack, patterns::Rules, store::*};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

fn refs(values: &Refs) -> String {
    csv(values.iter().map(|(k, v)| format!("{k}:{v}")))
}
fn stage(db: &mut Repo, target: &str) -> Answer<()> {
    transfer(&db.work, &mut db.index, target)?;
    if target == "*" {
        db.conflicts.clear()
    } else {
        db.conflicts.remove(target);
    }
    Ok(())
}
fn track(db: &mut Repo, selector: &str) -> Answer<String> {
    let rules = Rules::parse(selector)?;
    let selected: Vec<_> = paths([&db.index, &db.work])
        .into_iter()
        .filter(|p| rules.matches(p))
        .map(str::to_owned)
        .collect();
    let mut changes = 0;
    for key in selected {
        if db.index.get(&key) != db.work.get(&key) {
            changes += 1
        }
        stage(db, &key)?;
    }
    Ok(format!("tracked {changes}"))
}
fn checkpoint(db: &mut Repo, dir: &Path) -> Answer<()> {
    codec::persist(db, dir)?;
    *db = codec::load(dir)?;
    Ok(())
}
fn command(db: &mut Repo, dir: &Path, line: &str) -> Answer<String> {
    let fields: Vec<_> = line.split(' ').collect();
    match fields.as_slice() {
        ["write", p, data] => db.write_file(p, data)?,
        ["remove", p] => {
            db.work.remove(path(p)?).ok_or("missing")?;
        }
        [op @ ("copy" | "move"), a, b] => {
            let id = *db.work.get(path(a)?).ok_or("missing")?;
            if db.work.contains_key(path(b)?) {
                return Err("exists");
            }
            db.work.insert((*b).into(), id);
            if *op == "move" {
                db.work.remove(*a);
            }
        }
        ["stage", p] => stage(db, p)?,
        ["unstage", p] => {
            let head = db.head();
            transfer(&db.commits[head].tree, &mut db.index, p)?
        }
        ["restore", p] => transfer(&db.index, &mut db.work, p)?,
        [op @ ("commit" | "amend"), msg] => {
            return Ok(format!("commit {}", db.commit(msg, *op == "amend")?))
        }
        ["status"] => {
            return Ok(format!(
                "{}@{} staged={} dirty={} conflicts={}",
                db.current,
                db.head(),
                count_changes(db.tip(), &db.index),
                count_changes(&db.index, &db.work),
                db.conflicts.len()
            ))
        }
        ["cat", rev, p] => {
            let id = db.tree(rev)?.get(path(p)?).ok_or("missing")?;
            return Ok(db.blobs[*id].clone());
        }
        ["ls", rev, prefix] => {
            return Ok(csv(db
                .tree(rev)?
                .keys()
                .filter(|p| *prefix == "*" || p.starts_with(prefix))))
        }
        ["grep", rev, pattern] => {
            let mut result = vec![];
            for (p, &id) in db.tree(rev)? {
                for (i, value) in db.blobs[id].split('|').enumerate() {
                    if value.contains(pattern) {
                        result.push(format!("{p}:{}", i + 1))
                    }
                }
            }
            return Ok(csv(result));
        }
        [op @ ("branch" | "tag"), key, rev] => db.reference(key, db.resolve(rev)?, *op == "tag")?,
        ["branches"] => return Ok(refs(&db.branches)),
        ["tags"] => return Ok(refs(&db.tags)),
        ["drop", key] => db.drop_reference(key)?,
        ["switch", key] => db.switch(key)?,
        ["reset", rev] => db.checkout(db.resolve(rev)?),
        ["soft", rev] => {
            if db.pending.is_some() {
                return Err("pending");
            }
            db.set_head(db.resolve(rev)?);
        }
        [op @ ("base" | "ancestor" | "between"), a, b] => {
            let (a, b) = (db.resolve(a)?, db.resolve(b)?);
            return Ok(match *op {
                "base" => db.base(a, b).to_string(),
                "ancestor" => (db.base(a, b) == a).to_string(),
                _ => {
                    let excluded = db.ancestors([a]);
                    csv(db
                        .ancestors([b])
                        .into_iter()
                        .rev()
                        .filter(|i| !excluded.contains(i)))
                }
            });
        }
        ["merge", rev, msg] => return db.merge(db.resolve(rev)?, msg, false),
        ["rebase", rev] => return db.merge(db.resolve(rev)?, "rebase", true),
        ["conflicts"] => return Ok(csv(&db.conflicts)),
        ["conflict", p] => {
            let [base, ours, theirs] = db
                .triple(p)?
                .map(|id| id.map(|n| db.blobs[n].as_str()).unwrap_or(":"));
            return Ok(format!("base={base} ours={ours} theirs={theirs}"));
        }
        ["resolve", p, side] => db.resolve_path(p, side)?,
        ["markers", p] => db.markers(p)?,
        ["abort"] => {
            if db.pending.is_none() {
                return Err("pending");
            }
            db.checkout(db.head())
        }
        [op @ ("pick" | "revert"), rev, msg] => {
            return Ok(format!(
                "commit {}",
                db.apply(db.resolve(rev)?, *op == "revert", msg)?
            ))
        }
        ["log", rev, n] => {
            return Ok(csv(history::chain(db, db.resolve(rev)?)
                .take(numeric(n)?)
                .map(|i| format!("{i}:{}", db.commits[i].message))))
        }
        ["history", rev, p] => {
            let key = path(p)?;
            return Ok(csv(history::chain(db, db.resolve(rev)?).filter(|&i| {
                let c = &db.commits[i];
                c.tree.get(key) != db.commits[c.first].tree.get(key)
            })));
        }
        ["diff", a, b] => return Ok(changes::diff(db, db.tree(a)?, db.tree(b)?).summary()),
        ["patch", a, b, p] => return Ok(changes::patch(db, db.tree(a)?, db.tree(b)?, path(p)?)),
        ["blame", rev, p] => return changes::blame(db, db.resolve(rev)?, path(p)?),
        ["checkpoint"] => checkpoint(db, dir)?,
        ["verify"] => return pack::verify(db),
        ["reachable"] => return Ok(db.reachable()),
        ["digest", rev] => return Ok(db.digest(db.tree(rev)?).to_string()),
        ["inspect", rev] => return Ok(history::inspect(db, db.resolve(rev)?)),
        ["query", rev, filter] => return history::query(db, db.resolve(rev)?, filter),
        ["bisect", good, bad, p] => {
            return Ok(
                history::bisect(db, db.resolve(good)?, db.resolve(bad)?, path(p)?)?.to_string(),
            )
        }
        ["renames", left, right] => return Ok(history::renames(db.tree(left)?, db.tree(right)?)),
        ["stats", rev] => return Ok(history::stats(db, db.resolve(rev)?)),
        ["size", rev, prefix] => return Ok(history::size(db, db.tree(rev)?, prefix)),
        ["shelve", key] => db.shelve(key)?,
        ["unshelve", key] => db.unshelve(key)?,
        ["discard", key] => {
            db.shelves.remove(name(key)?).ok_or("missing")?;
        }
        ["shelves"] => {
            return Ok(csv(db
                .shelves
                .iter()
                .map(|(name, s)| format!("{name}:{}", s.base))))
        }
        ["squash", count, msg] => {
            return Ok(format!("commit {}", db.squash(numeric(count)?, msg)?))
        }
        ["hunks", p] => return changes::describe(db, path(p)?),
        [op @ ("select" | "undo"), p, numbers] => {
            changes::select(db, path(p)?, numbers, *op == "select")?
        }
        [op @ ("apply" | "unapply"), p, script] => {
            changes::apply(db, path(p)?, script, *op == "unapply")?
        }
        ["churn", rev, prefix, n] => {
            return Ok(history::churn(db, db.resolve(rev)?, prefix, numeric(n)?))
        }
        ["duplicates", rev] => return Ok(history::duplicates(db.tree(rev)?)),
        ["export", rev, key] => return pack::export(db, dir, db.resolve(rev)?, key),
        ["bundle", key] => return pack::receive(db, dir, key, None),
        ["import", key, target] => return pack::receive(db, dir, key, Some(target)),
        ["find", rev, selector] => {
            let rules = Rules::parse(selector)?;
            return Ok(csv(db.tree(rev)?.keys().filter(|p| rules.matches(p))));
        }
        ["track", selector] => return track(db, selector),
        ["tree", rev, key] => return history::directory(db, db.tree(rev)?, key),
        _ => return Err("command"),
    }
    Ok("ok".into())
}

fn script(dir: &Path, file: &str) -> Answer<()> {
    let mut db = codec::load(dir)?;
    let commands = fs::read_to_string(file).map_err(|_| "io")?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in commands.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match command(&mut db, dir, line) {
            Ok(response) => writeln!(output, "{response}"),
            Err(reason) => writeln!(output, "error {reason}"),
        }
        .map_err(|_| "io")?;
    }
    output.flush().map_err(|_| "io")?;
    codec::persist(&db, dir)
}

fn benchmark(dir: &Path, n: usize) -> Answer<()> {
    let mut db = Repo::new();
    for k in 0..16 {
        db.write_file(&format!("doc/{k}"), &format!("title{k}|body0|footer0"))?;
    }
    stage(&mut db, "*")?;
    db.commit("seed", false)?;
    let mut total = changes::Diff::default();
    let mut checksum = 0i64;
    for i in 1..=n {
        let path = format!("doc/{}", i % 16);
        let id = *db.work.get(&path).ok_or("missing")?;
        let mut parts = db.blobs[id].split('|');
        let title = parts.next().ok_or("text")?;
        let body = parts.next().ok_or("text")?;
        let footer = parts.next().ok_or("text")?;
        let edit = format!("{title}|body{i}|{footer}");
        let revise = format!("{title}|{body}|footer{i}");
        db.reference("topic", db.head(), false)?;
        db.switch("topic")?;
        db.write_file(&path, &edit)?;
        stage(&mut db, &path)?;
        db.commit("edit", false)?;
        db.switch("main")?;
        db.write_file(&path, &revise)?;
        stage(&mut db, &path)?;
        db.commit("revise", false)?;
        let result = db.merge(db.resolve("topic")?, "join", false)?;
        if !result.starts_with("merge ") {
            return Err("conflict");
        }
        db.drop_reference("topic")?;
        let parent = db.resolve("HEAD~1")?;
        total.add(changes::diff(&db, &db.commits[parent].tree, db.tip()));
        checksum = (131 * checksum + db.digest(db.tip()) + db.head() as i64) % 1_000_000_007;
    }
    // Loading the snapshot validates all object IDs and references.
    checkpoint(&mut db, dir)?;
    checksum = (checksum + db.digest(db.tip())) % 1_000_000_007;
    println!(
        "revision_store rounds={n} commits={} blobs={} {} checksum={checksum}",
        db.commits.len() - 1,
        db.blobs.len() - 1,
        total.summary()
    );
    Ok(())
}
fn run(args: &[String]) -> Answer<()> {
    match args {
        [mode, file, directory] if mode == "script" => script(Path::new(directory), file),
        [count, directory] => {
            let n = numeric(count)?;
            if !(1..=100000).contains(&n) {
                return Err("range");
            }
            benchmark(Path::new(directory), n)
        }
        _ => Err("usage"),
    }
}
pub fn main() {
    if let Err(error) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        if error == "corrupt" {
            println!("error corrupt")
        } else {
            eprintln!("revision_store: {error}");
            std::process::exit(1)
        }
    }
}
