//! Linear arithmetic: the general simplex method of Dutertre and de Moura
//! over exact rationals, with branch and bound for integer variables.

use std::collections::BTreeMap;

use crate::rat::Rat;

/// Why the procedure stopped without an answer.
#[derive(Debug, PartialEq, Eq)]
pub struct GaveUp;

#[derive(Clone)]
pub struct Simplex {
    /// Each variable's bounds and current value.
    lower: Vec<Option<Rat>>,
    upper: Vec<Option<Rat>>,
    value: Vec<Rat>,
    /// For a basic variable, its row: the variable as a sum of nonbasic
    /// ones.
    rows: BTreeMap<usize, BTreeMap<usize, Rat>>,
    /// How many variables the constraints were stated over (the rest are
    /// slack variables for linear forms).
    originals: usize,
    /// The slack variable of each linear form, so a form met twice is
    /// bounded twice rather than given two variables.
    slacks: BTreeMap<Vec<(usize, i128)>, usize>,
}

impl Simplex {
    pub fn new(originals: usize) -> Simplex {
        Simplex {
            lower: vec![None; originals],
            upper: vec![None; originals],
            value: vec![Rat::ZERO; originals],
            rows: BTreeMap::new(),
            originals,
            slacks: BTreeMap::new(),
        }
    }

    /// The variable equal to `sum(coeff * var)`: an original variable when
    /// the form is one with coefficient 1, else a slack variable.
    fn form(&mut self, terms: &[(usize, i128)]) -> Result<(usize, Rat), GaveUp> {
        if let [(var, coeff)] = terms {
            return Ok((*var, Rat::int(*coeff)));
        }
        if let Some(&slack) = self.slacks.get(terms) {
            return Ok((slack, Rat::ONE));
        }
        let slack = self.value.len();
        self.lower.push(None);
        self.upper.push(None);
        // The row in terms of the current nonbasic variables.
        let mut row: BTreeMap<usize, Rat> = BTreeMap::new();
        let mut value = Rat::ZERO;
        for &(var, coeff) in terms {
            let coeff = Rat::int(coeff);
            value = value
                .add(coeff.mul(self.value[var]).ok_or(GaveUp)?)
                .ok_or(GaveUp)?;
            match self.rows.get(&var) {
                Some(basic_row) => {
                    for (&inner, &factor) in basic_row {
                        add_to(&mut row, inner, coeff.mul(factor).ok_or(GaveUp)?)?;
                    }
                }
                None => add_to(&mut row, var, coeff)?,
            }
        }
        self.value.push(value);
        self.rows.insert(slack, row);
        self.slacks.insert(terms.to_vec(), slack);
        Ok((slack, Rat::ONE))
    }

    /// Asserts `sum(coeff * var) <= bound`. `Ok(false)` when the bounds
    /// alone already conflict.
    pub fn assert_le(&mut self, terms: &[(usize, i128)], bound: Rat) -> Result<bool, GaveUp> {
        let (var, scale) = self.form(terms)?;
        let bound = bound.div(scale).ok_or(GaveUp)?;
        if scale.signum() > 0 {
            self.tighten_upper(var, bound)
        } else {
            self.tighten_lower(var, bound)
        }
    }

    /// Asserts `sum(coeff * var) >= bound`.
    pub fn assert_ge(&mut self, terms: &[(usize, i128)], bound: Rat) -> Result<bool, GaveUp> {
        let (var, scale) = self.form(terms)?;
        let bound = bound.div(scale).ok_or(GaveUp)?;
        if scale.signum() > 0 {
            self.tighten_lower(var, bound)
        } else {
            self.tighten_upper(var, bound)
        }
    }

    fn tighten_upper(&mut self, var: usize, bound: Rat) -> Result<bool, GaveUp> {
        // Variables stand for integers when they are original ones or
        // integer forms of them, so a bound can be rounded down.
        let bound = Rat::int(bound.floor());
        if self.upper[var].is_some_and(|old| old <= bound) {
            return Ok(true);
        }
        if self.lower[var].is_some_and(|low| low > bound) {
            return Ok(false);
        }
        self.upper[var] = Some(bound);
        if !self.rows.contains_key(&var) && self.value[var] > bound {
            self.update(var, bound)?;
        }
        Ok(true)
    }

