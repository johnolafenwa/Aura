//! The built-in proof engine of the Aura verifier.
//!
//! The verifier states every check as an SMT-LIB problem: declarations,
//! facts, and the negation of the goal. The engine reads the same text
//! and tries to show that it has no solution, which proves the check. It
//! decides equalities between terms by congruence closure and linear
//! integer arithmetic by the simplex method with branch and bound, and
//! case-splits on the boolean structure. Everything else (quantifiers,
//! strings, floats, bit vectors, nonlinear products) is kept as opaque
//! terms, which only weakens what it knows.
//!
//! The engine is sound and incomplete by design: it answers
//! [`Answer::Proved`] or [`Answer::Unknown`], never "fails", and the
//! verifier asks the external solver about every check the engine does
//! not prove. A fact the engine cannot read is left out, which can only
//! turn a proof into an unknown, never the other way round.

mod logic;
mod rat;
mod sexp;
mod simplex;
mod term;
mod theory;

use std::collections::{HashMap, HashSet};

use logic::{Builder, Formula, Lit};
use term::{Node, Reader, Scope, TermId, Terms};
use theory::{Limits, Verdict};

/// What the engine says about a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The facts and the negated goal cannot all hold: the check is
    /// proved.
    Proved,
    /// The engine cannot tell. The external solver decides.
    Unknown,
}

/// How much work one query may take.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// Theory checks: one per node of the case split.
    pub checks: usize,
    /// Simplex pivots across all checks.
    pub pivots: usize,
    /// Branch-and-bound subproblems across all checks.
    pub branches: usize,
    /// Terms and literals the theory checks may look at, in total: what
    /// keeps a query on a large function cheap.
    pub work: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            checks: 400,
            pivots: 20_000,
            branches: 200,
            work: 50000,
        }
    }
}

/// A fact the engine has read: its formula, and the constants it
/// mentions, which decide whether a query needs it.
struct Fact {
    formula: Option<Formula>,
    /// Definitions of the `ite`, `div` and similar terms inside it.
    sides: Vec<Formula>,
    constants: Vec<TermId>,
}

