use crate::{archive::*, evaluate, query::*};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, VecDeque},
};

pub fn field_name(f: usize) -> &'static str {
    if f == 0 {
        "t"
    } else {
        "b"
    }
}
pub fn rank(db: &Archive, hits: Hits, order: &str, skip: usize, limit: usize) -> Answer<String> {
    let mut list: Vec<_> = hits.into_iter().map(|(id, h)| (id, h.score)).collect();
    match order {
        "id" => list.sort_unstable_by_key(|&(id, _)| id),
        "rank" => list.sort_unstable_by_key(|&(id, score)| (Reverse(score), id)),
        "newest" => list.sort_unstable_by_key(|&(id, score)| {
            (Reverse(db.get(id).unwrap().year), Reverse(score), id)
        }),
        "oldest" => {
            list.sort_unstable_by_key(|&(id, score)| (db.get(id).unwrap().year, Reverse(score), id))
        }
        _ => return Err("syntax"),
    }
    Ok(rows(
        list.into_iter()
            .skip(skip)
            .take(limit)
            .map(|(id, score)| format!("{id}:{score}")),
    ))
}

pub fn facets(db: &Archive, hits: Hits, key: &str, limit: usize) -> Answer<String> {
    if !matches!(key, "category" | "year") {
        return Err("syntax");
    }
    let mut groups: BTreeMap<String, (usize, i64)> = BTreeMap::new();
    for (id, hit) in hits {
        let doc = db.get(id)?;
        let label = if key == "year" {
            doc.year.to_string()
        } else {
            doc.category.clone()
        };
        let (n, sum) = groups.entry(label).or_default();
        *n += 1;
        *sum += hit.score;
    }
    let mut list: Vec<_> = groups.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(rows(
        list.into_iter()
            .take(limit)
            .map(|(v, (n, sum))| format!("{v}:{n}:{sum}")),
    ))
}

pub fn timeline(db: &Archive, hits: Hits, from: usize, to: usize) -> String {
    let mut years = BTreeMap::new();
    for (id, doc) in db.live().filter(|(_, d)| (from..=to).contains(&d.year)) {
        let (total, count, sum, best, peak) = years
            .entry(doc.year)
            .or_insert((0usize, 0usize, 0i64, 0usize, -1i64));
        *total += 1;
        if let Some(hit) = hits.get(&id) {
            *count += 1;
            *sum += hit.score;
            if hit.score > *peak {
                *best = id;
                *peak = hit.score
            }
        }
    }
    rows(
        years
            .into_iter()
            .map(|(y, (n, count, sum, best, _))| format!("{y}:{n}:{count}:{sum}:{best}")),
    )
}

fn groups(db: &Archive, hits: Hits) -> Bag {
    let mut bag = Bag::new();
    for id in hits.keys() {
        for (term, n) in db.get(*id).unwrap().bag() {
            *bag.entry(term).or_default() += n
        }
    }
    bag
}
pub fn differences(a: Bag, b: Bag, limit: Option<usize>) -> String {
    let terms: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let mut changes = Vec::new();
    for name in terms {
        let left = *a.get(name).unwrap_or(&0);
        let right = *b.get(name).unwrap_or(&0);
        if left != right {
            changes.push((name, left, right))
        }
    }
    if let Some(n) = limit {
        changes.sort_by_key(|&(name, l, r)| (Reverse((l - r).abs()), name));
        changes.truncate(n);
        return rows(
            changes
                .into_iter()
                .map(|(w, l, r)| format!("{w}:{l}:{r}:{}", l - r)),
        );
    }
    rows(changes.into_iter().map(|(w, l, r)| format!("{w}:{l}:{r}")))
}
pub fn compare(db: &Archive, left: Hits, right: Hits, limit: usize) -> String {
    differences(groups(db, left), groups(db, right), Some(limit))
}
pub fn overlap(db: &Archive) -> Answer<String> {
    let mut searches = Vec::new();
    for (name, s) in &db.saved {
        let keys: BTreeSet<_> = evaluate(db, &Query::parse(s)?).into_keys().collect();
        searches.push((name, keys));
    }
    let mut out = vec![];
    for (i, (a, l)) in searches.iter().enumerate() {
        for (b, r) in &searches[i + 1..] {
            let both = l.intersection(r).count();
            if both > 0 {
                out.push(format!("{a}:{b}:{both}:{}", l.len() + r.len() - both))
            }
        }
    }
    Ok(rows(out))
}

