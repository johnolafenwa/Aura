//! Deciding a conjunction of literals: congruence closure over every
//! term, then linear integer arithmetic over the classes of integer
//! leaves.

use std::collections::{BTreeMap, HashMap};

use crate::logic::{Linear, Lit};
use crate::rat::Rat;
use crate::simplex::{GaveUp, Simplex};
use crate::term::{Node, TermId, Terms};

/// What a conjunction of literals is.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No assignment satisfies it.
    Unsat,
    /// The procedure found no conflict. It may still be unsatisfiable
    /// for reasons the engine does not model. The array reads it found
    /// on written or constant arrays are listed, each with the write (or
    /// constant array) it reads: the axiom relating them may settle it.
    Open(Vec<(TermId, TermId)>),
}

/// Limits on one theory check.
pub struct Limits {
    pub pivots: usize,
    pub branches: usize,
    /// Terms and literals looked at, across all checks.
    pub work: usize,
}

struct UnionFind {
    parent: Vec<u32>,
}

impl UnionFind {
    fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let next = self.parent[x as usize];
            self.parent[x as usize] = self.parent[next as usize];
            x = next;
        }
        x
    }

    fn union(&mut self, a: u32, b: u32) -> bool {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return false;
        }
        self.parent[ra.max(rb) as usize] = ra.min(rb);
        true
    }
}

/// Every term reachable from `roots`, children first.
fn closure(terms: &Terms, roots: impl Iterator<Item = TermId>) -> Vec<TermId> {
    let mut seen = vec![false; terms.len()];
    let mut order = Vec::new();
    let mut stack: Vec<(TermId, bool)> = roots.map(|id| (id, false)).collect();
    while let Some((id, expanded)) = stack.pop() {
        if expanded {
            order.push(id);
            continue;
        }
        if seen[id as usize] {
            continue;
        }
        seen[id as usize] = true;
        stack.push((id, true));
        for &arg in terms.args(id) {
            if !seen[arg as usize] {
                stack.push((arg, false));
            }
        }
    }
    order
}

