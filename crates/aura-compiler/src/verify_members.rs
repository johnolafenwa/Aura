//! Shapes of the `tensor.Tensor` and `Array` members that
//! `verify_recovery.rs` and `verify_arrays.rs` leave out (ADR-0202):
//! `permute`, `slice`, `expand`, `softmax` and `log_softmax` of a tensor,
//! `permute` and the reductions along one axis of an Array, and the
//! emptiness checks of `min`, `max` and `mean`.
//!
//! Each member's run-time check is a library precondition (ADR-0239): a
//! call that does not prove it leaves the caller runtime-checked. The
//! result's shape is assumed only where the check held, so a member that
//! traps does not make the paths after it impossible.
//!
//! An object of a standard library class with invariants, such as
//! `time.DateTime`, holds them wherever code outside the library sees it:
//! its fields are private and every construction checks the invariants.

use std::collections::BTreeMap;

use super::exec::{conjoin, scalar_term, Exec, Goal, Store, Val};
use super::recovery::{Shape, UNROLLED};

/// The longest literal axis list a member is modeled for.
const LISTED_AXES: usize = 8;

/// The SMT terms of a literal `list[int64]` value, such as the axes of
/// `permute([1, 0])`. `None` when the list's length is not a literal or
/// its elements are not modeled.
fn listed(value: &Val) -> Option<Vec<String>> {
    let Val::List {
        len,
        data: Some(Store::Leaf(items, _)),
        ..
    } = value
    else {
        return None;
    };
    let count = len
        .parse::<usize>()
        .ok()
        .filter(|count| *count <= LISTED_AXES)?;
    Some(
        (0..count)
            .map(|at| format!("(select {items} {at})"))
            .collect(),
    )
}

/// `axis` counted from the end when negative.
fn normalized(axis: &str, rank: &str) -> String {
    format!("(ite (< {axis} 0) (+ {axis} {rank}) {axis})")
}

/// `axis` names an axis of a shape of rank `rank`.
fn inside_rank(axis: &str, rank: &str) -> String {
    format!("(and (<= (- {rank}) {axis}) (< {axis} {rank}))")
}

