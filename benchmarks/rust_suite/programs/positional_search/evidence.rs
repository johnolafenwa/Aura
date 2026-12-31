use crate::{archive::*, query::*};
pub(crate) fn evaluate(db: &Archive, query: &Query) -> Hits {
    match query {
        Query::Not(q) => {
            let excluded = evaluate(db, q);
            db.live()
                .filter(|(id, _)| !excluded.contains_key(id))
                .map(|(id, _)| (id, Hit::default()))
                .collect()
        }
        Query::And(a, b) => {
            let mut left = evaluate(db, a);
            let mut right = evaluate(db, b);
            left.retain(|id, result| {
                if let Some(other) = right.remove(id) {
                    result.add(other);
                    true
                } else {
                    false
                }
            });
            left
        }
        Query::Or(a, b) => {
            let mut left = evaluate(db, a);
            for (id, other) in evaluate(db, b) {
                left.entry(id).or_default().add(other)
            }
            left
        }
        Query::Filter(f) => db
            .live()
            .filter(|(_, d)| f.matches(d))
            .map(|(id, _)| (id, Hit::default()))
            .collect(),
        Query::Text(atom) => atom.hits(db),
    }
}