/// Decides the conjunction of `lits`.
///
/// With `integer` false only the rational relaxation is solved (and the
/// bounds rounded), which is cheaper and is all a check before the case
/// split ends needs: it only prunes.
pub fn check(
    terms: &mut Terms,
    lits: &[Lit],
    limits: &mut Limits,
    integer: bool,
) -> Result<Verdict, GaveUp> {
    // The terms the literals mention, and everything inside them, and the
    // numbers a leaf is said to equal.
    let mut roots = vec![Terms::TRUE, Terms::FALSE];
    let mut direct: Vec<(TermId, TermId)> = Vec::new();
    for lit in lits {
        match lit {
            Lit::Bool(id, value) => {
                roots.push(*id);
                direct.push((*id, if *value { Terms::TRUE } else { Terms::FALSE }));
            }
            Lit::Eq(a, b, positive) => {
                roots.extend([*a, *b]);
                if *positive {
                    direct.push((*a, *b));
                }
            }
            Lit::Le(linear) => roots.extend(linear.coeffs.keys().copied()),
            Lit::Zero(linear) => {
                roots.extend(linear.coeffs.keys().copied());
                if let Some((a, b)) = equal_leaves(linear) {
                    let b = match b {
                        Leaf::Term(b) => b,
                        Leaf::Number(value) => terms.num(value),
                    };
                    roots.push(b);
                    direct.push((a, b));
                }
            }
        }
    }
    let all = closure(terms, roots.into_iter());
    let cost = all.len() + lits.len();
    if cost > limits.work {
        return Err(GaveUp);
    }
    limits.work -= cost;
    // Dense local numbering of the terms involved.
    let local: HashMap<TermId, u32> = all
        .iter()
        .enumerate()
        .map(|(index, &id)| (id, index as u32))
        .collect();
    let mut uf = UnionFind {
        parent: (0..all.len() as u32).collect(),
    };
    let at = |id: TermId| local[&id];
    for (a, b) in direct {
        uf.union(at(a), at(b));
    }
    // Congruence: applications of one function to equal arguments are
    // equal. Repeated until nothing more merges.
    loop {
        let mut signatures: HashMap<(&str, Vec<u32>), u32> = HashMap::new();
        let mut merged = false;
        for &id in &all {
            let Node::App(name, args) = terms.node(id) else {
                continue;
            };
            let key = (
                name.as_str(),
                args.iter().map(|&arg| uf.find(at(arg))).collect::<Vec<_>>(),
            );
            let mine = at(id);
            match signatures.get(&key) {
                Some(&other) => merged |= uf.union(mine, other),
                None => {
                    signatures.insert(key, mine);
                }
            }
        }
        if !merged {
            break;
        }
    }
    if uf.find(at(Terms::TRUE)) == uf.find(at(Terms::FALSE)) {
        return Ok(Verdict::Unsat);
    }
    // Two different numbers in one class.
    let mut numbers: HashMap<u32, i128> = HashMap::new();
    for &id in &all {
        if let Node::Num(value) = terms.node(id) {
            let class = uf.find(at(id));
            if let Some(&other) = numbers.get(&class) {
                if other != *value {
                    return Ok(Verdict::Unsat);
                }
            }
            numbers.insert(class, *value);
        }
    }
    for lit in lits {
        if let Lit::Eq(a, b, false) = lit {
            if uf.find(at(*a)) == uf.find(at(*b)) {
                return Ok(Verdict::Unsat);
            }
        }
    }
    // Reads of arrays that are equal to a write or a constant array.
    let mut arrays: HashMap<u32, Vec<TermId>> = HashMap::new();
    for &id in &all {
        if let Node::App(name, args) = terms.node(id) {
            let is_array = (name == "store" && args.len() == 3)
                || (name.starts_with("(as const") && args.len() == 1);
            if is_array {
                arrays.entry(uf.find(at(id))).or_default().push(id);
            }
        }
    }
    let mut reads = Vec::new();
    if !arrays.is_empty() {
        for &id in &all {
            if let Node::App(name, args) = terms.node(id) {
                if name == "select" && args.len() == 2 {
                    if let Some(writes) = arrays.get(&uf.find(at(args[0]))) {
                        reads.extend(writes.iter().map(|&write| (id, write)));
                    }
                }
            }
        }
    }
    // Arithmetic over the classes of integer leaves.
    let mut vars: BTreeMap<u32, usize> = BTreeMap::new();
    let mut constraints: Vec<Constraint> = Vec::new();
    for lit in lits {
        let (linear, is_eq) = match lit {
            Lit::Le(linear) => (linear, false),
            Lit::Zero(linear) => (linear, true),
            _ => continue,
        };
        let mut coeffs: BTreeMap<usize, i128> = BTreeMap::new();
        let mut constant = linear.constant;
        for (&leaf, &coeff) in &linear.coeffs {
            let class = uf.find(at(leaf));
            if let Some(&value) = numbers.get(&class) {
                constant = coeff
                    .checked_mul(value)
                    .and_then(|v| constant.checked_add(v))
                    .ok_or(GaveUp)?;
                continue;
            }
            let next = vars.len();
            let var = *vars.entry(class).or_insert(next);
            let entry = coeffs.entry(var).or_insert(0);
            *entry = entry.checked_add(coeff).ok_or(GaveUp)?;
            if *entry == 0 {
                coeffs.remove(&var);
            }
        }
        let mut coeffs: Vec<(usize, i128)> = coeffs.into_iter().collect();
        if coeffs.is_empty() {
            let holds = if is_eq { constant == 0 } else { constant <= 0 };
            if !holds {
                return Ok(Verdict::Unsat);
            }
            continue;
        }
        // Divide through by the coefficients' common factor: over the
        // integers, g*e <= -c is e <= floor(-c / g), and g*e = -c needs g
        // to divide c.
        let g = coeffs.iter().fold(0i128, |g, &(_, c)| gcd(g, c));
        if g > 1 {
            if is_eq && constant % g != 0 {
                return Ok(Verdict::Unsat);
            }
            for (_, c) in &mut coeffs {
                *c /= g;
            }
            // e + c/g <= 0 becomes e <= floor(-c / g).
            let bound = constant.checked_neg().ok_or(GaveUp)?.div_euclid(g);
            constant = bound.checked_neg().ok_or(GaveUp)?;
        }
        constraints.push((coeffs, constant, is_eq));
    }
    if constraints.is_empty() {
        return Ok(Verdict::Open(reads));
    }
    let mut simplex = Simplex::new(vars.len());
    for (coeffs, constant, is_eq) in constraints {
        // Keep the first coefficient positive, so a form and its
        // negation share one slack variable.
        let (coeffs, constant, flip) = if coeffs[0].1 < 0 {
            let negated: Vec<(usize, i128)> = coeffs
                .iter()
                .map(|&(v, c)| c.checked_neg().map(|c| (v, c)))
                .collect::<Option<_>>()
                .ok_or(GaveUp)?;
            (negated, constant.checked_neg().ok_or(GaveUp)?, true)
        } else {
            (coeffs, constant, false)
        };
        // Now the literal reads (coeffs . x) + constant {<=, >=, =} 0.
        let bound = Rat::int(constant.checked_neg().ok_or(GaveUp)?);
        let ok = if is_eq {
            simplex.assert_le(&coeffs, bound)? && simplex.assert_ge(&coeffs, bound)?
        } else if flip {
            simplex.assert_ge(&coeffs, bound)?
        } else {
            simplex.assert_le(&coeffs, bound)?
        };
        if !ok {
            return Ok(Verdict::Unsat);
        }
    }
    let feasible = if integer {
        simplex.integer_feasible(&mut limits.pivots, &mut limits.branches)?
    } else {
        simplex.feasible(&mut limits.pivots)?
    };
    if feasible {
        Ok(Verdict::Open(reads))
    } else {
        Ok(Verdict::Unsat)
    }
}

/// `sum(coeff * var) + constant` compared with zero: `= 0` when the flag
/// is set, else `<= 0`.
type Constraint = (Vec<(usize, i128)>, i128, bool);

/// The greatest common divisor of the magnitudes, or 1 when it does not
/// fit an `i128` (only 2^127), which just skips the division by it.
fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    i128::try_from(a).unwrap_or(1)
}

enum Leaf {
    Term(TermId),
    Number(i128),
}

/// When `linear = 0` says that one leaf equals another leaf or a number,
/// those two.
fn equal_leaves(linear: &Linear) -> Option<(TermId, Leaf)> {
    let entries: Vec<(TermId, i128)> = linear.coeffs.iter().map(|(&k, &v)| (k, v)).collect();
    match entries.as_slice() {
        [(a, ca), (b, cb)] if linear.constant == 0 && matches!((*ca, *cb), (1, -1) | (-1, 1)) => {
            Some((*a, Leaf::Term(*b)))
        }
        [(a, 1)] => Some((*a, Leaf::Number(linear.constant.checked_neg()?))),
        [(a, -1)] => Some((*a, Leaf::Number(linear.constant))),
        _ => None,
    }
}