    fn tighten_lower(&mut self, var: usize, bound: Rat) -> Result<bool, GaveUp> {
        let bound = Rat::int(bound.ceil().ok_or(GaveUp)?);
        if self.lower[var].is_some_and(|old| old >= bound) {
            return Ok(true);
        }
        if self.upper[var].is_some_and(|up| up < bound) {
            return Ok(false);
        }
        self.lower[var] = Some(bound);
        if !self.rows.contains_key(&var) && self.value[var] < bound {
            self.update(var, bound)?;
        }
        Ok(true)
    }

    /// Sets nonbasic `var` to `to`, moving the basic variables with it.
    fn update(&mut self, var: usize, to: Rat) -> Result<(), GaveUp> {
        let delta = to.sub(self.value[var]).ok_or(GaveUp)?;
        for (&basic, row) in &self.rows {
            if let Some(&coeff) = row.get(&var) {
                let moved = coeff.mul(delta).ok_or(GaveUp)?;
                self.value[basic] = self.value[basic].add(moved).ok_or(GaveUp)?;
            }
        }
        self.value[var] = to;
        Ok(())
    }

    /// Whether the bounds can all hold over the rationals, as `Ok(true)`.
    pub fn feasible(&mut self, max_pivots: &mut usize) -> Result<bool, GaveUp> {
        loop {
            // Bland's rule: the smallest violated basic variable.
            let violated = self.rows.keys().copied().find(|&basic| {
                let value = self.value[basic];
                self.lower[basic].is_some_and(|low| value < low)
                    || self.upper[basic].is_some_and(|up| value > up)
            });
            let Some(basic) = violated else {
                return Ok(true);
            };
            if *max_pivots == 0 {
                return Err(GaveUp);
            }
            *max_pivots -= 1;
            let value = self.value[basic];
            let below = self.lower[basic].is_some_and(|low| value < low);
            let row = &self.rows[&basic];
            // The smallest nonbasic variable that can move the basic one
            // the right way.
            let entering = row.iter().find(|(&var, &coeff)| {
                let can_rise = self.upper[var].is_none_or(|up| self.value[var] < up);
                let can_fall = self.lower[var].is_none_or(|low| self.value[var] > low);
                let positive = coeff.signum() > 0;
                if below {
                    (positive && can_rise) || (!positive && can_fall)
                } else {
                    (positive && can_fall) || (!positive && can_rise)
                }
            });
            let Some((&entering, _)) = entering else {
                return Ok(false);
            };
            let target = if below {
                self.lower[basic].expect("violated lower bound")
            } else {
                self.upper[basic].expect("violated upper bound")
            };
            self.pivot_and_update(basic, entering, target)?;
        }
    }

    fn pivot_and_update(
        &mut self,
        basic: usize,
        entering: usize,
        target: Rat,
    ) -> Result<(), GaveUp> {
        let coeff = self.rows[&basic][&entering];
        let theta = target
            .sub(self.value[basic])
            .and_then(|gap| gap.div(coeff))
            .ok_or(GaveUp)?;
        self.value[basic] = target;
        self.value[entering] = self.value[entering].add(theta).ok_or(GaveUp)?;
        for (&other, row) in self.rows.iter() {
            if other == basic {
                continue;
            }
            if let Some(&factor) = row.get(&entering) {
                let moved = factor.mul(theta).ok_or(GaveUp)?;
                self.value[other] = self.value[other].add(moved).ok_or(GaveUp)?;
            }
        }
        // Pivot: entering = (basic - sum(others)) / coeff.
        let mut row = self.rows.remove(&basic).expect("basic row");
        row.remove(&entering);
        let inverse = Rat::ONE.div(coeff).ok_or(GaveUp)?;
        let mut new_row: BTreeMap<usize, Rat> = BTreeMap::new();
        new_row.insert(basic, inverse);
        for (var, factor) in row {
            new_row.insert(var, factor.mul(inverse).ok_or(GaveUp)?.neg().ok_or(GaveUp)?);
        }
        let others: Vec<usize> = self.rows.keys().copied().collect();
        for other in others {
            let row = self.rows.get_mut(&other).expect("row");
            let Some(factor) = row.remove(&entering) else {
                continue;
            };
            for (&var, &part) in &new_row {
                add_to(row, var, factor.mul(part).ok_or(GaveUp)?)?;
            }
        }
        self.rows.insert(entering, new_row);
        Ok(())
    }