/// The facts of one function, read once and shared by all its checks.
pub struct Engine {
    terms: Terms,
    scope: Scope,
    facts: Vec<Fact>,
    /// The constants each term mentions, worked out once per term.
    constants_of: HashMap<TermId, Vec<TermId>>,
    /// Why the last query was not proved, for tracing.
    last: &'static str,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine {
            terms: Terms::new(),
            scope: Scope::default(),
            facts: Vec::new(),
            constants_of: HashMap::new(),
            last: "",
        }
    }

    /// Reads declarations: `declare-const`, `declare-fun` and
    /// `define-fun` commands. Other text is ignored.
    pub fn declare(&mut self, text: &str) {
        if let Some(commands) = sexp::parse_all(text) {
            for command in &commands {
                self.scope.declare(command);
            }
        }
    }

    /// Adds the next fact, a term the verifier asserts. `None` keeps the
    /// numbering of facts in step with the verifier's for one the engine
    /// is not to use.
    pub fn assume(&mut self, fact: Option<&str>) {
        let read = fact.and_then(|text| self.read_formula(text));
        let fact = match read {
            Some((formula, sides, constants)) => Fact {
                formula: Some(formula),
                sides,
                constants,
            },
            None => Fact {
                formula: None,
                sides: Vec::new(),
                constants: Vec::new(),
            },
        };
        self.facts.push(fact);
    }

    /// How many facts were added.
    pub fn fact_count(&self) -> usize {
        self.facts.len()
    }

    fn read_formula(&mut self, text: &str) -> Option<(Formula, Vec<Formula>, Vec<TermId>)> {
        let parsed = sexp::parse_all(text)?;
        let [sexp] = parsed.as_slice() else {
            return None;
        };
        let term = Reader::new(&mut self.terms, &self.scope).read(sexp)?;
        let constants = self.constants(term);
        let mut builder = Builder::new(&mut self.terms);
        let formula = builder.nnf(term, true)?;
        let sides = std::mem::take(&mut builder.sides);
        Some((formula, sides, constants))
    }

    /// The declared constants inside `term`.
    fn constants(&mut self, term: TermId) -> Vec<TermId> {
        if let Some(found) = self.constants_of.get(&term) {
            return found.clone();
        }
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut stack = vec![term];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.terms.node(id) {
                Node::Const(_) | Node::Opaque(_) => found.push(id),
                Node::App(_, args) => stack.extend(args.iter().copied()),
                _ => {}
            }
        }
        found.sort_unstable();
        self.constants_of.insert(term, found.clone());
        found
    }

    /// Whether the first `facts` facts, with the assertions of `query`
    /// (SMT-LIB commands: its `assert`s are read, and `push`, `pop`,
    /// `set-option` and the like are ignored), have no solution.
    pub fn prove(&mut self, facts: usize, query: &str, budget: Budget) -> Answer {
        self.last = "query unread";
        self.try_prove(facts, query, budget)
            .unwrap_or(Answer::Unknown)
    }

    /// Why the last query was not proved, in a few words, for tracing.
    pub fn last_reason(&self) -> &'static str {
        self.last
    }

    fn try_prove(&mut self, facts: usize, query: &str, budget: Budget) -> Option<Answer> {
        let commands = sexp::parse_all(query)?;
        let mut goal_parts: Vec<(Formula, Vec<Formula>, Vec<TermId>)> = Vec::new();
        for command in &commands {
            if self.scope.declare(command) {
                continue;
            }
            if command.head() == Some("assert") {
                let body = command.list()?.get(1)?;
                // An assertion of the query that cannot be read is left
                // out, like a fact.
                if let Some(read) = self.read_formula(&body.to_string()) {
                    goal_parts.push(read);
                }
            }
        }
        if goal_parts.is_empty() {
            return Some(Answer::Unknown);
        }
        // The facts that share constants with the query, directly or
        // through other such facts. The rest cannot help refute it unless
        // they contradict each other, which the solver will find.
        let mut relevant: HashSet<TermId> = goal_parts
            .iter()
            .flat_map(|(_, _, constants)| constants.iter().copied())
            .collect();
        let facts = facts.min(self.facts.len());
        let mut chosen = vec![false; facts];
        loop {
            let mut grew = false;
            for (index, fact) in self.facts[..facts].iter().enumerate() {
                if chosen[index] || fact.formula.is_none() {
                    continue;
                }
                if fact.constants.iter().any(|c| relevant.contains(c)) {
                    chosen[index] = true;
                    relevant.extend(fact.constants.iter().copied());
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let mut parts: Vec<&Formula> = Vec::new();
        for (index, fact) in self.facts[..facts].iter().enumerate() {
            if chosen[index] {
                parts.extend(fact.formula.as_ref());
                parts.extend(fact.sides.iter());
            }
        }
        for (formula, sides, _) in &goal_parts {
            parts.push(formula);
            parts.extend(sides.iter());
        }
        let mut parts: Vec<Formula> = parts.into_iter().cloned().collect();
        let unread = self.facts[..facts]
            .iter()
            .filter(|fact| fact.formula.is_none())
            .count();
        let mut search = Search {
            terms: &mut self.terms,
            checks: budget.checks,
            limits: Limits {
                pivots: budget.pivots,
                branches: budget.branches,
                work: budget.work,
            },
            instantiated: HashSet::new(),
            wanted: Vec::new(),
        };
        // Array axioms are added as the search finds reads that need
        // them, and the search starts again with them.
        let answer = loop {
            let answer = search.refute(parts.iter().collect(), Vec::new(), Vec::new());
            if !matches!(answer, Err(Stop::Instantiate)) {
                break answer;
            }
            let wanted = std::mem::take(&mut search.wanted);
            let mut builder = Builder::new(search.terms);
            for (read, array) in wanted {
                if let Some(axiom) = builder.read_axiom(read, array) {
                    parts.push(axiom);
                }
            }
            parts.append(&mut builder.sides);
        };
        self.last = match answer {
            Ok(true) => "proved",
            Ok(false) if unread > 0 => "open (some facts unread)",
            Ok(false) => "open",
            Err(_) => "out of budget",
        };
        match answer {
            Ok(true) => Some(Answer::Proved),
            _ => Some(Answer::Unknown),
        }
    }
}

/// The case split over the boolean structure.
struct Search<'a> {
    terms: &'a mut Terms,
    checks: usize,
    limits: Limits,
    /// The array axioms added so far, by read and array.
    instantiated: HashSet<(TermId, TermId)>,
    /// The axioms the search stopped to ask for.
    wanted: Vec<(TermId, TermId)>,
}

/// How many array axioms one query may add.
const MAX_INSTANCES: usize = 2_000;

/// Why the search stopped without an answer.
enum Stop {
    OutOfBudget,
    /// It needs array axioms that are not there yet.
    Instantiate,
}

impl Search<'_> {
    /// Whether `pending` and `lits` together have no solution: `Ok(true)`
    /// when every case ends in a conflict.
    fn refute<'f>(
        &mut self,
        pending: Vec<&'f Formula>,
        mut ors: Vec<&'f [Formula]>,
        mut lits: Vec<Lit>,
    ) -> Result<bool, Stop> {
        let mut stack = pending;
        let mut known: HashSet<Lit> = lits.iter().cloned().collect();
        loop {
            while let Some(formula) = stack.pop() {
                match formula {
                    Formula::True => {}
                    Formula::False => return Ok(true),
                    Formula::Lit(lit) => {
                        if let Some(negated) = lit.negated() {
                            if known.contains(&negated) {
                                return Ok(true);
                            }
                        }
                        if known.insert(lit.clone()) {
                            lits.push(lit.clone());
                        }
                    }
                    Formula::And(parts) => stack.extend(parts.iter()),
                    Formula::Or(parts) => ors.push(parts),
                }
            }
            // Drop the cases of each disjunction that a known literal
            // rules out; a disjunction left with one case is that case.
            let mut kept: Vec<&'f [Formula]> = Vec::new();
            let mut units: Vec<&'f Formula> = Vec::new();
            for parts in ors.drain(..) {
                let mut alive = Vec::new();
                let mut satisfied = false;
                for part in parts {
                    match part {
                        Formula::Lit(lit) => {
                            if known.contains(lit) {
                                satisfied = true;
                                break;
                            }
                            if lit.negated().is_some_and(|n| known.contains(&n)) {
                                continue;
                            }
                            alive.push(part);
                        }
                        Formula::False => {}
                        Formula::True => {
                            satisfied = true;
                            break;
                        }
                        _ => alive.push(part),
                    }
                }
                if satisfied {
                    continue;
                }
                match alive.len() {
                    0 => return Ok(true),
                    1 => units.push(alive[0]),
                    _ => kept.push(parts),
                }
            }
            ors = kept;
            if !units.is_empty() {
                stack.extend(units);
                continue;
            }
            break;
        }
        if self.checks == 0 {
            return Err(Stop::OutOfBudget);
        }
        self.checks -= 1;
        // Branch and bound only once no case split is left: before that
        // the check only prunes, and the rational problem does that.
        match theory::check(self.terms, &lits, &mut self.limits, ors.is_empty()) {
            Ok(Verdict::Unsat) => return Ok(true),
            Ok(Verdict::Open(reads)) => {
                for read in reads {
                    if self.instantiated.len() < MAX_INSTANCES && self.instantiated.insert(read) {
                        self.wanted.push(read);
                    }
                }
                if !self.wanted.is_empty() {
                    return Err(Stop::Instantiate);
                }
            }
            Err(_) => return Err(Stop::OutOfBudget),
        }
        // Split on the disjunction with the fewest live cases.
        let live = |parts: &[Formula]| {
            parts
                .iter()
                .filter(|part| match part {
                    Formula::Lit(lit) => !lit.negated().is_some_and(|n| known.contains(&n)),
                    Formula::False => false,
                    _ => true,
                })
                .count()
        };
        let Some(pick) = (0..ors.len()).min_by_key(|&i| live(ors[i])) else {
            return Ok(false);
        };
        let parts = ors.swap_remove(pick);
        let mut learned: Vec<Lit> = Vec::new();
        for part in parts {
            if let Formula::Lit(lit) = part {
                if lit.negated().is_some_and(|n| known.contains(&n)) {
                    continue;
                }
            }
            let mut case_lits = lits.clone();
            case_lits.extend(learned.iter().cloned());
            if !self.refute(vec![part], ors.clone(), case_lits)? {
                return Ok(false);
            }
            // Later cases may assume this one does not hold.
            if let Formula::Lit(lit) = part {
                if let Some(negated) = lit.negated() {
                    learned.push(negated);
                }
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
