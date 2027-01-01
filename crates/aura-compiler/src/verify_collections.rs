//! Models of list operations that read or build whole lists.
//!
//! Each model states the result with defined terms, or with a fresh
//! constant and the facts that hold of it. A result no fact pins down
//! stays a made-up one: the executor reports a check that reads it as not
//! modeled.

use std::collections::{BTreeMap, BTreeSet};

use super::exec::{
    element_sort, lit, loan_roots, root_of, structural_eq, symbols, terminator_targets, Exec, Goal,
    IntTy, Obligation, State, Store, Stride, Val,
};
use super::spec::frozen_int;
use super::ObligationKind;
use crate::ast::BinaryOp;
use crate::const_eval::FrozenValue;
use crate::diag::Span;
use crate::mir::{BasicBlock, CallTarget, Instruction, MirArg, Operand, Rvalue, Terminator};
use crate::runtime_ops::{ListOp, RuntimeOp};
use crate::sema::Type;

/// The fewest and the most times something happens on a path.
pub(super) type Count = (u64, u64);

fn widen(slot: &mut Option<Count>, (low, high): Count) -> bool {
    let merged = match *slot {
        Some((a, b)) => (a.min(low), b.max(high)),
        None => (low, high),
    };
    let changed = *slot != Some(merged);
    *slot = Some(merged);
    changed
}

/// What each array of `store` holds for position `index`, in order.
fn leaf_selects(store: &Store, index: &str) -> Vec<String> {
    match store {
        Store::Leaf(array, _) => vec![format!("(select {array} {index})")],
        Store::Items(items) => items
            .iter()
            .flat_map(|item| leaf_selects(item, index))
            .collect(),
        Store::Shifted(base, start) => leaf_selects(base, &format!("(+ {index} {start})")),
        Store::Reversed(base, last) => leaf_selects(base, &format!("(- {last} {index})")),
        Store::Lists(lens, rows) => std::iter::once(lens)
            .chain(rows.as_ref().map(|(rows, _)| rows))
            .map(|array| format!("(select {array} {index})"))
            .collect(),
    }
}

/// The element a store of scalars holds at `index`, as a term.
pub(super) fn scalar_select(store: &Store, index: &str) -> Option<String> {
    scalar_sort(store)?;
    leaf_selects(store, index).into_iter().next()
}

/// The list a store of lists holds at `index`: its length, and its own
/// elements as the array the store keeps for it.
pub(super) fn row(
    lens: &str,
    rows: &Option<(String, &'static str)>,
    elem: &Type,
    index: &str,
) -> Val {
    let inner = match elem {
        Type::Named(_, args) if args.len() == 1 => args[0].clone(),
        _ => Type::Unit,
    };
    Val::List {
        len: format!("(select {lens} {index})"),
        data: rows
            .as_ref()
            .map(|(rows, sort)| Store::Leaf(format!("(select {rows} {index})"), sort)),
        elem: inner,
    }
}

/// Every array of a store of arrays of its own.
fn leaf_arrays(store: &Store) -> Vec<String> {
    match store {
        Store::Leaf(array, _) => vec![array.clone()],
        Store::Items(items) => items.iter().flat_map(leaf_arrays).collect(),
        Store::Shifted(base, _) | Store::Reversed(base, _) => leaf_arrays(base),
        Store::Lists(lens, rows) => std::iter::once(lens.clone())
            .chain(rows.iter().map(|(rows, _)| rows.clone()))
            .collect(),
    }
}

/// The first array of a store.
fn first_array(store: &Store) -> String {
    match store {
        Store::Leaf(array, _) | Store::Lists(array, _) => array.clone(),
        Store::Items(items) => items.first().map(first_array).unwrap_or_default(),
        Store::Shifted(base, _) | Store::Reversed(base, _) => first_array(base),
    }
}

/// The sort of the elements of a store of scalars.
fn scalar_sort(store: &Store) -> Option<&'static str> {
    match store {
        Store::Leaf(_, sort) => Some(sort),
        Store::Items(_) | Store::Lists(..) => None,
        Store::Shifted(base, _) | Store::Reversed(base, _) => scalar_sort(base),
    }
}

/// What the one array of a store of scalars holds for position `index`.
fn same_leaf(store: &Store, index: &str) -> String {
    leaf_selects(store, index).concat()
}

/// The array of a store of scalars, and the positions of it that hold the
/// store's positions from `low` up to `high`: its own from a low up to a
/// high. A quantifier over those reads the array at its bound variable,
/// which a solver matches more readily than at a sum.
fn leaf_range(store: &Store, low: String, high: String) -> Option<(String, String, String)> {
    match store {
        Store::Leaf(array, _) => Some((array.clone(), low, high)),
        Store::Items(_) | Store::Lists(..) => None,
        Store::Shifted(base, start) => leaf_range(
            base,
            format!("(+ {low} {start})"),
            format!("(+ {high} {start})"),
        ),
        Store::Reversed(base, last) => leaf_range(
            base,
            format!("(+ (- {last} {high}) 1)"),
            format!("(+ (- {last} {low}) 1)"),
        ),
    }
}

/// Whether the MIR text `text` names the local `root` or a place in it.
pub(super) fn names(text: &str, root: &str) -> bool {
    text.contains(&format!("\"{root}\"")) || text.contains(&format!("\"{root}."))
}

/// Whether `instruction` appends one element to the list local `root`
/// and names it nowhere else.
fn is_push(instruction: &Instruction, root: &str) -> bool {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::Push | ListOp::PushScalar(_)),
                        receiver: Some(Operand::Place(receiver)),
                        receiver_place: Some(place),
                    },
                args,
                ..
            },
        target,
    } = instruction
    else {
        return false;
    };
    receiver == root && place == root && !names(&format!("{target:?}{args:?}"), root)
}

/// A list local that each pass of a loop being run grows by at most one
/// element at its end, and nothing else in the loop changes: a
/// comprehension's result, or a list a loop appends to.
pub(super) struct Growing {
    root: String,
    /// The array of the list's elements at the loop's header.
    array: String,
    /// Its length on entry to the loop, and at the header.
    before: String,
    len: String,
    /// The pass counter's value on entry to the loop, and at the header.
    start: String,
    now: String,
    /// Whether every pass appends, rather than at most one.
    every_pass: bool,
    /// The element each append in the pass gives, and the path to it.
    pushes: Vec<(Option<String>, String)>,
}

/// The suffix of the function of the pass that stands for a constant made
/// on each pass of a loop that appends.
pub(super) const PASS_SUFFIX: &str = ".pass";

/// One pass of a loop being run, as the loop's facts about a grown list
/// see it.
pub(super) struct Pass {
    /// Constants made up to here hold their values through the loop.
    pub(super) mark: usize,
    /// Constants made from `mark` up to here stand for the loop's writes.
    pub(super) havoc: usize,
    /// Where the facts of the pass start.
    pub(super) facts: usize,
    /// The pass counter on entry to the loop, and at the header.
    pub(super) start: String,
    pub(super) counter: String,
}

