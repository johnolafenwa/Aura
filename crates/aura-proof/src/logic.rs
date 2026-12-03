//! Formulas: terms turned into negation normal form over three kinds of
//! literal (a boolean term, an equality of uninterpreted terms, a linear
//! integer constraint), with `ite`, `abs`, `div` and `mod` by a numeral
//! replaced by what defines them.

use std::collections::{BTreeMap, HashSet};

use crate::term::{Node, Sort, TermId, Terms};

/// `sum(coeff * leaf) + constant`, with integer coefficients. Leaves are
/// integer terms the arithmetic does not look inside.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Linear {
    pub coeffs: BTreeMap<TermId, i128>,
    pub constant: i128,
}

impl Linear {
    fn constant(value: i128) -> Linear {
        Linear {
            coeffs: BTreeMap::new(),
            constant: value,
        }
    }

    fn leaf(id: TermId) -> Linear {
        Linear {
            coeffs: BTreeMap::from([(id, 1)]),
            constant: 0,
        }
    }

    pub fn add_scaled(&mut self, other: &Linear, factor: i128) -> Option<()> {
        for (&leaf, &coeff) in &other.coeffs {
            let entry = self.coeffs.entry(leaf).or_insert(0);
            *entry = entry.checked_add(coeff.checked_mul(factor)?)?;
            if *entry == 0 {
                self.coeffs.remove(&leaf);
            }
        }
        self.constant = self
            .constant
            .checked_add(other.constant.checked_mul(factor)?)?;
        Some(())
    }

    fn scaled(&self, factor: i128) -> Option<Linear> {
        let mut out = Linear::constant(0);
        out.add_scaled(self, factor)?;
        Some(out)
    }

    fn minus(&self, other: &Linear) -> Option<Linear> {
        let mut out = self.clone();
        out.add_scaled(other, -1)?;
        Some(out)
    }
}

/// A literal of the theory.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lit {
    /// A boolean term, holding (`true`) or not.
    Bool(TermId, bool),
    /// Two terms of a sort the engine does not interpret are equal, or
    /// are not.
    Eq(TermId, TermId, bool),
    /// `linear <= 0`.
    Le(Linear),
    /// `linear = 0`.
    Zero(Linear),
}