impl Exec<'_> {
    /// Assumes the invariants of `value`, a fresh object, when its class
    /// belongs to a standard library module other than the one the
    /// function is in. Code there cannot write the class's private fields,
    /// so an object it holds, such as one a loop carries, keeps them.
    pub(super) fn assume_library_invariants(&mut self, value: &Val) {
        let Val::Record(class, _) = value else {
            return;
        };
        let Some((module, clauses)) = self.cx.class_invariant(class) else {
            return;
        };
        let root = |module: &str| module.split('.').next().unwrap_or(module).to_string();
        let module = module.to_string();
        if !crate::builtin_modules::is_builtin_root_module(&root(&module))
            || root(&module) == root(&self.function.module_name)
        {
            return;
        }
        let clauses = clauses.to_vec();
        let env: BTreeMap<String, Val> = [("self".to_string(), value.clone())].into();
        for clause in &clauses {
            if let Some(fact) = self.clause_assumption_in(clause, &env, Some(&module)) {
                self.fact(fact);
            }
        }
    }

    /// A member of a tensor of shape `shape` that the shape model of
    /// `verify_recovery.rs` does not give. `None` leaves it unmodeled.
    pub(super) fn more_tensor_member(
        &mut self,
        pc: &str,
        member: &str,
        shape: &Shape,
        values: &[Val],
    ) -> Option<Shape> {
        match member {
            "permute" => self.permuted(pc, shape, values.first()?, true),
            "slice" => self.sliced(pc, shape, values),
            "expand" => self.expanded(pc, shape, values.first()?),
            "softmax" | "log_softmax" => {
                let axis = scalar_term(values.first()?)?.to_string();
                let goal = inside_rank(&axis, &shape.rank);
                let message = format!("the axis of `{member}` is inside the rank");
                let span = self.span;
                self.oblige_library(span, &message, pc, Goal::Holds(goal));
                Some(shape.clone())
            }
            _ => None,
        }
    }

    /// The check that `min`, `max` or `mean` of a tensor has an element
    /// to reduce: along `dim`, that axis is not empty; with `dim` of
    /// `None`, the tensor is not empty. `values` are the member's
    /// arguments, `dim` and `keepdim`.
    pub(super) fn oblige_reduced_elements(
        &mut self,
        pc: &str,
        member: &str,
        shape: &Shape,
        values: &[Val],
    ) {
        let whole = format!("(< 0 {})", shape.len);
        let goal = match values.first() {
            Some(Val::Union(tag, members)) => members
                .iter()
                .enumerate()
                .find_map(|(index, member)| match member {
                    Val::Int(axis, _) => Some((index, axis.clone())),
                    _ => None,
                })
                .map(|(index, axis)| {
                    let at = normalized(&axis, &shape.rank);
                    // An empty axis among others that hold no element
                    // gives an empty result, which the runtime allows;
                    // the check asks for the axis to hold one.
                    Goal::Holds(format!(
                        "(ite (= {tag} {index}) (< 0 {}) {whole})",
                        shape.dim(at)
                    ))
                })
                .unwrap_or_else(|| {
                    Goal::Unsupported(format!("the axis of `{member}` is not modeled"))
                }),
            _ => Goal::Unsupported(format!("the axis of `{member}` is not modeled")),
        };
        let message = format!("`{member}` of a tensor has an element to reduce");
        let span = self.span;
        self.oblige_library(span, &message, pc, goal);
    }

    /// `permute(axes)`: one axis of the shape for each position, each
    /// named once and counted from the end when negative. With
    /// `empty_reverses`, as for a tensor, an empty list reverses the axes.
    pub(super) fn permuted(
        &mut self,
        pc: &str,
        shape: &Shape,
        axes: &Val,
        empty_reverses: bool,
    ) -> Option<Shape> {
        let items = listed(axes)?;
        let rank = &shape.rank;
        if items.is_empty() {
            let valid = if empty_reverses {
                "true".to_string()
            } else {
                format!("(= {rank} 0)")
            };
            self.oblige_library(
                self.span,
                "`permute` names one axis for each dimension",
                pc,
                Goal::Holds(valid.clone()),
            );
            return Some(self.shape_with(pc, &valid, |made| {
                let mut parts = vec![
                    format!("(= {} {rank})", made.rank),
                    format!("(= {} {})", made.len, shape.len),
                ];
                for axis in 0..UNROLLED {
                    let reversed = shape.dim(format!("(- {rank} 1 {axis})"));
                    parts.push(format!(
                        "(=> (< {axis} {rank}) (= {} {reversed}))",
                        made.dim(axis)
                    ));
                }
                parts
            }));
        }
        let at: Vec<String> = items.iter().map(|item| normalized(item, rank)).collect();
        let mut checks = vec![format!("(= {rank} {})", items.len())];
        checks.extend(items.iter().map(|item| inside_rank(item, rank)));
        if at.len() > 1 {
            checks.push(format!("(distinct {})", at.join(" ")));
        }
        let valid = conjoin(&checks);
        self.oblige_library(
            self.span,
            "`permute` names each axis once",
            pc,
            Goal::Holds(valid.clone()),
        );
        Some(self.shape_with(pc, &valid, |made| {
            let mut parts = vec![
                format!("(= {} {rank})", made.rank),
                format!("(= {} {})", made.len, shape.len),
            ];
            for (axis, from) in at.iter().enumerate() {
                parts.push(format!("(= {} {})", made.dim(axis), shape.dim(from)));
            }
            parts
        }))
    }

    /// `slice(dim, start, stop, step)` of a tensor: the elements of axis
    /// `dim` from `start` up to `stop`, every `step`. The bounds count
    /// from the end when negative and are clamped to the axis, as a list
    /// slice's are; the step is at least 1.
    fn sliced(&mut self, pc: &str, shape: &Shape, values: &[Val]) -> Option<Shape> {
        let term = |index: usize| -> Option<String> {
            values.get(index).and_then(scalar_term).map(str::to_string)
        };
        let (axis, start, stop, step) = (term(0)?, term(1)?, term(2)?, term(3)?);
        let rank = &shape.rank;
        let valid = format!("(and {} (<= 1 {step}))", inside_rank(&axis, rank));
        self.oblige_library(
            self.span,
            "the axis of `slice` is inside the rank and its step is at least 1",
            pc,
            Goal::Holds(valid.clone()),
        );
        let at = self.define("Int", "axis", normalized(&axis, rank));
        let length = shape.dim(&at);
        let bound = |value: &str| {
            let counted = format!("(ite (< {value} 0) (+ {value} {length}) {value})");
            format!("(ite (< {counted} 0) 0 (ite (< {length} {counted}) {length} {counted}))")
        };
        let from = self.define("Int", "from", bound(&start));
        let to = self.define("Int", "to", bound(&stop));
        let taken = format!("(ite (<= {to} {from}) 0 (+ 1 (div (- {to} {from} 1) {step})))");
        Some(self.shape_with(pc, &valid, |made| {
            let mut parts = vec![format!("(= {} {rank})", made.rank)];
            for axis in 0..UNROLLED {
                parts.push(format!(
                    "(=> (< {axis} {rank}) (= {} (ite (= {axis} {at}) {taken} {})))",
                    made.dim(axis),
                    shape.dim(axis)
                ));
            }
            parts
        }))
    }

    /// `expand(dims)` of a tensor: the shape `dims`, which the tensor's
    /// shape broadcasts to. Lined up at the last axis, each of the
    /// tensor's dimensions equals the one in `dims` or is 1.
    fn expanded(&mut self, pc: &str, shape: &Shape, dims: &Val) -> Option<Shape> {
        let wanted = listed(dims)?;
        let rank = &shape.rank;
        let count = wanted.len();
        let mut checks = vec![format!("(<= {rank} {count})")];
        checks.extend(wanted.iter().map(|dim| format!("(<= 0 {dim})")));
        for (back, dim) in wanted.iter().rev().enumerate() {
            let own = shape.dim(format!("(- {rank} 1 {back})"));
            checks.push(format!(
                "(=> (< {back} {rank}) (or (= {own} {dim}) (= {own} 1)))"
            ));
        }
        let valid = conjoin(&checks);
        self.oblige_library(
            self.span,
            "the shape of the tensor broadcasts to the shape of `expand`",
            pc,
            Goal::Holds(valid.clone()),
        );
        Some(self.shape_with(pc, &valid, |made| {
            let mut parts = vec![format!("(= {} {count})", made.rank)];
            for (axis, dim) in wanted.iter().enumerate() {
                parts.push(format!("(= {} {dim})", made.dim(axis)));
            }
            parts
        }))
    }

    /// A reduction of an Array of shape `shape` along one axis, as `sum`,
    /// `min`, `max` or `mean` with an axis give it: the axis is inside the
    /// rank, and the result drops it, or has the one dimension 1 when the
    /// Array has one axis. Every reduction but a sum needs the axis to
    /// hold an element. `kind` is the reduction's code.
    pub(super) fn reduced_along(
        &mut self,
        pc: &str,
        shape: &Shape,
        kind: &str,
        axis: &str,
    ) -> Shape {
        let rank = &shape.rank;
        let at = normalized(axis, rank);
        // `sum` is 0 and `fast_sum` 4.
        let sums = format!("(or (= {kind} 0) (= {kind} 4))");
        let inside = inside_rank(axis, rank);
        self.oblige_library(
            self.span,
            "the axis of an Array reduction is inside the rank",
            pc,
            Goal::Holds(inside.clone()),
        );
        self.oblige_library(
            self.span,
            "an Array reduction other than a sum has an element on its axis",
            pc,
            Goal::Holds(format!(
                "(=> {inside} (or {sums} (< 0 {})))",
                shape.dim(&at)
            )),
        );
        self.shape_with(pc, &inside, |made| {
            let mut parts = vec![format!(
                "(= {} (ite (< 1 {rank}) (- {rank} 1) 1))",
                made.rank
            )];
            for axis in 0..UNROLLED {
                let dropped = format!(
                    "(ite (< {axis} {at}) {} {})",
                    shape.dim(axis),
                    shape.dim(axis + 1)
                );
                parts.push(format!(
                    "(=> (< {axis} {}) (= {} (ite (< 1 {rank}) {dropped} 1)))",
                    made.rank,
                    made.dim(axis)
                ));
            }
            parts
        })
    }
}
