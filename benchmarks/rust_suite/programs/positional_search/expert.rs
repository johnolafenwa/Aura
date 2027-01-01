// A score-only plan avoids constructing evidence for ranking, counts and
// aggregations. Cache immutable posting scores between updates. Merge sorted
// runs directly, and evaluate exclusions only over positive candidates.
mod analysis;
mod archive;
mod client_checks;
mod driver;
mod evidence;
mod query;

use archive::*;
use evidence::evaluate;
use query::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

type Run = Rc<Vec<(usize, i64)>>;
#[derive(Default)]
pub(crate) struct Cache {
    atoms: RefCell<HashMap<Atom, Run>>,
}
fn invalidate(cache: &mut Cache) {
    cache.atoms.get_mut().clear()
}

fn term(db: &Archive, a: &Atom, word: &str) -> Vec<(usize, i64)> {
    let Some(postings) = db.index.get(word) else {
        return vec![];
    };
    let mut values = Vec::with_capacity(postings.len());
    for (&id, p) in postings {
        let title = 3 * p[0].len();
        let body = p[1].len();
        let raw = match a.fields {
            Fields::Title => title,
            Fields::Body => body,
            Fields::Any => title + body,
        };
        if raw > 0 {
            values.push((id, raw as i64))
        }
    }
    if !values.is_empty() {
        let scale = (1 + db.count / values.len()) as i64 * a.weight;
        for (_, score) in &mut values {
            *score *= scale
        }
    }
    values
}
fn postings(db: &Archive, atom: &Atom) -> Run {
    if let Some(run) = db.cache.atoms.borrow().get(atom) {
        return run.clone();
    }
    let values = match &atom.pattern {
        Pattern::Exact(name) => term(db, atom, name),
        _ => atom
            .hits(db)
            .into_iter()
            .map(|(id, hit)| (id, hit.score))
            .collect(),
    };
    let run = Rc::new(values);
    let mut cache = db.cache.atoms.borrow_mut();
    if cache.len() >= 256 {
        cache.clear()
    }
    cache.insert(atom.clone(), run.clone());
    run
}

fn intersection(a: &[(usize, i64)], b: &[(usize, i64)]) -> Run {
    let (small, large) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(small.len());
    let mut tail = large;
    for &(id, score) in small {
        if tail.is_empty() {
            break;
        }
        let start = tail.partition_point(|&(n, _)| n < id);
        tail = &tail[start..];
        if let Some(&(i, other)) = tail.first() {
            if i == id {
                out.push((id, score + other));
                tail = &tail[1..]
            }
        }
    }
    Rc::new(out)
}

fn union(a: &[(usize, i64)], b: &[(usize, i64)]) -> Run {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].0 < b[j].0 {
            out.push(a[i]);
            i += 1
        } else if b[j].0 < a[i].0 {
            out.push(b[j]);
            j += 1
        } else {
            out.push((a[i].0, a[i].1 + b[j].1));
            i += 1;
            j += 1
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    Rc::new(out)
}

fn constrain(db: &Archive, candidates: &Query, predicate: &Query, positive: bool) -> Run {
    let matched = plan(db, candidates);
    Rc::new(
        matched
            .iter()
            .copied()
            .filter(|&(id, _)| predicate.matches(db.get(id).unwrap()) == positive)
            .collect(),
    )
}

fn plan(db: &Archive, q: &Query) -> Run {
    match q {
        Query::Text(a) => postings(db, a),
        Query::Filter(f) => Rc::new(
            db.live()
                .filter(|(_, d)| f.matches(d))
                .map(|(id, _)| (id, 0))
                .collect(),
        ),
        Query::Not(sub) => Rc::new(
            db.live()
                .filter(|(_, d)| !sub.matches(d))
                .map(|(id, _)| (id, 0))
                .collect(),
        ),
        Query::And(a, b) => match (a.as_ref(), b.as_ref()) {
            (Query::Not(negative), _) => constrain(db, b, negative, false),
            (_, Query::Not(negative)) => constrain(db, a, negative, false),
            (filter @ Query::Filter(_), _) => constrain(db, b, filter, true),
            (_, filter @ Query::Filter(_)) => constrain(db, a, filter, true),
            _ => intersection(&plan(db, a), &plan(db, b)),
        },
        Query::Or(a, b) => union(&plan(db, a), &plan(db, b)),
    }
}

fn scores(db: &Archive, query: &Query) -> Hits {
    plan(db, query)
        .iter()
        .map(|&(id, score)| {
            (
                id,
                Hit {
                    score,
                    spans: vec![],
                },
            )
        })
        .collect()
}
fn main() {
    driver::main()
}