fn tokens(d: &Revision, field: usize) -> Vec<&str> {
    if d.live {
        d.fields[field].normalized()
    } else {
        vec![]
    }
}
fn lcs(a: &[&str], b: &[&str]) -> Vec<Vec<usize>> {
    let mut length = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            length[i][j] = if a[i] == b[j] {
                1 + length[i + 1][j + 1]
            } else {
                length[i + 1][j].max(length[i][j + 1])
            };
        }
    }
    length
}
pub fn align(first: &Revision, second: &Revision, f: usize) -> String {
    let (a, b) = (tokens(first, f), tokens(second, f));
    let length = lcs(&a, &b);
    let (mut i, mut j) = (0, 0);
    let mut steps = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            steps.push(format!("={}", a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && length[i + 1][j] == length[i][j] {
            steps.push(format!("-{}", a[i]));
            i += 1;
        } else {
            steps.push(format!("+{}", b[j]));
            j += 1
        }
    }
    rows(steps)
}
pub fn churn(versions: &[Revision]) -> String {
    let mut out = vec![];
    for (i, d) in versions.iter().enumerate() {
        let (mut kept, mut removed, mut new) = (0, 0, 0);
        for f in 0..2 {
            let a = if i > 0 {
                tokens(&versions[i - 1], f)
            } else {
                vec![]
            };
            let b = tokens(d, f);
            let common = lcs(&a, &b)[0][0];
            kept += common;
            removed += a.len() - common;
            new += b.len() - common;
        }
        out.push(format!("{}:{kept}:{removed}:{new}", i + 1))
    }
    rows(out)
}

pub fn edges(db: &Archive, id: usize, threshold: usize) -> Answer<BTreeMap<usize, usize>> {
    let mut counts = BTreeMap::new();
    for term in db.get(id)?.bag().keys() {
        for &other in db.index[term].keys() {
            if other != id {
                *counts.entry(other).or_default() += 1
            }
        }
    }
    counts.retain(|_, n| *n >= threshold);
    Ok(counts)
}
pub fn neighbors(db: &Archive, id: usize, threshold: usize, limit: usize) -> Answer<String> {
    let mut candidates: Vec<_> = edges(db, id, threshold)?.into_iter().collect();
    candidates.sort_unstable_by_key(|&(i, n)| (Reverse(n), i));
    Ok(rows(
        candidates
            .into_iter()
            .take(limit)
            .map(|(i, n)| format!("{i}:{n}")),
    ))
}
pub fn chain(db: &Archive, start: usize, end: usize, threshold: usize) -> Answer<String> {
    db.get(start)?;
    db.get(end)?;
    let mut parents = BTreeMap::from([(start, 0)]);
    let mut todo = VecDeque::from([start]);
    while let Some(id) = todo.pop_front() {
        if id == end {
            let mut path = vec![];
            let mut current = id;
            while current != 0 {
                path.push(current);
                current = parents[&current]
            }
            path.reverse();
            return Ok(csv(path));
        }
        for next in edges(db, id, threshold)?.into_keys() {
            if let std::collections::btree_map::Entry::Vacant(slot) = parents.entry(next) {
                slot.insert(id);
                todo.push_back(next)
            }
        }
    }
    Ok("-".into())
}
pub fn clusters(db: &Archive, threshold: usize) -> Answer<String> {
    let mut unseen: BTreeSet<_> = db.live().map(|(i, _)| i).collect();
    let mut out = vec![];
    while let Some(root) = unseen.pop_first() {
        let mut pending = vec![root];
        let mut group = vec![];
        while let Some(id) = pending.pop() {
            group.push(id);
            for next in edges(db, id, threshold)?.into_keys() {
                if unseen.remove(&next) {
                    pending.push(next)
                }
            }
        }
        group.sort_unstable();
        out.push(csv(group));
    }
    Ok(rows(out))
}
pub fn common(first: &Revision, second: &Revision, limit: usize) -> String {
    let other = second.bag();
    let mut list = vec![];
    for (term, count) in first.bag() {
        if let Some(&n) = other.get(&term) {
            list.push((term, count, n))
        }
    }
    list.sort_by(|(a, x, y), (b, u, v)| u.min(v).cmp(x.min(y)).then_with(|| a.cmp(b)));
    rows(
        list.into_iter()
            .take(limit)
            .map(|(w, a, b)| format!("{w}:{a}:{b}")),
    )
}
pub fn related(db: &Archive, id: usize, limit: usize) -> Answer<String> {
    let mut scores = Hits::new();
    for (term, freq) in db.get(id)?.bag() {
        let postings = &db.index[&term];
        let scale = (1 + db.count / postings.len()) as i64;
        for (&other, positions) in postings {
            if id == other {
                continue;
            }
            let tf = (positions[0].len() + positions[1].len()) as i64;
            scores.entry(other).or_default().score += tf.min(freq) * scale;
        }
    }
    rank(db, scores, "rank", 0, limit)
}

pub fn ngrams(
    db: &Archive,
    hits: Hits,
    fields: Fields,
    length: usize,
    limit: usize,
    pairs: bool,
) -> Answer<String> {
    let mut grams: BTreeMap<Vec<&str>, (usize, BTreeSet<usize>)> = BTreeMap::new();
    for id in hits.into_keys() {
        let d = db.get(id)?;
        for f in fields.indices() {
            for group in d.fields[f].normalized().windows(length) {
                let (count, docs) = grams.entry(group.to_vec()).or_default();
                *count += 1;
                docs.insert(id);
            }
        }
    }
    let mut list: Vec<_> = grams.into_iter().collect();
    list.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
    Ok(rows(list.into_iter().take(limit).map(
        |(words, (count, ids))| {
            if pairs {
                format!("{}:{count}", words.join(":"))
            } else {
                format!("{}:{count}:{}", words.join(","), ids.len())
            }
        },
    )))
}

pub fn near(
    db: &Archive,
    scope: Fields,
    left: &str,
    right: &str,
    gap: usize,
    limit: usize,
) -> String {
    let mut out = Vec::new();
    if let (Some(a), Some(b)) = (db.index.get(left), db.index.get(right)) {
        for (id, positions) in a {
            if let Some(second) = b.get(id) {
                for f in scope.indices() {
                    for &i in &positions[f] {
                        for &j in &second[f] {
                            if j <= i {
                                continue;
                            }
                            if j > i + gap + 1 {
                                break;
                            }
                            out.push(format!("{id}:{}:{i}:{j}", field_name(f)));
                            if out.len() == limit {
                                return rows(out);
                            }
                        }
                    }
                }
            }
        }
    }
    rows(out)
}
pub fn context(
    db: &Archive,
    scope: Fields,
    term: &str,
    radius: usize,
    limit: usize,
    associate: bool,
) -> Answer<String> {
    let mut out = vec![];
    let mut neighbors: BTreeMap<&str, (usize, usize, BTreeSet<usize>)> = BTreeMap::new();
    if let Some(postings) = db.index.get(term) {
        for (&id, p) in postings {
            let doc = db.get(id)?;
            for f in scope.indices() {
                let values = doc.fields[f].normalized();
                for &pos in &p[f] {
                    let left = &values[pos.saturating_sub(radius)..pos];
                    let right = &values[pos + 1..(pos + 1 + radius).min(values.len())];
                    if associate {
                        for &w in left {
                            let e = neighbors.entry(w).or_default();
                            e.0 += 1;
                            e.2.insert(id);
                        }
                        for &w in right {
                            let e = neighbors.entry(w).or_default();
                            e.1 += 1;
                            e.2.insert(id);
                        }
                    } else {
                        out.push(format!(
                            "{id}:{}:{pos}:{}:{}",
                            field_name(f),
                            csv(left),
                            csv(right)
                        ));
                        if out.len() == limit {
                            return Ok(rows(out));
                        }
                    }
                }
            }
        }
    }
    if associate {
        let mut entries: Vec<_> = neighbors.into_iter().collect();
        entries.sort_by_key(|&(name, (left, right, ref ids))| {
            (Reverse(left + right), Reverse(ids.len()), name)
        });
        out.extend(
            entries
                .into_iter()
                .take(limit)
                .map(|(w, (l, r, ids))| format!("{w}:{l}:{r}:{}", ids.len())),
        );
    }
    Ok(rows(out))
}

fn spans(hit: &Hit, field: usize, start: usize, end: usize) -> Vec<Span> {
    let mut parts: Vec<_> = hit
        .spans
        .iter()
        .copied()
        .filter(|s| s.field == field && s.start >= start && s.end <= end)
        .collect();
    parts.sort_unstable();
    parts
}
fn merged(parts: &[Span]) -> Vec<Span> {
    let mut result: Vec<Span> = vec![];
    for &s in parts {
        if let Some(last) = result.last_mut() {
            if s.start <= last.end {
                last.end = last.end.max(s.end);
                continue;
            }
        }
        result.push(s)
    }
    result
}
fn quality(parts: &[Span]) -> (usize, usize) {
    let covered = merged(parts)
        .iter()
        .map(|span| span.end - span.start + 1)
        .sum();
    (parts.len(), covered)
}
fn highlight(field: &Field, parts: &[Span], from: usize, to: usize) -> String {
    let mut start = from;
    let mut text = String::new();
    for area in merged(parts) {
        let left = field.tokens[area.start].start;
        let right = field.tokens[area.end].end;
        text.push_str(&field.raw[start..left]);
        text.push('[');
        text.push_str(&field.raw[left..right]);
        text.push(']');
        start = right;
    }
    text.push_str(&field.raw[start..to]);
    text
}
pub fn explain(mut hit: Hit) -> String {
    hit.spans.sort_unstable();
    let evidence = csv(hit
        .spans
        .iter()
        .map(|s| format!("{}{}-{}", field_name(s.field), s.start, s.end)));
    format!("score={} spans={evidence}", hit.score)
}
pub fn mark(doc: &Revision, hit: &Hit) -> String {
    let marked = |f: usize| {
        let field = &doc.fields[f];
        highlight(
            field,
            &spans(hit, f, 0, field.tokens.len() - 1),
            0,
            field.raw.len(),
        )
    };
    format!("{}|{}", marked(0), marked(1))
}
pub fn snip(doc: &Revision, hit: &Hit, width: usize) -> String {
    let mut best = None;
    let mut output = String::new();
    for f in 0..2 {
        let field = &doc.fields[f];
        let size = width.min(field.tokens.len());
        for start in 0..=field.tokens.len() - size {
            let end = start + size - 1;
            let parts = spans(hit, f, start, end);
            let score = quality(&parts);
            if best.is_some_and(|previous| previous >= score) {
                continue;
            }
            best = Some(score);
            let fragment = highlight(
                field,
                &parts,
                field.tokens[start].start,
                field.tokens[end].end,
            );
            let name = if f == 0 { "title" } else { "body" };
            output = format!("{name}:{start}:{end} {fragment}");
        }
    }
    output
}
pub fn passages(doc: &Revision, hit: &Hit, limit: usize) -> String {
    let body = &doc.fields[1];
    let tokens = &body.tokens;
    let mut list = vec![];
    let mut first = 0;
    for i in 0..tokens.len() {
        if i + 1 == tokens.len()
            || body.raw[tokens[i].end..tokens[i + 1].start].contains(['.', '?', '!'])
        {
            let score = quality(&spans(hit, 1, first, i));
            if score.0 > 0 {
                list.push((Reverse(score), first, i))
            }
            first = i + 1;
        }
    }
    list.sort_unstable();
    rows(
        list.into_iter()
            .take(limit)
            .map(|(Reverse((n, covered)), start, stop)| format!("{start}:{stop}:{n}:{covered}")),
    )
}
