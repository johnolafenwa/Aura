//! The elements of `Array[T]` values, and the shapes its members give.
//!
//! An Array is modeled as a record of its element count, its shape, and
//! its elements as a list in row-major order (see `ARRAY_RECORD`). A
//! coordinate read is the element at its row-major position, and a write
//! stores there. The constructors check their shape and give their
//! elements; `reshape`, `flatten`, `clone` and a slice of the first axis
//! keep the elements they read; and `+`, `-`, `*`, `/` combine two Arrays
//! of one shape element by element, or an Array and one number. Members
//! the encoding gives only a shape, such as `transpose`, `matmul` and the
//! elementwise math functions, have elements it does not model.

use super::exec::{
    array_parts, array_shape, conjoin, element_sort, scalar_term, Exec, FloatTy, Goal, IntTy,
    State, Store, Val, ARRAY_RECORD,
};
use super::recovery::{Shape, UNROLLED};
use super::ObligationKind;
use crate::ast::BinaryOp;
use crate::diag::Span;
use crate::runtime_ops::{ArrayOp, FunctionOp};
use crate::sema::Type;

/// The shape of an Array value.
pub(super) fn array_shape_of(value: &Val) -> Option<Shape> {
    array_parts(value).map(|(len, rank, dims)| Shape { len, rank, dims })
}

/// The elements of an Array value, as a list in row-major order.
pub(super) fn array_items(value: &Val) -> Option<&Val> {
    match value {
        Val::Record(class, fields) if class == ARRAY_RECORD => {
            fields.get(2).map(|(_, items)| items)
        }
        _ => None,
    }
}

/// The element type of an Array type.
pub(super) fn array_elem(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Named(name, args) if name == "Array" && args.len() == 1 => args.first(),
        _ => None,
    }
}

/// The product of the first `count` dimensions of `dims`.
fn product_of(dims: &str, from: usize, to: usize) -> String {
    let items: Vec<String> = (from..to)
        .map(|axis| format!("(select {dims} {axis})"))
        .collect();
    match items.as_slice() {
        [] => "1".to_string(),
        [one] => one.clone(),
        _ => format!("(* {})", items.join(" ")),
    }
}

/// The product of the first `count` dimensions of `dims`, each zero
/// counted as one.
fn nonzero_product(dims: &str, count: usize) -> String {
    let items: Vec<String> = (0..count)
        .map(|axis| {
            let dim = format!("(select {dims} {axis})");
            format!("(ite (= {dim} 0) 1 {dim})")
        })
        .collect();
    match items.as_slice() {
        [one] => one.clone(),
        _ => format!("(* {})", items.join(" ")),
    }
}

/// The SMT term of the zero of an element sort.
fn zero_of(elem: &Type) -> Option<String> {
    if let Some(float) = FloatTy::of(elem) {
        let indexes = match float {
            FloatTy::F32 => "8 24",
            FloatTy::F64 => "11 53",
        };
        return Some(format!("(_ +zero {indexes})"));
    }
    match element_sort(elem)? {
        "Int" => Some("0".to_string()),
        "Bool" => Some("false".to_string()),
        _ => None,
    }
}