impl Lit {
    /// The literal that holds exactly when this one does not, where that
    /// is a single literal.
    pub fn negated(&self) -> Option<Lit> {
        match self {
            Lit::Bool(id, value) => Some(Lit::Bool(*id, !value)),
            Lit::Eq(a, b, value) => Some(Lit::Eq(*a, *b, !value)),
            // not (e <= 0) is e >= 1, that is 1 - e <= 0.
            Lit::Le(linear) => {
                let mut flipped = linear.scaled(-1)?;
                flipped.constant = flipped.constant.checked_add(1)?;
                Some(Lit::Le(flipped))
            }
            Lit::Zero(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Formula {
    True,
    False,
    Lit(Lit),
    And(Vec<Formula>),
    Or(Vec<Formula>),
}

fn and(parts: Vec<Formula>) -> Formula {
    let mut out = Vec::new();
    for part in parts {
        match part {
            Formula::True => {}
            Formula::False => return Formula::False,
            Formula::And(inner) => out.extend(inner),
            other => out.push(other),
        }
    }
    match out.len() {
        0 => Formula::True,
        1 => out.pop().expect("one part"),
        _ => Formula::And(out),
    }
}

fn or(parts: Vec<Formula>) -> Formula {
    let mut out = Vec::new();
    for part in parts {
        match part {
            Formula::False => {}
            Formula::True => return Formula::True,
            Formula::Or(inner) => out.extend(inner),
            other => out.push(other),
        }
    }
    match out.len() {
        0 => Formula::False,
        1 => out.pop().expect("one part"),
        _ => Formula::Or(out),
    }
}

/// How large a formula one fact may become before the engine leaves it
/// out (which only weakens what it knows).
const MAX_NODES: usize = 20_000;

/// Turns terms into formulas. Definitions of the `ite`, `abs`, `div` and
/// `mod` terms met on the way are collected in `sides`, once each: they
/// hold whatever the term's value, so they are simply conjoined.
pub struct Builder<'a> {
    pub terms: &'a mut Terms,
    pub sides: Vec<Formula>,
    defined: HashSet<TermId>,
    nodes: usize,
    depth: usize,
}

/// How deeply `nnf` and `linear` may recurse.
const MAX_DEPTH: usize = 400;

impl<'a> Builder<'a> {
    pub fn new(terms: &'a mut Terms) -> Builder<'a> {
        Builder {
            terms,
            sides: Vec::new(),
            defined: HashSet::new(),
            nodes: 0,
            depth: 0,
        }
    }

    fn charge(&mut self) -> Option<()> {
        self.nodes += 1;
        (self.nodes <= MAX_NODES).then_some(())
    }

    /// The formula that holds when `term` is `positive`.
    pub fn nnf(&mut self, term: TermId, positive: bool) -> Option<Formula> {
        self.charge()?;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return None;
        }
        let result = self.nnf_inner(term, positive);
        self.depth -= 1;
        result
    }

    fn nnf_inner(&mut self, term: TermId, positive: bool) -> Option<Formula> {
        let node = self.terms.node(term).clone();
        let (name, args) = match node {
            Node::True => {
                return Some(if positive {
                    Formula::True
                } else {
                    Formula::False
                })
            }
            Node::False => {
                return Some(if positive {
                    Formula::False
                } else {
                    Formula::True
                })
            }
            Node::App(name, args) => (name, args),
            _ => return self.atom(term, positive),
        };
        let all = |b: &mut Self, positive: bool| -> Option<Vec<Formula>> {
            args.iter().map(|&arg| b.nnf(arg, positive)).collect()
        };
        match (name.as_str(), args.len()) {
            ("not", 1) => self.nnf(args[0], !positive),
            ("and", _) => {
                let parts = all(self, positive)?;
                Some(if positive { and(parts) } else { or(parts) })
            }
            ("or", _) => {
                let parts = all(self, positive)?;
                Some(if positive { or(parts) } else { and(parts) })
            }
            ("=>", n) if n >= 2 => {
                // a => b => c is a => (b => c): not(a and b) or c.
                let mut parts = Vec::new();
                for &arg in &args[..n - 1] {
                    parts.push(self.nnf(arg, false)?);
                }
                parts.push(self.nnf(args[n - 1], true)?);
                let implication = or(parts);
                Some(if positive {
                    implication
                } else {
                    // not (or ...) with the first parts negated back.
                    let mut parts = Vec::new();
                    for &arg in &args[..n - 1] {
                        parts.push(self.nnf(arg, true)?);
                    }
                    parts.push(self.nnf(args[n - 1], false)?);
                    and(parts)
                })
            }
            ("xor", 2) => self.iff(args[0], args[1], !positive),
            ("ite", 3) if *self.terms.sort(term) == Sort::Bool => {
                let c = self.nnf(args[0], true)?;
                let not_c = self.nnf(args[0], false)?;
                let a = self.nnf(args[1], positive)?;
                let b = self.nnf(args[2], positive)?;
                Some(or(vec![and(vec![c, a]), and(vec![not_c, b])]))
            }
            ("=", n) if n >= 2 => {
                let mut parts = Vec::new();
                for pair in args.windows(2) {
                    parts.push(self.equal(pair[0], pair[1], true)?);
                }
                if positive {
                    Some(and(parts))
                } else {
                    let mut negated = Vec::new();
                    for pair in args.windows(2) {
                        negated.push(self.equal(pair[0], pair[1], false)?);
                    }
                    Some(or(negated))
                }
            }
            ("distinct", n) if n >= 2 => {
                let mut parts = Vec::new();
                for i in 0..n {
                    for j in i + 1..n {
                        parts.push(self.equal(args[i], args[j], !positive)?);
                    }
                }
                Some(if positive { and(parts) } else { or(parts) })
            }
            ("<=" | "<" | ">=" | ">", n)
                if n >= 2 && args.iter().all(|&a| *self.terms.sort(a) == Sort::Int) =>
            {
                let mut parts = Vec::new();
                for pair in args.windows(2) {
                    parts.push(self.compare(&name, pair[0], pair[1], positive)?);
                }
                Some(if positive { and(parts) } else { or(parts) })
            }
            _ => self.atom(term, positive),
        }
    }

    fn atom(&mut self, term: TermId, positive: bool) -> Option<Formula> {
        self.define_inside(term)?;
        Some(Formula::Lit(Lit::Bool(term, positive)))
    }

    fn iff(&mut self, a: TermId, b: TermId, positive: bool) -> Option<Formula> {
        let a_true = self.nnf(a, true)?;
        let a_false = self.nnf(a, false)?;
        let b_true = self.nnf(b, positive)?;
        let b_false = self.nnf(b, !positive)?;
        Some(or(vec![
            and(vec![a_true, b_true]),
            and(vec![a_false, b_false]),
        ]))
    }

    fn equal(&mut self, a: TermId, b: TermId, positive: bool) -> Option<Formula> {
        match (self.terms.sort(a).clone(), self.terms.sort(b).clone()) {
            (Sort::Bool, Sort::Bool) => self.iff(a, b, positive),
            (Sort::Int, Sort::Int) => {
                let difference = self.linear(a)?.minus(&self.linear(b)?)?;
                if positive {
                    Some(constraint(Lit::Zero(difference)))
                } else {
                    // a != b is a < b or a > b.
                    let mut below = difference.clone();
                    below.constant = below.constant.checked_add(1)?;
                    let mut above = difference.scaled(-1)?;
                    above.constant = above.constant.checked_add(1)?;
                    Some(or(vec![
                        constraint(Lit::Le(below)),
                        constraint(Lit::Le(above)),
                    ]))
                }
            }
            _ => {
                self.define_inside(a)?;
                self.define_inside(b)?;
                if a == b {
                    return Some(if positive {
                        Formula::True
                    } else {
                        Formula::False
                    });
                }
                let (a, b) = (a.min(b), a.max(b));
                Some(Formula::Lit(Lit::Eq(a, b, positive)))
            }
        }
    }

    /// `a op b` (or its negation) over integers.
    fn compare(&mut self, op: &str, a: TermId, b: TermId, positive: bool) -> Option<Formula> {
        let (a, b) = (self.linear(a)?, self.linear(b)?);
        // Each comparison as `x <= 0`, using that integers are whole: a <
        // b is a - b + 1 <= 0.
        let (op, a, b) = match (op, positive) {
            ("<=", true) | (">", false) => ("<=", a, b),
            ("<", true) | (">=", false) => ("<", a, b),
            (">=", true) | ("<", false) => ("<=", b, a),
            (">", true) | ("<=", false) => ("<", b, a),
            _ => return None,
        };
        let mut difference = a.minus(&b)?;
        if op == "<" {
            difference.constant = difference.constant.checked_add(1)?;
        }
        Some(constraint(Lit::Le(difference)))
    }

    /// The linear form of an integer term.
    pub fn linear(&mut self, term: TermId) -> Option<Linear> {
        self.charge()?;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return None;
        }
        let result = self.linear_inner(term);
        self.depth -= 1;
        result
    }

    fn linear_inner(&mut self, term: TermId) -> Option<Linear> {
        let node = self.terms.node(term).clone();
        let Node::App(name, args) = node else {
            return Some(match node {
                Node::Num(value) => Linear::constant(value),
                _ => Linear::leaf(term),
            });
        };
        match (name.as_str(), args.len()) {
            ("+", _) => {
                let mut sum = Linear::constant(0);
                for &arg in &args {
                    let part = self.linear(arg)?;
                    sum.add_scaled(&part, 1)?;
                }
                Some(sum)
            }
            ("-", 1) => self.linear(args[0])?.scaled(-1),
            ("-", _) => {
                let mut difference = self.linear(args[0])?;
                for &arg in &args[1..] {
                    let part = self.linear(arg)?;
                    difference.add_scaled(&part, -1)?;
                }
                Some(difference)
            }
            ("*", _) => {
                // Linear when at most one factor is not a number.
                let mut factor = 1i128;
                let mut variable: Option<Linear> = None;
                let mut nonlinear = false;
                for &arg in &args {
                    let part = self.linear(arg)?;
                    if part.coeffs.is_empty() {
                        factor = factor.checked_mul(part.constant)?;
                    } else if variable.is_none() {
                        variable = Some(part);
                    } else {
                        nonlinear = true;
                    }
                }
                if nonlinear {
                    self.define_inside(term)?;
                    return Some(Linear::leaf(term));
                }
                match variable {
                    None => Some(Linear::constant(factor)),
                    Some(variable) => variable.scaled(factor),
                }
            }
            _ => {
                self.define_inside(term)?;
                Some(Linear::leaf(term))
            }
        }
    }

    /// The axiom about reading `array`, a write `(store b i v)` or a
    /// constant array, at the index of the read `read` (whose array the
    /// search found equal to `array`). It is stated about the read of
    /// `array` itself, which holds whatever else is true, and congruence
    /// carries it to `read` wherever the two arrays are equal: the read
    /// is `v` at `i` and a read of `b` elsewhere, or the constant.
    pub fn read_axiom(&mut self, read: TermId, array: TermId) -> Option<Formula> {
        let Node::App(_, read_args) = self.terms.node(read).clone() else {
            return None;
        };
        let Node::App(name, args) = self.terms.node(array).clone() else {
            return None;
        };
        let index = read_args[1];
        let sort = self.terms.sort(read).clone();
        let direct = self.terms.app("select", vec![array, index], sort.clone());
        if name != "store" {
            return self.equal(direct, args[0], true);
        }
        let elsewhere = self.terms.app("select", vec![args[0], index], sort);
        let same = and(vec![
            self.equal(args[1], index, true)?,
            self.equal(direct, args[2], true)?,
        ]);
        let different = and(vec![
            self.equal(args[1], index, false)?,
            self.equal(direct, elsewhere, true)?,
        ]);
        Some(or(vec![same, different]))
    }

    /// Adds the definitions of `term` and of every term inside it, once
    /// each: an `ite`, `abs`, or a `div` or `mod` by a nonzero numeral.
    fn define_inside(&mut self, term: TermId) -> Option<()> {
        let mut stack = vec![term];
        while let Some(id) = stack.pop() {
            if !self.defined.insert(id) {
                continue;
            }
            self.charge()?;
            let node = self.terms.node(id).clone();
            let Node::App(name, args) = node else {
                continue;
            };
            stack.extend(args.iter().copied());
            let side = match (name.as_str(), args.len()) {
                ("ite", 3) => {
                    let c = self.nnf(args[0], true)?;
                    let not_c = self.nnf(args[0], false)?;
                    let then = self.equal(id, args[1], true)?;
                    let otherwise = self.equal(id, args[2], true)?;
                    Some(or(vec![and(vec![c, then]), and(vec![not_c, otherwise])]))
                }
                ("abs", 1) if *self.terms.sort(id) == Sort::Int => {
                    let x = self.linear(args[0])?;
                    let result = Linear::leaf(id);
                    let mut nonneg = x.scaled(-1)?; // -x <= 0
                    let _ = &mut nonneg;
                    let mut negative = x.clone(); // x + 1 <= 0
                    negative.constant = negative.constant.checked_add(1)?;
                    Some(or(vec![
                        and(vec![
                            constraint(Lit::Le(nonneg)),
                            constraint(Lit::Zero(result.minus(&x)?)),
                        ]),
                        and(vec![
                            constraint(Lit::Le(negative)),
                            constraint(Lit::Zero(result.minus(&x.scaled(-1)?)?)),
                        ]),
                    ]))
                }
                ("div" | "mod", 2) if *self.terms.sort(id) == Sort::Int => {
                    match self.terms.node(args[1]).clone() {
                        Node::Num(k) if k != 0 => {
                            let quotient = self.terms.app("div", args.clone(), Sort::Int);
                            let remainder = self.terms.app("mod", args.clone(), Sort::Int);
                            self.defined.insert(quotient);
                            self.defined.insert(remainder);
                            let x = self.linear(args[0])?;
                            // x = k * q + r, 0 <= r <= |k| - 1.
                            let mut sum = Linear::leaf(quotient).scaled(k)?;
                            sum.add_scaled(&Linear::leaf(remainder), 1)?;
                            let defining = sum.minus(&x)?;
                            let low = Linear::leaf(remainder).scaled(-1)?;
                            let mut high = Linear::leaf(remainder);
                            high.constant = 1i128.checked_sub(k.checked_abs()?)?;
                            Some(and(vec![
                                constraint(Lit::Zero(defining)),
                                constraint(Lit::Le(low)),
                                constraint(Lit::Le(high)),
                            ]))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(side) = side {
                self.sides.push(side);
            }
        }
        Some(())
    }
}

/// A linear literal, decided at once when it has no leaves.
fn constraint(lit: Lit) -> Formula {
    match &lit {
        Lit::Le(linear) if linear.coeffs.is_empty() => {
            if linear.constant <= 0 {
                Formula::True
            } else {
                Formula::False
            }
        }
        Lit::Zero(linear) if linear.coeffs.is_empty() => {
            if linear.constant == 0 {
                Formula::True
            } else {
                Formula::False
            }
        }
        _ => Formula::Lit(lit),
    }
}