    /// Whether some integer assignment meets every bound: `Ok(false)`
    /// when none does, which is the only answer the engine relies on.
    /// `budget` counts the subproblems branch and bound may open.
    pub fn integer_feasible(
        &mut self,
        max_pivots: &mut usize,
        budget: &mut usize,
    ) -> Result<bool, GaveUp> {
        if !self.feasible(max_pivots)? {
            return Ok(false);
        }
        let fractional = (0..self.originals).find(|&var| !self.value[var].is_int());
        let Some(var) = fractional else {
            return Ok(true);
        };
        if *budget == 0 {
            return Err(GaveUp);
        }
        *budget -= 1;
        let value = self.value[var];
        let mut low = self.clone();
        if low.tighten_upper(var, Rat::int(value.floor()))?
            && low.integer_feasible(max_pivots, budget)?
        {
            return Ok(true);
        }
        let mut high = self.clone();
        Ok(
            high.tighten_lower(var, Rat::int(value.ceil().ok_or(GaveUp)?))?
                && high.integer_feasible(max_pivots, budget)?,
        )
    }
}

fn add_to(row: &mut BTreeMap<usize, Rat>, var: usize, amount: Rat) -> Result<(), GaveUp> {
    let entry = row.entry(var).or_insert(Rat::ZERO);
    *entry = entry.add(amount).ok_or(GaveUp)?;
    if entry.is_zero() {
        row.remove(&var);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Bound<'a> = (&'a [(usize, i128)], &'a str, i128);

    fn solve(constraints: &[Bound<'_>], vars: usize) -> bool {
        let mut simplex = Simplex::new(vars);
        for (terms, op, bound) in constraints {
            let ok = match *op {
                "<=" => simplex.assert_le(terms, Rat::int(*bound)).unwrap(),
                ">=" => simplex.assert_ge(terms, Rat::int(*bound)).unwrap(),
                _ => unreachable!(),
            };
            if !ok {
                return false;
            }
        }
        simplex.integer_feasible(&mut 10_000, &mut 100).unwrap()
    }

    #[test]
    fn finds_conflicts_between_forms() {
        // x + y <= 3, x >= 2, y >= 2.
        assert!(!solve(
            &[
                (&[(0, 1), (1, 1)], "<=", 3),
                (&[(0, 1)], ">=", 2),
                (&[(1, 1)], ">=", 2)
            ],
            2
        ));
        assert!(solve(
            &[
                (&[(0, 1), (1, 1)], "<=", 4),
                (&[(0, 1)], ">=", 2),
                (&[(1, 1)], ">=", 2)
            ],
            2
        ));
    }

    #[test]
    fn integers_rule_out_fractional_solutions() {
        // 2x = 1 has a rational solution but no integer one.
        assert!(!solve(&[(&[(0, 2)], "<=", 1), (&[(0, 2)], ">=", 1)], 1));
        // 2x - 2y = 1 needs branching on a form.
        assert!(!solve(
            &[
                (&[(0, 2), (1, -2)], "<=", 1),
                (&[(0, 2), (1, -2)], ">=", 1),
                (&[(0, 1)], ">=", 0),
                (&[(0, 1)], "<=", 3)
            ],
            2
        ));
    }

    #[test]
    fn chains_of_inequalities() {
        // a < b < c < a has no solution: a - b <= -1, b - c <= -1, c - a <= -1.
        assert!(!solve(
            &[
                (&[(0, 1), (1, -1)], "<=", -1),
                (&[(1, 1), (2, -1)], "<=", -1),
                (&[(2, 1), (0, -1)], "<=", -1)
            ],
            3
        ));
    }
}