impl Exec<'_> {
    /// `Array[T].zeros(shape)`, `full(shape, value)`, or
    /// `from_list(values, shape)`. Each stops the program on a shape with
    /// no axis, a negative dimension, or more elements than `int64`
    /// counts, and `from_list` on a list of another length.
    pub(super) fn made_array(
        &mut self,
        pc: &str,
        function: FunctionOp,
        values: &[Val],
        elem: Option<&Type>,
    ) -> Option<Val> {
        let from_list = function == FunctionOp::ArrayFromList;
        let shape = values.get(usize::from(from_list))?.clone();
        let elem = elem?.clone();
        let Val::List {
            len: rank,
            data: Some(Store::Leaf(dims, _)),
            ..
        } = &shape
        else {
            return None;
        };
        let at = self.bound_name();
        let mut checks = vec![
            format!("(<= 1 {rank})"),
            format!(
                "(forall (({at} Int)) (=> (and (<= 0 {at}) (< {at} {rank})) (<= 0 (select {dims} {at}))))"
            ),
        ];
        // The run time multiplies out the dimensions that are not zero and
        // stops when that product passes `int64`, even when another
        // dimension is zero. With a rank that is not a literal, that check
        // is not modeled.
        match rank.parse::<usize>().ok().filter(|rank| *rank >= 1) {
            Some(count) => checks.push(format!(
                "(<= {} {})",
                nonzero_product(dims, count),
                i64::MAX
            )),
            None => {
                let span = self.span;
                self.oblige_library(
                    span,
                    "the element count of an Array shape fits `int64`",
                    pc,
                    Goal::Unsupported(
                        "the element count of a shape with an unknown number of axes is not modeled yet"
                            .into(),
                    ),
                );
            }
        }
        let len = self.fresh_const("Int", "array_len");
        let shape_of = Shape {
            len: len.clone(),
            rank: rank.clone(),
            dims: dims.clone(),
        };
        let valid = conjoin(&checks);
        self.oblige_array(
            pc,
            "an Array shape has an axis, no negative dimension, and an element count that fits `int64`",
            Goal::Holds(valid.clone()),
        );
        self.assume(pc, format!("(=> {valid} {})", shape_of.facts()));
        self.assume(pc, valid);
        let data = match function {
            FunctionOp::ArrayFromList => {
                let Some(Val::List {
                    len: count, data, ..
                }) = values.first()
                else {
                    return None;
                };
                let same = format!("(= {count} {len})");
                self.oblige_array(
                    pc,
                    "`from_list` has one value for each element of the shape",
                    Goal::Holds(same.clone()),
                );
                self.assume(pc, same);
                data.clone()
            }
            FunctionOp::ArrayZeros => zero_of(&elem).map(|zero| {
                let sort = element_sort(&elem).expect("an Array dtype has a sort");
                Store::Leaf(format!("((as const (Array Int {sort})) {zero})"), sort)
            }),
            _ => {
                let value = values.get(1).and_then(scalar_term).map(str::to_string);
                match (value, element_sort(&elem)) {
                    (Some(value), Some(sort)) => Some(Store::Leaf(
                        format!("((as const (Array Int {sort})) {value})"),
                        sort,
                    )),
                    _ => self.fresh_store(&elem, "array"),
                }
            }
        };
        Some(self.array_value(pc, len, shape, data, &elem))
    }

    /// Proves `goal`, a check an Array member makes before it runs.
    fn oblige_array(&mut self, pc: &str, message: &str, goal: Goal) {
        let span = self.span;
        self.oblige_library(span, message, pc, goal);
    }

    /// The row-major position of the coordinates `terms` in an Array of
    /// dimensions `dims`, each counted from the end of its axis when it
    /// is negative.
    pub(super) fn array_position(terms: &[String], dims: &str) -> String {
        let mut position = String::new();
        for (axis, term) in terms.iter().enumerate() {
            let dim = format!("(select {dims} {axis})");
            let coordinate = format!("(ite (< {term} 0) (+ {term} {dim}) {term})");
            position = if axis == 0 {
                coordinate
            } else {
                format!("(+ (* {position} {dim}) {coordinate})")
            };
        }
        position
    }

    /// The element of `array` at row-major `position`.
    pub(super) fn array_read(&mut self, array: &Val, position: &str) -> Option<Val> {
        let Val::List {
            data: Some(store),
            elem,
            ..
        } = array_items(array)?
        else {
            return None;
        };
        let value = self.store_select(store, elem, position);
        Some(self.name_scalars(value, "element"))
    }

    /// `array` with `value` at row-major `position`.
    pub(super) fn array_write(&mut self, array: &Val, position: &str, value: &Val) -> Option<Val> {
        let Val::Record(class, fields) = array else {
            return None;
        };
        let Some((
            _,
            Val::List {
                len,
                data: Some(store),
                elem,
            },
        )) = fields.get(2)
        else {
            return None;
        };
        let data = self.put_or_fresh(store, elem, position, value, "array");
        let mut fields = fields.clone();
        fields[2].1 = Val::List {
            len: len.clone(),
            data,
            elem: elem.clone(),
        };
        Some(Val::Record(class.clone(), fields))
    }

    /// An Array of shape `shape` whose elements are `data`, of `elem`.
    fn shaped_array(&mut self, shape: Shape, data: Option<Store>, elem: &Type) -> Val {
        Val::Record(
            ARRAY_RECORD.to_string(),
            vec![
                ("len".to_string(), Val::Int(shape.len.clone(), IntTy::INT64)),
                ("shape".to_string(), array_shape(shape.rank, shape.dims)),
                (
                    "items".to_string(),
                    Val::List {
                        len: shape.len,
                        data,
                        elem: elem.clone(),
                    },
                ),
            ],
        )
    }

    /// Elements of `elem` that the step `what` gives and the encoding
    /// does not model.
    fn unmodeled_items(&mut self, what: String, elem: &Type) -> Option<Store> {
        self.unmodeled(what, |exec| exec.fresh_store(elem, "array"))
    }

    /// A member of an Array whose result this module gives: `clone`,
    /// `reshape`, `flatten`, a slice of the first axis, and the members
    /// that give an Array of a known shape. `None` leaves the member to
    /// the executor. `values` are the arguments.
    pub(super) fn array_member(
        &mut self,
        state: &mut State,
        op: ArrayOp,
        receiver: &Val,
        values: &[Val],
        result_type: Option<&Type>,
        span: Span,
    ) -> Option<Val> {
        let shape = array_shape_of(receiver)?;
        let Val::List { data, elem, .. } = array_items(receiver)?.clone() else {
            return None;
        };
        let pc = state.pc.clone();
        let result_elem = result_type.and_then(array_elem).cloned();
        let name = op_name(op);
        match op {
            ArrayOp::Clone => Some(receiver.clone()),
            ArrayOp::Flatten => {
                let len = shape.len.clone();
                let made = self.shape_with(&pc, "true", |made| {
                    vec![
                        format!("(= {} 1)", made.rank),
                        format!("(= {} {len})", made.dim(0)),
                    ]
                });
                Some(self.shaped_array(made, data, &elem))
            }
            ArrayOp::Reshape => {
                let made = self.reshape(&pc, &shape, values.first()?)?;
                let same = format!("(= {} {})", made.len, shape.len);
                self.assume(&pc, same);
                Some(self.shaped_array(made, data, &elem))
            }
            ArrayOp::Transpose => {
                let made = self.shape_with(&pc, "true", |made| {
                    let mut parts = vec![
                        format!("(= {} {})", made.rank, shape.rank),
                        format!("(= {} {})", made.len, shape.len),
                    ];
                    for axis in 0..UNROLLED {
                        let reversed = shape.dim(format!("(- {} 1 {axis})", shape.rank));
                        parts.push(format!(
                            "(=> (< {axis} {}) (= {} {reversed}))",
                            shape.rank,
                            made.dim(axis)
                        ));
                    }
                    parts
                });
                let data = self.unmodeled_items(format!("the elements of `{name}`"), &elem);
                Some(self.shaped_array(made, data, &elem))
            }
            ArrayOp::Matmul => {
                let other = array_shape_of(values.first()?)?;
                let made = self.matmul(&pc, &shape, &other);
                let data = self.unmodeled_items(format!("the elements of `{name}`"), &elem);
                Some(self.shaped_array(made, data, &elem))
            }
            ArrayOp::Slice => self.array_slice(&pc, &shape, data, &elem, values, span),
            ArrayOp::Dot => {
                let other = array_shape_of(values.first()?)?;
                let at = self.bound_name();
                let same = format!(
                    "(and (= {} {}) (forall (({at} Int)) (=> (and (<= 0 {at}) (< {at} {})) (= {} {}))))",
                    shape.rank,
                    other.rank,
                    shape.rank,
                    shape.dim(&at),
                    other.dim(&at)
                );
                self.oblige_array(&pc, "the Arrays of `dot` have one shape", Goal::Holds(same));
                let ty = result_type?;
                Some(self.unmodeled("the value of `dot`", |exec| exec.fresh(ty, "dot")))
            }
            ArrayOp::Unary
            | ArrayOp::UnaryInt64
            | ArrayOp::UnaryFloat64
            | ArrayOp::Map
            | ArrayOp::WrappingAdd
            | ArrayOp::WrappingSub
            | ArrayOp::WrappingMul
            | ArrayOp::SaturatingAdd
            | ArrayOp::SaturatingSub
            | ArrayOp::SaturatingMul
            | ArrayOp::Pairwise
            | ArrayOp::Compare => {
                let elem = result_elem?;
                // A member with another Array broadcasts with it; one
                // with a number keeps the receiver's shape.
                let made = match values.first().and_then(array_shape_of) {
                    Some(other) if !matches!(op, ArrayOp::Unary | ArrayOp::Map) => {
                        self.broadcast(&pc, name, &shape, &other)
                    }
                    _ => shape.clone(),
                };
                let data = self.unmodeled_items(format!("the elements of `{name}`"), &elem);
                Some(self.shaped_array(made, data, &elem))
            }
            ArrayOp::Permute => {
                let made = self.permuted(&pc, &shape, values.first()?, false)?;
                let data = self.unmodeled_items("the elements of `permute`".to_string(), &elem);
                Some(self.shaped_array(made, data, &elem))
            }
            ArrayOp::ReduceAxis | ArrayOp::MeanAxis => {
                let kind = scalar_term(values.first()?)?.to_string();
                let axis = scalar_term(values.get(1)?)?.to_string();
                let elem = result_elem?;
                let made = self.reduced_along(&pc, &shape, &kind, &axis);
                let data = self.unmodeled_items("the elements of a reduction".to_string(), &elem);
                Some(self.shaped_array(made, data, &elem))
            }
            _ => None,
        }
    }

    /// `array[start:end]` on the first axis: the rows from `start` up to
    /// `end`, each counted from the end when negative.
    fn array_slice(
        &mut self,
        pc: &str,
        shape: &Shape,
        data: Option<Store>,
        elem: &Type,
        values: &[Val],
        span: Span,
    ) -> Option<Val> {
        let rows = shape.dim(0);
        let bound = |index: usize, missing: &str| -> Option<String> {
            let term = scalar_term(values.get(index)?)?.to_string();
            match values.get(index + 1)? {
                Val::Bool(written) if written == "true" => {
                    Some(format!("(ite (< {term} 0) (+ {term} {rows}) {term})"))
                }
                Val::Bool(written) if written == "false" => Some(missing.to_string()),
                _ => None,
            }
        };
        let (low, high) = (bound(0, "0")?, bound(2, &rows)?);
        let low = self.define("Int", "from", low);
        let high = self.define("Int", "to", high);
        let in_range = format!("(and (<= 0 {low}) (<= {low} {high}) (<= {high} {rows}))");
        self.oblige(
            ObligationKind::IndexInRange,
            span,
            "slice bounds in order and inside the first axis",
            pc,
            Goal::Holds(in_range.clone()),
        );
        self.assume(pc, in_range);
        // A row holds the product of the other dimensions.
        let row = self.fresh_const("Int", "row");
        let mut row_facts = vec![format!("(<= 0 {row})")];
        for rank in 1..=UNROLLED {
            row_facts.push(format!(
                "(=> (= {} {rank}) (= {row} {}))",
                shape.rank,
                product_of(&shape.dims, 1, rank)
            ));
        }
        row_facts.push(format!("(= {} (* {rows} {row}))", shape.len));
        self.fact(conjoin(&row_facts));
        let count = self.define("Int", "rows", format!("(- {high} {low})"));
        let made = self.shape_with(pc, "true", |made| {
            let mut parts = vec![
                format!("(= {} {})", made.rank, shape.rank),
                format!("(= {} {count})", made.dim(0)),
                format!("(= {} (* {count} {row}))", made.len),
            ];
            for axis in 1..UNROLLED {
                parts.push(format!(
                    "(=> (< {axis} {}) (= {} {}))",
                    shape.rank,
                    made.dim(axis),
                    shape.dim(axis)
                ));
            }
            parts
        });
        let start = self.define("Int", "from", format!("(* {low} {row})"));
        let data = data.map(|store| Store::Shifted(Box::new(store), start));
        Some(self.shaped_array(made, data, elem))
    }

    /// `a op b` where `a` or `b` is an Array, for `+`, `-`, `*`, and `/`:
    /// two Arrays whose shapes broadcast, or an Array and a number of its
    /// dtype. Each element is the operation on the elements it combines;
    /// an integer one must be a value of the dtype, and no divisor may be
    /// zero. The elements are modeled when the shapes are the same.
    pub(super) fn array_binary(
        &mut self,
        pc: &str,
        span: Span,
        op: BinaryOp,
        (lhs, rhs): (&Val, &Val),
    ) -> Option<Val> {
        let left = array_shape_of(lhs);
        let right = array_shape_of(rhs);
        let (array, other) = match (&left, &right) {
            (Some(_), _) => (lhs, rhs),
            (None, Some(_)) => (rhs, lhs),
            _ => return None,
        };
        let Val::List { data, elem, .. } = array_items(array)?.clone() else {
            return None;
        };
        let elem_int = IntTy::of(&elem);
        let elem_float = FloatTy::of(&elem);
        let symbol = crate::sema::binary_operator_symbol(op);
        let combine = |x: &str, y: &str| -> Option<String> {
            if elem_float.is_some() {
                let name = match op {
                    BinaryOp::Add => "fp.add",
                    BinaryOp::Sub => "fp.sub",
                    BinaryOp::Mul => "fp.mul",
                    BinaryOp::Div => "fp.div",
                    _ => return None,
                };
                return Some(format!("({name} RNE {x} {y})"));
            }
            elem_int?;
            let name = match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                _ => return None,
            };
            Some(format!("({name} {x} {y})"))
        };
        let k = self.bound_name();
        let m = self.bound_name();
        let item = |store: &Option<Store>, index: &str| -> Option<String> {
            super::collections::scalar_select(store.as_ref()?, index)
        };
        let ordered = |x: String, y: String| -> (String, String) {
            if std::ptr::eq(array, lhs) {
                (x, y)
            } else {
                (y, x)
            }
        };
        let shape = array_shape_of(array)?;
        // What each element is, the shape, and the checks of the elements.
        let (made, same, pairs) = match array_shape_of(other) {
            Some(other_shape) => {
                let Val::List {
                    data: other_data, ..
                } = array_items(other)?.clone()
                else {
                    return None;
                };
                let (left_shape, right_shape) = match std::ptr::eq(array, lhs) {
                    true => (&shape, &other_shape),
                    false => (&other_shape, &shape),
                };
                let made = self.broadcast(pc, symbol, left_shape, &right_shape.clone());
                let at = self.bound_name();
                let same = format!(
                    "(and (= {} {}) (forall (({at} Int)) (=> (and (<= 0 {at}) (< {at} {})) (= {} {}))))",
                    shape.rank,
                    other_shape.rank,
                    shape.rank,
                    shape.dim(&at),
                    other_shape.dim(&at)
                );
                // Element `k` of one with element `k` of the other when
                // the shapes are the same, and any element of one with
                // any of the other when they broadcast.
                let pair = |left: &str, right: &str| -> Option<String> {
                    let (x, y) = ordered(item(&data, left)?, item(&other_data, right)?);
                    combine(&x, &y)
                };
                let divisor = item(&other_data, &m).map(|divisor| {
                    format!(
                        "(forall (({m} Int)) (=> (and (<= 0 {m}) (< {m} {})) (not (fp.isZero {divisor}))))",
                        other_shape.len
                    )
                });
                (
                    made,
                    Some(same),
                    (
                        pair(&k, &k),
                        pair(&k, &m),
                        (shape.len.clone(), other_shape.len.clone()),
                        divisor,
                    ),
                )
            }
            None => {
                let number = scalar_term(other)?.to_string();
                let pair = |left: &str| -> Option<String> {
                    let (x, y) = ordered(item(&data, left)?, number.clone());
                    combine(&x, &y)
                };
                // A number divides each element, or each element divides
                // a number.
                let divisor = if std::ptr::eq(array, lhs) {
                    Some(format!("(not (fp.isZero {number}))"))
                } else {
                    item(&data, &m).map(|divisor| {
                        format!(
                            "(forall (({m} Int)) (=> (and (<= 0 {m}) (< {m} {})) (not (fp.isZero {divisor}))))",
                            shape.len
                        )
                    })
                };
                (
                    shape.clone(),
                    None,
                    (
                        pair(&k),
                        pair(&k),
                        (shape.len.clone(), "1".to_string()),
                        divisor,
                    ),
                )
            }
        };
        let (exact, any, (len, other_len), divisor) = pairs;
        let inside = |k: &str, len: &str| format!("(and (<= 0 {k}) (< {k} {len}))");
        // The checks of each element the operation makes.
        if let Some(int) = elem_int {
            let goal = match (&exact, &any, &same) {
                (Some(exact), Some(any), Some(same)) => Goal::Holds(format!(
                    "(ite {same} (forall (({k} Int)) (=> {} {})) (forall (({k} Int) ({m} Int)) (=> (and {} {}) {})))",
                    inside(&k, &len),
                    int.contains(exact),
                    inside(&k, &len),
                    inside(&m, &other_len),
                    int.contains(any)
                )),
                (Some(exact), _, None) => Goal::Holds(format!(
                    "(forall (({k} Int)) (=> {} {}))",
                    inside(&k, &len),
                    int.contains(exact)
                )),
                _ => Goal::Unsupported("the elements of this Array are not modeled yet".into()),
            };
            self.oblige(
                ObligationKind::Overflow,
                span,
                "Array elements in range",
                pc,
                goal,
            );
        }
        if op == BinaryOp::Div {
            let goal = match (divisor, elem_float) {
                (Some(divisor), Some(_)) => Goal::Holds(divisor),
                _ => Goal::Unsupported("the divisors of this Array are not modeled yet".into()),
            };
            self.oblige(
                ObligationKind::DivisionByZero,
                span,
                "no Array divisor is zero",
                pc,
                goal,
            );
        }
        // The result's elements: modeled for one shape, else made up.
        let sort = element_sort(&elem)?;
        let made_up =
            self.unmodeled_items(format!("the elements of `{symbol}` that broadcasts"), &elem);
        let data = match (exact, same, made_up) {
            (Some(exact), same, Some(Store::Leaf(other_items, _))) => {
                let items = self.fresh_const(&format!("(Array Int {sort})"), "array");
                let same = same.unwrap_or_else(|| "true".to_string());
                self.lazy_fact(
                    &[&items],
                    format!(
                        "(forall (({k} Int)) (= (select {items} {k}) (ite {same} {exact} (select {other_items} {k}))))"
                    ),
                );
                Some(Store::Leaf(items, sort))
            }
            (_, _, made_up) => made_up,
        };
        Some(self.shaped_array(made, data, &elem))
    }
}

/// The member name of an Array runtime operation, for messages.
fn op_name(op: ArrayOp) -> &'static str {
    match op {
        ArrayOp::Transpose => "transpose",
        ArrayOp::Matmul => "matmul",
        ArrayOp::Map => "map",
        ArrayOp::Compare => "a comparison",
        ArrayOp::Pairwise => "an elementwise member",
        ArrayOp::Unary | ArrayOp::UnaryInt64 | ArrayOp::UnaryFloat64 => "an elementwise function",
        ArrayOp::WrappingAdd
        | ArrayOp::WrappingSub
        | ArrayOp::WrappingMul
        | ArrayOp::SaturatingAdd
        | ArrayOp::SaturatingSub
        | ArrayOp::SaturatingMul => "wrapping or saturating arithmetic",
        _ => "an Array member",
    }
}