/// The first S-expression of `text`: an atom, or a parenthesized term.
pub(super) fn first_term(text: &str) -> Option<&str> {
    let text = text.trim_start();
    if !text.starts_with('(') {
        let end = text
            .find(|ch: char| ch.is_whitespace() || ch == ')' || ch == '(')
            .unwrap_or(text.len());
        return (end > 0).then(|| &text[..end]);
    }
    let mut depth = 0usize;
    let mut in_string = false;
    for (index, ch) in text.char_indices() {
        if in_string {
            in_string = ch != '"';
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[..=index]);
                }
            }
            _ => {}
        }
    }
    None
}

/// The number a fresh constant's name ends in: the order it was made in.
fn made_at(name: &str) -> Option<usize> {
    name.rsplit('!').next()?.parse().ok()
}

/// The longest term a pass's element is written out to.
const MAX_PASS_TERM: usize = 20_000;

impl Growing {
    /// The pass counter's value on entry to the loop.
    pub(super) fn start(&self) -> &str {
        &self.start
    }

    /// The pass counter's value at the loop's header.
    pub(super) fn counter(&self) -> &str {
        &self.now
    }
}

impl Exec<'_> {
    /// Notes an append of `value` to the list local `place` on the path
    /// `pc`, for a loop that grows that list.
    pub(super) fn note_push(&mut self, place: &str, value: &Val, pc: &str) {
        if let Some(growing) = self
            .growing
            .iter_mut()
            .rev()
            .find(|growing| growing.root == place)
        {
            let term = super::exec::scalar_term(value).map(str::to_string);
            growing.pushes.push((term, pc.to_string()));
        }
    }

    /// `term` for the pass whose counter the term `bound` is: the pass
    /// counter replaced, and each constant made during the pass written
    /// out as what defines it, or else read through a function of the
    /// pass (noted in `made`, for its facts). `None` when it reads a
    /// constant another write of the loop stands for: then it is not a
    /// function of the pass.
    pub(super) fn pass_term(
        &self,
        term: &str,
        pass: &Pass,
        bound: &str,
        made: &mut BTreeMap<String, String>,
    ) -> Option<String> {
        let mut out = String::with_capacity(term.len());
        let mut rest = term;
        while !rest.is_empty() {
            if out.len() > MAX_PASS_TERM {
                return None;
            }
            let ch = rest.chars().next().expect("not empty");
            if ch == '"' {
                let end = rest[1..].find('"')? + 2;
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            if ch == '(' || ch == ')' || ch.is_whitespace() {
                out.push(ch);
                rest = &rest[ch.len_utf8()..];
                continue;
            }
            let end = rest
                .find(|ch: char| ch == '(' || ch == ')' || ch == '"' || ch.is_whitespace())
                .unwrap_or(rest.len());
            let symbol = &rest[..end];
            rest = &rest[end..];
            let at = made_at(symbol);
            if symbol == pass.counter {
                out.push_str(bound);
            } else if !symbol.contains('!')
                || symbol.starts_with("k!q")
                || at.is_some_and(|at| at <= pass.mark)
            {
                out.push_str(symbol);
            } else if let Some(fact) = self.definitions.get(symbol).map(|at| &self.facts[*at]) {
                let head = format!("(= {symbol} ");
                let body = fact
                    .strip_prefix(&head)
                    .or_else(|| fact.strip_prefix(&format!("(and {head}")))?;
                let defined = first_term(body)?;
                out.push_str(&self.pass_term(defined, pass, bound, made)?);
            } else if at.is_some_and(|at| at > pass.havoc) {
                let function = made
                    .entry(symbol.to_string())
                    .or_insert_with(|| format!("{symbol}{PASS_SUFFIX}"));
                out.push_str(&format!("({function} {bound})"));
            } else {
                return None;
            }
        }
        Some(out)
    }

    /// Declares the function of the pass that stands for each constant in
    /// `made`, and states for every pass what the facts of the pass said
    /// of those constants. A constant the encoding made up makes its
    /// function made up too.
    pub(super) fn pass_facts(&mut self, pass: &Pass, made: &mut BTreeMap<String, String>) {
        let mut stated: BTreeSet<String> = BTreeSet::new();
        let mut facts = Vec::new();
        // A fact can name another constant of the pass, so this repeats
        // until no new one comes in, a few times at most.
        for _ in 0..3 {
            let pending: Vec<String> = made
                .keys()
                .filter(|symbol| !stated.contains(*symbol))
                .cloned()
                .collect();
            if pending.is_empty() {
                break;
            }
            stated.extend(pending.iter().cloned());
            for index in pass.facts..self.facts.len() {
                let fact = &self.facts[index];
                if self.lazy.contains_key(&index)
                    || !symbols(fact)
                        .iter()
                        .any(|name| pending.iter().any(|p| p == name))
                {
                    continue;
                }
                let k = format!("k!q{}p{index}", pass.mark);
                if let Some(general) = self.pass_term(fact, pass, &k, made) {
                    facts.push((
                        format!(
                            "(forall (({k} Int)) (=> (and (<= {} {k}) (< {k} {})) {general}))",
                            pass.start, pass.counter
                        ),
                        made.values().cloned().collect::<Vec<_>>(),
                    ));
                }
            }
        }
        for (symbol, function) in made.iter() {
            let decl = format!("(declare-const {symbol} ");
            let Some(sort) = self
                .decls
                .iter()
                .find_map(|line| line.strip_prefix(&decl)?.strip_suffix(')'))
                .map(str::to_string)
            else {
                continue;
            };
            let declaration = format!("(declare-fun {function} (Int) {sort})");
            if !self.decls.contains(&declaration) {
                self.decls.push(declaration);
            }
            if let Some(step) = self.unmodeled.get(symbol).copied() {
                self.unmodeled.insert(function.clone(), step);
            }
        }
        for (fact, functions) in facts {
            let functions: Vec<&str> = functions.iter().map(String::as_str).collect();
            self.lazy_fact(&functions, fact);
        }
    }

    /// States what a loop that grows a list put in it, at the loop's
    /// header: the element each pass appended, written as a function of
    /// that pass's counter. Each pass appends the same function of its
    /// own counter, so the statement holds at the header as an invariant
    /// does. When every pass appends, element `before + k - start` is the
    /// one pass `k` appended; else each element is one that some earlier
    /// pass appended on its way to the append.
    pub(super) fn grown_elements(&mut self, growing: Growing, pass: Pass) {
        let Growing {
            array,
            before,
            len,
            start,
            now,
            every_pass,
            pushes,
            ..
        } = growing;
        let [(Some(value), pc)] = pushes.as_slice() else {
            return;
        };
        if now != pass.counter || start != pass.start {
            return;
        }
        let mut made = BTreeMap::new();
        let k = self.bound_name();
        let pass_range = |k: &str| format!("(and (<= {start} {k}) (< {k} {now}))");
        if every_pass {
            let Some(element) = self.pass_term(value, &pass, &k, &mut made) else {
                return;
            };
            let fact = format!(
                "(forall (({k} Int)) (=> {} (= (select {array} (+ {before} (- {k} {start}))) {element})))",
                pass_range(&k)
            );
            self.pass_facts(&pass, &mut made);
            self.unmodeled.remove(&array);
            self.lazy_fact(&[&array], fact);
            return;
        }
        // Element `j` is the one pass `pass(j)` appended. The passes that
        // appended are in order, and each pass whose path leads to the
        // append is one of them, at position `slot(k)`: so the length is
        // exactly the number of such passes.
        let (order, slot) = (
            self.fresh_fun(&["Int"], "Int", "pass"),
            self.fresh_fun(&["Int"], "Int", "slot"),
        );
        let j = self.bound_name();
        let at = format!("({order} {j})");
        let (Some(element), Some(path), Some(taken)) = (
            self.pass_term(value, &pass, &at, &mut made),
            self.pass_term(pc, &pass, &at, &mut made),
            self.pass_term(pc, &pass, &k, &mut made),
        ) else {
            return;
        };
        let slot_range = |j: &str| format!("(and (<= {before} {j}) (< {j} {len}))");
        let facts = [
            format!(
                "(forall (({j} Int)) (=> {} (and {} {path} (= (select {array} {j}) {element}))))",
                slot_range(&j),
                pass_range(&at)
            ),
            format!(
                "(forall (({j} Int)) (=> (and (<= {before} {j}) (< (+ {j} 1) {len})) (< {at} ({order} (+ {j} 1)))))"
            ),
            format!(
                "(forall (({k} Int)) (=> (and {} {taken}) (and {} (= ({order} ({slot} {k})) {k}))))",
                pass_range(&k),
                slot_range(&format!("({slot} {k})"))
            ),
        ];
        self.pass_facts(&pass, &mut made);
        // What the loop leaves in the list is now known.
        self.unmodeled.remove(&array);
        self.unmodeled.remove(&len);
        for fact in facts {
            self.lazy_fact(&[&array, &len, &order, &slot], fact);
        }
    }

    /// The result of the list operation `op` on `list`, when this module
    /// models it.
    pub(super) fn list_op(
        &mut self,
        state: &mut State,
        op: ListOp,
        list: Val,
        receiver_place: Option<&str>,
        args: &[MirArg],
    ) -> Option<Val> {
        match op {
            ListOp::Contains => {
                let Val::List { elem, .. } = &list else {
                    return None;
                };
                let hint = IntTy::of(elem);
                let item = self.operand(state, &args.first()?.value, hint);
                self.list_contains(&list, &item)
            }
            ListOp::Slice => self.list_slice(state, list, args),
            // `__permute` ends a sort through a comparator or a user `Ord`.
            ListOp::Reverse | ListOp::Sort | ListOp::SortByKeys | ListOp::Permute => {
                let Val::List { len, data, elem } = list else {
                    return None;
                };
                let data = match (op, data) {
                    (_, None) => None,
                    (ListOp::Reverse, Some(store)) => {
                        let last = self.define("Int", "last", format!("(- {len} 1)"));
                        Some(Store::Reversed(Box::new(store), last))
                    }
                    (_, Some(store)) => {
                        // `sort(reverse)` orders by the elements' own
                        // order, and a sort by keys by an order of its own.
                        let descending = match args.first() {
                            Some(arg) if op == ListOp::Sort => {
                                match self.operand(state, &arg.value, None) {
                                    Val::Bool(descending) => Some(descending),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        Some(self.sorted(&store, &len, descending))
                    }
                };
                if let Some(place) = receiver_place {
                    self.write_place(state, place, Val::List { len, data, elem });
                }
                Some(Val::Unit)
            }
            ListOp::Extend => self.list_extend(state, list, receiver_place?, args),
            _ => None,
        }
    }

    /// The value of a constant list of integers, which the program computed
    /// before it started.
    pub(super) fn frozen_list(&mut self, elem: &Type, items: &[FrozenValue]) -> Option<Val> {
        let ty = IntTy::of(elem).filter(|ty| ty.modeled())?;
        let mut data = self.fresh_store(elem, "constant");
        for (index, item) in items.iter().enumerate() {
            let value = Val::Int(lit(frozen_int(item)?), ty);
            if let Some(store) = data.take() {
                data = self.put_or_fresh(&store, elem, &index.to_string(), &value, "constant");
            }
        }
        Some(Val::List {
            len: items.len().to_string(),
            data,
            elem: elem.clone(),
        })
    }

    /// `list.extend(other)`: the list's own elements, then the ones of
    /// `other`. `list + other` and `list += other` lower to it too.
    fn list_extend(
        &mut self,
        state: &mut State,
        list: Val,
        place: &str,
        args: &[MirArg],
    ) -> Option<Val> {
        let Val::List { len, data, elem } = list else {
            return None;
        };
        let Val::List {
            len: more,
            data: added,
            ..
        } = self.operand(state, &args.first()?.value, None)
        else {
            return None;
        };
        let pc = state.pc.clone();
        let total = self.define("Int", "len", format!("(+ {len} {more})"));
        // A list longer than `int64` can count stops the program before the
        // call returns.
        self.assume(&pc, format!("(<= {total} {})", i64::MAX));
        let data = match (data, added) {
            (Some(own), Some(added)) => Some(self.joined_store(&own, &len, &added)?),
            _ => None,
        };
        let joined = Val::List {
            len: total,
            data,
            elem,
        };
        self.write_place(state, place, joined);
        Some(Val::Unit)
    }

    /// A store whose positions below `len` read `first`, and whose others
    /// read `second` from its start. `None` when the two hold their elements
    /// in different shapes.
    fn joined_store(&mut self, first: &Store, len: &str, second: &Store) -> Option<Store> {
        let joined = self.fresh_like(first, "joined");
        let i = self.bound_name();
        let new = leaf_selects(&joined, &i);
        let own = leaf_selects(first, &i);
        let added = leaf_selects(second, &format!("(- {i} {len})"));
        if new.len() != own.len() || new.len() != added.len() {
            return None;
        }
        let same = new
            .iter()
            .zip(own.iter().zip(&added))
            .map(|(new, (own, added))| format!("(= {new} (ite (< {i} {len}) {own} {added}))"))
            .collect::<Vec<_>>();
        let arrays = leaf_arrays(&joined);
        self.lazy_fact(
            &arrays.iter().map(String::as_str).collect::<Vec<_>>(),
            format!("(forall (({i} Int)) (and {}))", same.join(" ")),
        );
        Some(joined)
    }

    /// `list.pop(index)`: the element at `index`, which counts from the end
    /// when negative. The elements after it move down by one position.
    pub(super) fn pop_at(
        &mut self,
        state: &mut State,
        list: Val,
        index: &Val,
        receiver_place: Option<&str>,
    ) -> Val {
        let Val::List { len, data, elem } = &list else {
            return Val::Opaque;
        };
        let pc = state.pc.clone();
        let index = match index {
            Val::Int(index, _) => index.clone(),
            // The run stops unless the position it has is one of the list.
            _ => {
                let index = self.fresh_const("Int", "index");
                self.oblige(
                    ObligationKind::IndexInRange,
                    self.span,
                    "list index in range",
                    &pc,
                    Goal::Unsupported("this list index is not modeled yet".into()),
                );
                index
            }
        };
        let span = self.span;
        self.oblige_index(state, span, len, &index);
        self.assume(
            &pc,
            format!("(and (<= (- {len}) {index}) (< {index} {len}))"),
        );
        let at = self.normalize_index(len, &index);
        let value = self.element(&list, &at, "popped");
        if let Some(place) = receiver_place {
            let data = data.as_ref().map(|store| self.closed_store(store, &at));
            let len = self.define("Int", "len", format!("(- {len} 1)"));
            let elem = elem.clone();
            self.write_place(state, place, Val::List { len, data, elem });
        }
        value
    }

    /// The store of a list whose store was `store` once the element at
    /// `at` is taken out.
    fn closed_store(&mut self, store: &Store, at: &str) -> Store {
        if at == "0" {
            return Store::Shifted(Box::new(store.clone()), "1".to_string());
        }
        let rest = self.fresh_like(store, "rest");
        let i = self.bound_name();
        let from = format!("(ite (< {i} {at}) {i} (+ {i} 1))");
        let same = leaf_selects(&rest, &i)
            .iter()
            .zip(leaf_selects(store, &from))
            .map(|(new, old)| format!("(= {new} {old})"))
            .collect::<Vec<_>>();
        let arrays = leaf_arrays(&rest);
        self.lazy_fact(
            &arrays.iter().map(String::as_str).collect::<Vec<_>>(),
            format!("(forall (({i} Int)) (and {}))", same.join(" ")),
        );
        rest
    }

    /// `list[start:end]`: a new list of the elements from `start` up to
    /// `end`. A bound counts from the end when negative, and a missing one
    /// is that end of the list. The program stops unless the bounds are in
    /// order and inside the list.
    fn list_slice(&mut self, state: &mut State, list: Val, args: &[MirArg]) -> Option<Val> {
        let Val::List { len, data, elem } = list else {
            return None;
        };
        let low = self.slice_bound(state, &len, args, 0, "0")?;
        let high = self.slice_bound(state, &len, args, 2, &len)?;
        let in_range = format!("(and (<= 0 {low}) (<= {low} {high}) (<= {high} {len}))");
        let span = match (
            args.get(4).map(|arg| &arg.value),
            args.get(5).map(|arg| &arg.value),
        ) {
            (Some(Operand::Int(line)), Some(Operand::Int(column))) => Span {
                line: *line as usize,
                column: *column as usize,
            },
            _ => self.span,
        };
        let pc = state.pc.clone();
        self.oblige(
            ObligationKind::IndexInRange,
            span,
            "slice bounds in order and inside the list",
            &pc,
            Goal::Holds(in_range.clone()),
        );
        self.assume(&pc, in_range);
        // A slice from the start holds the list's own first elements.
        if low == "0" {
            return Some(Val::List {
                len: high,
                data,
                elem,
            });
        }
        let data = data.map(|store| Store::Shifted(Box::new(store), low.clone()));
        let len = self.define("Int", "len", format!("(- {high} {low})"));
        Some(Val::List { len, data, elem })
    }

    /// The position a slice bound names: argument `first` when the flag
    /// after it says the bound was written, else `missing`.
    fn slice_bound(
        &mut self,
        state: &mut State,
        len: &str,
        args: &[MirArg],
        first: usize,
        missing: &str,
    ) -> Option<String> {
        let Val::Int(bound, _) = self.operand(state, &args.get(first)?.value, Some(IntTy::INT64))
        else {
            return None;
        };
        let Val::Bool(written) = self.operand(state, &args.get(first + 1)?.value, None) else {
            return None;
        };
        match written.as_str() {
            "false" => Some(missing.to_string()),
            "true" => Some(self.normalize_index(len, &bound)),
            _ => None,
        }
    }

    /// A store of arrays of its own that holds what `store` holds, for a
    /// store that reads another one's arrays at other positions.
    pub(super) fn copied_store(&mut self, store: &Store) -> Store {
        let copy = self.fresh_like(store, "copy");
        let i = self.bound_name();
        let same = leaf_selects(&copy, &i)
            .iter()
            .zip(leaf_selects(store, &i))
            .map(|(new, old)| format!("(= {new} {old})"))
            .collect::<Vec<_>>();
        let arrays = leaf_arrays(&copy);
        self.lazy_fact(
            &arrays.iter().map(String::as_str).collect::<Vec<_>>(),
            format!("(forall (({i} Int)) (and {}))", same.join(" ")),
        );
        copy
    }

    /// The store of a stepped slice of a list whose store is `store`:
    /// position `j` reads position `origin + step * j` of it.
    pub(super) fn strided_store(&mut self, store: &Store, stride: &Stride) -> Store {
        let Stride { origin, step, .. } = stride;
        match step.as_str() {
            "1" => return Store::Shifted(Box::new(store.clone()), origin.clone()),
            "(- 1)" => return Store::Reversed(Box::new(store.clone()), origin.clone()),
            _ => {}
        }
        let copy = self.fresh_like(store, "strided");
        let j = self.bound_name();
        let from = format!("(+ {origin} (* {step} {j}))");
        let same = leaf_selects(&copy, &j)
            .iter()
            .zip(leaf_selects(store, &from))
            .map(|(new, old)| format!("(= {new} {old})"))
            .collect::<Vec<_>>();
        let arrays = leaf_arrays(&copy);
        self.lazy_fact(
            &arrays.iter().map(String::as_str).collect::<Vec<_>>(),
            format!("(forall (({j} Int)) (and {}))", same.join(" ")),
        );
        copy
    }

    /// The text of a stepped slice of `text`: as many characters as the
    /// slice reads, each the one of `text` at its position.
    pub(super) fn strided_text(&mut self, text: &str, stride: &Stride) -> String {
        let Stride {
            origin,
            step,
            count,
        } = stride;
        if step == "1" {
            return format!("(str.substr {text} {origin} {count})");
        }
        let sliced = self.fresh_const("String", "strided");
        let j = self.bound_name();
        self.fact(format!("(= (str.len {sliced}) {count})"));
        self.lazy_fact(
            &[&sliced],
            format!(
                "(forall (({j} Int)) (=> (and (<= 0 {j}) (< {j} {count})) (= (str.at {sliced} {j}) (str.at {text} (+ {origin} (* {step} {j}))))))"
            ),
        );
        sliced
    }

    /// A store of the shape of `store`, with a fresh array for each of
    /// its arrays.
    fn fresh_like(&mut self, store: &Store, hint: &str) -> Store {
        match store {
            Store::Leaf(_, sort) => {
                Store::Leaf(self.fresh_const(&format!("(Array Int {sort})"), hint), sort)
            }
            Store::Items(items) => Store::Items(
                items
                    .iter()
                    .map(|item| self.fresh_like(item, hint))
                    .collect(),
            ),
            Store::Shifted(base, _) | Store::Reversed(base, _) => self.fresh_like(base, hint),
            Store::Lists(_, rows) => {
                let lens = self.fresh_const("(Array Int Int)", hint);
                let rows = rows
                    .as_ref()
                    .map(|(_, sort)| (self.fresh_rows(sort, hint), *sort));
                Store::Lists(lens, rows)
            }
        }
    }

    // ----- Facts asked only where they matter --------------------------------

    /// States `fact`, which says what the fresh constants `made` hold and
    /// nothing else: whatever the rest holds, some value of them makes it
    /// true. A quantified fact in every query makes the solver give up
    /// where it would find a counterexample, so this one is left out of a
    /// check that cannot reach `made`.
    pub(super) fn lazy_fact(&mut self, made: &[&str], fact: String) {
        let made = made.iter().map(|name| name.to_string()).collect();
        self.lazy.insert(self.facts.len(), made);
        self.facts.push(fact);
    }

    /// The lazy facts at positions `lazy`, as assertions.
    pub(super) fn lazy_asserts(&self, lazy: &[usize]) -> String {
        let mut text = String::new();
        for index in lazy {
            text.push_str(&format!("(assert {})\n", self.facts[*index]));
        }
        text
    }

    /// The lazy facts before fact `before` that define a constant.
    pub(super) fn lazy_definitions(&self, before: usize) -> Vec<usize> {
        self.lazy
            .range(..before)
            .filter(|(at, made)| {
                made.iter()
                    .any(|name| self.definitions.get(name) == Some(*at))
            })
            .map(|(at, _)| *at)
            .collect()
    }

    /// Whether what defines each constant of `terms`, and each constant
    /// those definitions read, is in a query with the lazy facts `given`.
    pub(super) fn defined_with(&self, terms: &[&str], given: &[usize]) -> bool {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut queue: Vec<&str> = terms.iter().flat_map(|term| symbols(term)).collect();
        while let Some(name) = queue.pop() {
            if !seen.insert(name) {
                continue;
            }
            let Some(at) = self.definitions.get(name) else {
                continue;
            };
            if self.lazy.contains_key(at) && !given.contains(at) {
                return false;
            }
            queue.extend(symbols(&self.facts[*at]));
        }
        true
    }

    /// The lazy facts whose constants the goal or the path of
    /// `obligation` reach through the facts known at the check.
    pub(super) fn lazy_reached(&self, obligation: &Obligation) -> Vec<usize> {
        let mut found = Vec::new();
        let Goal::Holds(goal) = &obligation.goal else {
            return found;
        };
        if self.lazy.range(..obligation.facts).next().is_none() && obligation.late.is_empty() {
            return found;
        }
        let mut index = self.fact_index.borrow_mut();
        index.extend(&self.facts, &self.lazy);
        // The facts known at the check, then the lazy facts a loop stated
        // after its pass ran that hold at the check too (see `late`).
        let late: BTreeSet<usize> = obligation.late.iter().copied().collect();
        let visible = |at: usize| at < obligation.facts || late.contains(&at);
        let guard = obligation.guard.as_deref().unwrap_or("");
        let mut reached: BTreeSet<String> = BTreeSet::new();
        let mut queue: Vec<String> = Vec::new();
        for name in symbols(goal)
            .into_iter()
            .chain(symbols(&obligation.pc))
            .chain(symbols(guard))
        {
            if reached.insert(name.to_string()) {
                queue.push(name.to_string());
            }
        }
        let mut used: BTreeSet<usize> = BTreeSet::new();
        while let Some(name) = queue.pop() {
            for &at in index.reading(&name) {
                if !visible(at) || !used.insert(at) {
                    continue;
                }
                if self.lazy.contains_key(&at) {
                    found.push(at);
                }
                for other in &index.symbols[at] {
                    if reached.insert(other.clone()) {
                        queue.push(other.clone());
                    }
                }
            }
        }
        found.sort_unstable();
        found
    }

    // ----- Lists of lists ---------------------------------------------------

    fn fresh_rows(&mut self, sort: &str, hint: &str) -> String {
        self.fresh_const(&format!("(Array Int (Array Int {sort}))"), hint)
    }

    /// A fresh store for elements of type `elem` when they are lists: the
    /// length of each, and its elements when they are scalars.
    pub(super) fn fresh_lists_store(&mut self, elem: &Type, hint: &str) -> Option<Store> {
        let Type::Named(name, args) = elem else {
            return None;
        };
        if name != "list" || args.len() != 1 {
            return None;
        }
        let lens = self.fresh_const("(Array Int Int)", &format!("{hint}_lens"));
        let rows = element_sort(&args[0]).map(|sort| (self.fresh_rows(sort, hint), sort));
        Some(Store::Lists(lens, rows))
    }

    /// A list read from a store of lists, with its length named: no list
    /// is longer than `int64` can count.
    pub(super) fn named_row(&mut self, row: Val, hint: &str) -> Val {
        let Val::List { len, data, elem } = row else {
            return row;
        };
        let len = self.define("Int", &format!("{hint}_len"), len);
        self.fact(format!("(and (<= 0 {len}) (<= {len} {}))", i64::MAX));
        Val::List { len, data, elem }
    }

    /// The store of lists `store` with the list `value` at `index`.
    pub(super) fn put_row(&mut self, store: &Store, index: &str, value: &Val) -> Option<Store> {
        let (Store::Lists(lens, rows), Val::List { len, data, .. }) = (store, value) else {
            return None;
        };
        let lens = self.define(
            "(Array Int Int)",
            "lens",
            format!("(store {lens} {index} {len})"),
        );
        let rows = rows.as_ref().map(|(rows, sort)| {
            // The elements of the list, as one array. A list whose
            // elements the encoding lost has some array of them.
            let plain = match data {
                Some(data @ (Store::Shifted(..) | Store::Reversed(..))) => {
                    Some(self.copied_store(data))
                }
                other => other.clone(),
            };
            let own = match plain {
                Some(Store::Leaf(array, _)) => array,
                _ => self.fresh_const(&format!("(Array Int {sort})"), "row"),
            };
            let rows = self.define(
                &format!("(Array Int (Array Int {sort}))"),
                "rows",
                format!("(store {rows} {index} {own})"),
            );
            (rows, *sort)
        });
        Some(Store::Lists(lens, rows))
    }

    /// The store `data` of a list of `len` elements with those at `i` and
    /// `j` in each other's place, when the encoding models each part of
    /// them.
    pub(super) fn swapped(
        &mut self,
        len: &str,
        data: Option<&Store>,
        elem: &Type,
        (i, j): (&str, &str),
    ) -> Option<Store> {
        let data = data?;
        let (i, j) = (self.normalize_index(len, i), self.normalize_index(len, j));
        let list = Val::List {
            len: len.to_string(),
            data: Some(data.clone()),
            elem: elem.clone(),
        };
        let first = self.element(&list, &i, "first");
        let second = self.element(&list, &j, "second");
        let data = self.store_put(data, &i, &second)?;
        self.store_put(&data, &j, &first)
    }

    /// The store of lists each of `stores` is on the path its condition
    /// in `pcs` describes.
    pub(super) fn merge_rows(
        &mut self,
        pcs: &[String],
        stores: &[&Store],
        hint: &str,
    ) -> Option<Store> {
        let mut all_lens = Vec::new();
        let mut all_rows = Vec::new();
        for store in stores {
            let Store::Lists(lens, rows) = store else {
                return None;
            };
            all_lens.push(lens.as_str());
            all_rows.extend(rows.as_ref());
        }
        let lens = self.merge_terms("(Array Int Int)", pcs, &all_lens, &format!("{hint}_lens"));
        let rows = match all_rows.first() {
            Some((_, sort)) if all_rows.len() == stores.len() => {
                let terms: Vec<&str> = all_rows.iter().map(|(rows, _)| rows.as_str()).collect();
                let sort_text = format!("(Array Int (Array Int {sort}))");
                Some((self.merge_terms(&sort_text, pcs, &terms, hint), *sort))
            }
            _ => None,
        };
        Some(Store::Lists(lens, rows))
    }

    /// The store of a list of `len` elements after a sort: the elements of
    /// `store` in another order. For integer elements sorted by their own
    /// order, descending when `descending` holds, that leaves one result.
    /// Any other order is the sort's own, which the encoding does not
    /// model, so the result stays a made-up one that holds the same
    /// elements.
    fn sorted(&mut self, store: &Store, len: &str, descending: Option<String>) -> Store {
        let ordered = match (scalar_sort(store), descending) {
            (Some("Int"), Some(descending)) => Some(descending),
            _ => None,
        };
        let result = match &ordered {
            Some(_) => self.fresh_like(store, "sorted"),
            None => self.unmodeled("the order of the elements after a sort", |exec| {
                exec.fresh_like(store, "sorted")
            }),
        };
        // The arrays the list reads, and the positions of them it holds:
        // the facts read those arrays at a position itself, which a
        // solver matches more readily than at a sum. Any other store is
        // read where it is: a quantified copy of it, over every position,
        // makes the solver give up on checks that never read the result.
        let (source, low, high) = match leaf_range(store, "0".to_string(), len.to_string()) {
            Some((array, low, high)) => {
                let sort = scalar_sort(store).expect("a store with one array is of scalars");
                (Store::Leaf(array, sort), low, high)
            }
            None => (store.clone(), "0".to_string(), len.to_string()),
        };
        // Position `i` of the result holds the element that was at
        // `from(i)`, and the element that was at `j` is now at `to(j)`.
        // The two are functions and not arrays: the solver finds a
        // counterexample to a wrong claim far sooner that way.
        let (i, j) = (self.bound_name(), self.bound_name());
        let (from, to) = (i.replace("k!q", "from!"), j.replace("k!q", "to!"));
        for function in [&from, &to] {
            self.decls
                .push(format!("(declare-fun {function} (Int) Int)"));
        }
        let in_result = |k: &str| format!("(and (<= 0 {k}) (< {k} {len}))");
        let in_source = |k: &str| format!("(and (<= {low} {k}) (< {k} {high}))");
        let same = |new: &str, old: &str| {
            leaf_selects(&result, new)
                .iter()
                .zip(leaf_selects(&source, old))
                .map(|(new, old)| format!("(= {new} {old})"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let moved = |i: &str| {
            let origin = format!("({from} {i})");
            format!(
                "(and {} (= ({to} {origin}) {i}) {})",
                in_source(&origin),
                same(i, &origin)
            )
        };
        let kept = |j: &str| {
            let target = format!("({to} {j})");
            format!(
                "(and {} (= ({from} {target}) {j}) {})",
                in_result(&target),
                same(&target, j)
            )
        };
        let in_order = |i: &str, j: &str| {
            let Some(descending) = &ordered else {
                return "true".to_string();
            };
            let (first, second) = (same_leaf(&result, i), same_leaf(&result, j));
            format!("(ite {descending} (>= {first} {second}) (<= {first} {second}))")
        };
        // A short list of a known length has each fact once for each
        // position: the solver then decides every question about it.
        let mut facts = Vec::new();
        match len.parse::<u8>() {
            Ok(count) if count <= 16 => {
                for position in 0..count {
                    let (here, next) = (position.to_string(), (position + 1).to_string());
                    facts.push(moved(&here));
                    facts.push(kept(&format!("(+ {low} {here})")));
                    if position + 1 < count {
                        facts.push(in_order(&here, &next));
                    }
                }
            }
            _ => {
                facts.push(format!(
                    "(forall (({i} Int)) (=> {} {}))",
                    in_result(&i),
                    moved(&i)
                ));
                facts.push(format!(
                    "(forall (({j} Int)) (=> {} {}))",
                    in_source(&j),
                    kept(&j)
                ));
                if ordered.is_some() {
                    facts.push(format!(
                        "(forall (({i} Int) ({j} Int)) (=> (and (<= 0 {i}) (<= {i} {j}) (< {j} {len})) {}))",
                        in_order(&i, &j)
                    ));
                }
            }
        }
        // The facts are one, about the result: a check that reads only
        // the list that was sorted does not depend on them.
        let first = first_array(&result);
        self.definitions.insert(first.clone(), self.facts.len());
        let fact = format!(
            "(and (= (select {first} 0) (select {first} 0)) {})",
            facts.join(" ")
        );
        // Some result and order satisfy them whatever the list holds, so
        // they go only to the checks that read the result: every sort of a
        // short list in each query makes a counterexample slow to find.
        let mut made = leaf_arrays(&result);
        made.extend([from, to]);
        self.lazy_fact(&made.iter().map(String::as_str).collect::<Vec<_>>(), fact);
        result
    }

    /// `item in list`: some position of the list holds `item`, as a
    /// contract states membership. When it holds, a position is named
    /// that holds the item; when it does not, no position does. Floats
    /// are left out: `nan` is not equal to itself.
    fn list_contains(&mut self, list: &Val, item: &Val) -> Option<Val> {
        let Val::List {
            len,
            data: Some(data),
            elem,
        } = list
        else {
            return None;
        };
        if !matches!(item, Val::Int(..) | Val::Bool(_) | Val::Str(_)) {
            return None;
        }
        let holds = |exec: &Self, position: &str| {
            structural_eq(item, &exec.store_select(data, elem, position))
        };
        // A short list of a known length holds the item at one of its
        // positions: no quantifier is needed.
        if let Some(count) = len.parse::<u8>().ok().filter(|count| *count <= 16) {
            let mut held = "false".to_string();
            for position in (0..count).rev() {
                held = format!("(or {} {held})", holds(self, &position.to_string())?);
            }
            return Some(Val::Bool(self.define("Bool", "contains", held)));
        }
        holds(self, "0")?;
        let held = self.fresh_const("Bool", "contains");
        let (at, k) = (self.fresh_const("Int", "at"), self.bound_name());
        let (found, other) = (holds(self, &at)?, holds(self, &k)?);
        let inside = |k: &str| format!("(and (<= 0 {k}) (< {k} {len}))");
        self.lazy_fact(
            &[&held, &at],
            format!(
                "(and (=> {held} (and {} {found})) (=> (not {held}) (forall (({k} Int)) (=> {} (not {other})))))",
                inside(&at),
                inside(&k)
            ),
        );
        Some(Val::Bool(held))
    }

    // ----- Loops the compiler can describe ----------------------------------

    /// What holds each time the loop `(body, header)` reaches its header,
    /// for the shapes read here from its MIR. `entry` is the state that
    /// enters the loop and `havoc` the state of any later arrival, whose
    /// values this replaces or states facts about.
    ///
    /// A list the loop only appends to, a fixed number of times for each
    /// step of a counter, has a length that follows the counter. A local
    /// that keeps the least or the greatest element of a list read so far
    /// is a bound of those elements and one of them.
    pub(super) fn loop_facts(
        &mut self,
        (body, header): (&BTreeSet<usize>, usize),
        bounds: &BTreeMap<String, Operand>,
        writes: &BTreeSet<String>,
        entry: &State,
        havoc: &mut State,
    ) {
        for counter in bounds.keys() {
            let (Some(Val::Int(start, _)), Some(Val::Int(now, _))) =
                (entry.env.get(counter), havoc.env.get(counter))
            else {
                continue;
            };
            let (start, now) = (start.clone(), now.clone());
            let steps = |block: &BasicBlock| {
                let step = |instruction: &&Instruction| matches!(instruction, Instruction::Assign { target, .. } if target == counter);
                block.instructions.iter().filter(step).count() as u64
            };
            // Each pass through the loop steps the counter once.
            if self.per_pass(body, header, &steps).1 != Some((1, 1)) {
                continue;
            }
            for root in writes {
                self.grown_list(body, header, root, (&start, &now), entry, havoc);
            }
            self.reduction(body, header, writes, (counter, &start, &now), entry, havoc);
            for root in writes {
                self.watch_total(body, header, root, (&start, &now), entry, havoc);
            }
        }
    }

    /// Whether something other than an instruction that names the local
    /// `root` may write it: a closure that captures it, or a view of it.
    pub(super) fn shared(&self, root: &str) -> bool {
        self.captured.contains(root)
            || loan_roots(&self.function.blocks)
                .values()
                .any(|viewed| viewed.contains(root))
    }

    /// How many times a path from the loop's header runs what `weight`
    /// counts in each block: on the way to each block of the loop, and on
    /// the way back to the header. Nothing for the way back when a path
    /// can count without end, inside a loop of its own.
    pub(super) fn per_pass(
        &self,
        body: &BTreeSet<usize>,
        header: usize,
        weight: &dyn Fn(&BasicBlock) -> u64,
    ) -> (BTreeMap<usize, Count>, Option<Count>) {
        let blocks = &self.function.blocks;
        let mut reach: BTreeMap<usize, Option<Count>> = BTreeMap::from([(header, Some((0, 0)))]);
        for _ in 0..=body.len() {
            let mut back = None;
            let mut changed = false;
            for (block, count) in reach.clone() {
                let (low, high) = count.expect("a reached block has a count");
                let added = weight(&blocks[block]);
                for label in terminator_targets(&blocks[block].terminator) {
                    let target = self.labels[label];
                    if target == header {
                        widen(&mut back, (low + added, high + added));
                    } else if body.contains(&target) {
                        changed |= widen(
                            reach.entry(target).or_default(),
                            (low + added, high + added),
                        );
                    }
                }
            }
            if !changed {
                let reach = reach
                    .into_iter()
                    .filter_map(|(block, count)| count.map(|count| (block, count)))
                    .collect();
                return (reach, back);
            }
        }
        (BTreeMap::new(), None)
    }

    /// States the length of the list local `root` at the loop's header,
    /// when every write of it in the loop is an append: its length on
    /// entry plus the appends of each pass, for the passes the counter has
    /// counted from `start` to `now`.
    fn grown_list(
        &mut self,
        body: &BTreeSet<usize>,
        header: usize,
        root: &str,
        (start, now): (&str, &str),
        entry: &State,
        havoc: &mut State,
    ) {
        let blocks = &self.function.blocks;
        let (Some(Val::List { len: before, .. }), Some(Val::List { len, data, elem })) =
            (entry.env.get(root), havoc.env.get(root))
        else {
            return;
        };
        // The loop names the list only where it appends to it, and no
        // closure can change it. A block that ends the function never
        // comes back to the header.
        let only_pushes = body.iter().all(|&block| {
            let block = &blocks[block];
            terminator_targets(&block.terminator).is_empty()
                || block.instructions.iter().all(|instruction| {
                    is_push(instruction, root) || !names(&format!("{instruction:?}"), root)
                }) && !names(&format!("{:?}", block.terminator), root)
        });
        if !only_pushes || self.shared(root) {
            return;
        }
        let pushes = |block: &BasicBlock| {
            let push = |instruction: &&Instruction| is_push(instruction, root);
            block.instructions.iter().filter(push).count() as u64
        };
        let Some((least, most)) = self.per_pass(body, header, &pushes).1 else {
            return;
        };
        let after = |count: u64| format!("(+ {before} (* {count} (- {now} {start})))");
        if most == 1 && !self.growing.iter().any(|growing| growing.root == root) {
            if let Some(Store::Leaf(array, _)) = data {
                self.growing.push(Growing {
                    root: root.to_string(),
                    array: array.clone(),
                    before: before.clone(),
                    start: start.to_string(),
                    now: now.to_string(),
                    len: len.clone(),
                    every_pass: least == 1,
                    pushes: Vec::new(),
                });
            }
        }
        if least == most {
            // The length is known: it is no longer a made-up one.
            let len = self.define("Int", "len", after(least));
            // No list is longer than `int64` can count.
            let pc = havoc.pc.clone();
            self.assume(&pc, format!("(and (<= 0 {len}) (<= {len} {}))", i64::MAX));
            if let Some(growing) = self.growing.iter_mut().find(|growing| growing.root == root) {
                growing.len = len.clone();
            }
            let value = Val::List {
                len,
                data: data.clone(),
                elem: elem.clone(),
            };
            havoc.env.insert(root.to_string(), value);
        } else {
            let pc = havoc.pc.clone();
            let (low, high) = (after(least), after(most));
            // The fact is about the length: a check that reads only the
            // counter does not depend on it.
            self.definitions.insert(len.clone(), self.facts.len());
            self.assume(&pc, format!("(and (>= {len} {low}) (<= {len} {high}))"));
        }
    }

    /// The loop of `min(list)` or `max(list)`: each pass reads the next
    /// element, and keeps it in `kept` when it is the first or `kept` does
    /// not compare to it as the built-in asks. `seen` says an element was
    /// read. At the header, `seen` holds once the counter has moved, and
    /// then `kept` is a bound of the elements read and one of them.
    ///
    /// Every block the shape names is matched whole, and the loop may name
    /// `kept` and `seen` nowhere else, so nothing else writes them.
    fn reduction(
        &mut self,
        body: &BTreeSet<usize>,
        header: usize,
        writes: &BTreeSet<String>,
        (counter, start, now): (&str, &str, &str),
        entry: &State,
        havoc: &mut State,
    ) {
        let blocks = &self.function.blocks;
        let label = |label: &str| self.labels[label];
        // The pass reads `list[counter]` into `element` and then steps the
        // counter, in one block.
        let fetch = body.iter().find_map(|&block| {
            let instructions = &blocks[block].instructions;
            let read = instructions.iter().position(|instruction| {
                matches!(
                    instruction,
                    Instruction::Assign {
                        value: Rvalue::Call {
                            callee: CallTarget::Runtime {
                                op: RuntimeOp::List(
                                    ListOp::IndexUnchecked | ListOp::IndexScalarUnchecked(_),
                                ),
                                receiver: Some(Operand::Place(_)),
                                ..
                            },
                            args,
                            ..
                        },
                        ..
                    } if matches!(args.first(), Some(MirArg { value: Operand::Place(index), .. }) if index == counter)
                )
            })?;
            let step = instructions.iter().position(
                |instruction| matches!(instruction, Instruction::Assign { target, .. } if target == counter),
            )?;
            let Instruction::Assign {
                target: element,
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                receiver: Some(Operand::Place(list)),
                                ..
                            },
                        ..
                    },
            } = &instructions[read]
            else {
                return None;
            };
            (read < step).then_some((block, read, element, list))
        });
        let Some((fetch_block, fetch_at, element, list)) = fetch else {
            return;
        };
        // The test of `seen`, then the first element or the comparison,
        // then the replacement.
        let shape = body.iter().find_map(|&test| {
            let Terminator::Branch {
                condition: Operand::Place(seen),
                then_label,
                else_label,
            } = &blocks[test].terminator
            else {
                return None;
            };
            let (compare, first) = (label(then_label), label(else_label));
            let [Instruction::Assign {
                target: flag,
                value: Rvalue::Use(Operand::Bool(true)),
            }] = blocks[first].instructions.as_slice()
            else {
                return None;
            };
            let Terminator::Goto(replace_label) = &blocks[first].terminator else {
                return None;
            };
            let replace = label(replace_label);
            let [Instruction::Assign {
                target: kept,
                value: Rvalue::Use(Operand::Place(taken)),
            }] = blocks[replace].instructions.as_slice()
            else {
                return None;
            };
            let [Instruction::Assign {
                target: holds,
                value:
                    Rvalue::Binary {
                        op,
                        left: Operand::Place(left),
                        right: Operand::Place(right),
                        ..
                    },
            }] = blocks[compare].instructions.as_slice()
            else {
                return None;
            };
            let Terminator::Branch {
                condition: Operand::Place(condition),
                then_label: keep_label,
                else_label: other_label,
            } = &blocks[compare].terminator
            else {
                return None;
            };
            let order = match op {
                BinaryOp::LessEq => "<=",
                BinaryOp::GreaterEq => ">=",
                _ => return None,
            };
            let matched = flag == seen
                && taken == element
                && left == kept
                && right == element
                && condition == holds
                && label(other_label) == replace
                && label(keep_label) != replace
                && ![seen, kept, holds].contains(&element)
                && seen != kept
                && ![seen, kept, element].contains(&holds);
            matched.then_some((test, compare, first, replace, seen, kept, order))
        });
        let Some((test, compare, first, replace, seen, kept, order)) = shape else {
            return;
        };
        // Only the test leads to the comparison and to the first element,
        // and only those two to the replacement.
        let mut preds: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for (index, block) in blocks.iter().enumerate() {
            for target in terminator_targets(&block.terminator) {
                preds.entry(label(target)).or_default().insert(index);
            }
        }
        let entered = |block: usize, from: &[usize]| {
            preds.get(&block) == Some(&from.iter().copied().collect())
        };
        if !entered(compare, &[test])
            || !entered(first, &[test])
            || !entered(replace, &[first, compare])
        {
            return;
        }
        // Every pass reads the element once, and tests `seen` once, after
        // the read.
        let at = |wanted: usize| {
            move |block: &BasicBlock| u64::from(std::ptr::eq(block, &blocks[wanted]))
        };
        let (before_test, fetched) = self.per_pass(body, header, &at(fetch_block));
        let tested = self.per_pass(body, header, &at(test)).1;
        if fetched != Some((1, 1))
            || tested != Some((1, 1))
            || before_test.get(&test) != Some(&(1, 1))
        {
            return;
        }
        // Nothing else in the loop names the locals of the shape, and no
        // closure can change them. The loop does not write the list.
        let allowed = |block: usize, position: Option<usize>| {
            [first, replace, compare].contains(&block)
                || (block, position) == (fetch_block, Some(fetch_at))
                || (block, position) == (test, None)
        };
        let named = |text: String| {
            [seen, kept, element]
                .iter()
                .any(|local| names(&text, local))
        };
        let stray = body.iter().any(|&index| {
            let block = &blocks[index];
            if terminator_targets(&block.terminator).is_empty() {
                return false;
            }
            let stray_instruction =
                block
                    .instructions
                    .iter()
                    .enumerate()
                    .any(|(position, instruction)| {
                        !allowed(index, Some(position)) && named(format!("{instruction:?}"))
                    });
            stray_instruction || (!allowed(index, None) && named(format!("{:?}", block.terminator)))
        });
        let list_root = root_of(list);
        if stray
            || writes.contains(list_root)
            || [seen, kept, element].iter().any(|local| self.shared(local))
        {
            return;
        }
        let listed = self.read_place(&mut entry.clone(), list);
        let (
            Val::List {
                data: Some(store), ..
            },
            Some(Val::Int(initial, int)),
            Some(Val::Bool(unseen)),
        ) = (&listed, entry.env.get(kept), entry.env.get(seen))
        else {
            return;
        };
        if start != "0" || unseen != "false" || scalar_sort(store) != Some("Int") {
            return;
        }
        let Some((array, low, high)) = leaf_range(store, start.to_string(), now.to_string()) else {
            return;
        };
        let (initial, int) = (initial.clone(), *int);
        let moved = format!("(> {now} {start})");
        let bound = self.fresh_const("Int", kept);
        self.fact(int.contains(&bound));
        let (k, witness) = (self.bound_name(), self.fresh_const("Int", "at"));
        self.fact(format!("(=> (not {moved}) (= {bound} {initial}))"));
        let inside = |k: &str| format!("(and (<= {low} {k}) (< {k} {high}))");
        self.lazy_fact(
            &[&bound, &witness],
            format!(
                "(=> {moved} (and (forall (({k} Int)) (=> {} ({order} {bound} (select {array} {k})))) {} (= {bound} (select {array} {witness}))))",
                inside(&k),
                inside(&witness)
            ),
        );
        havoc.env.insert(kept.clone(), Val::Int(bound, int));
        havoc.env.insert(seen.clone(), Val::Bool(moved));
    }
}

/// Which facts each constant brings in, for `Exec::lazy_reached`: a plain
/// fact by any constant it names, a lazy fact by the constants made for it.
#[derive(Default)]
pub(super) struct FactIndex {
    /// The constants each fact names.
    symbols: Vec<Vec<String>>,
    /// The facts each constant brings in.
    by_name: std::collections::HashMap<String, Vec<usize>>,
}

impl FactIndex {
    /// Indexes the facts past the ones already indexed.
    fn extend(&mut self, facts: &[String], lazy: &BTreeMap<usize, Vec<String>>) {
        for (at, fact) in facts.iter().enumerate().skip(self.symbols.len()) {
            let names: Vec<String> = symbols(fact).into_iter().map(str::to_string).collect();
            let keys: Vec<String> = match lazy.get(&at) {
                Some(made) => made.clone(),
                None => names.clone(),
            };
            for key in keys {
                self.by_name.entry(key).or_default().push(at);
            }
            self.symbols.push(names);
        }
    }

    fn reading(&self, name: &str) -> &[usize] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }
}
