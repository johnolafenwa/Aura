//! Resolves names and checks the types of a program.

use std::collections::HashMap;

use crate::builtins::{Arity, Builtin};
use crate::elements::{Binary, Unary};
use crate::fault::{fail, Checked, Position};
use crate::parser::parse;
use crate::syntax::{self, Argument, Item, Name, Operator};
use crate::typed::{
    Dim, Dimension, Expr, ExprKind, Function, Program, Slot, Statement, Type, Whole,
};

const LARGEST_DIM: i64 = 1_000_000;
const MOST_ELEMENTS: usize = 16_777_216;

#[derive(Clone, Copy)]
enum Global {
    Dim(Dim),
    Constant(f32),
    Function(usize),
}

enum LocalKind {
    Value { ty: Type, variable: bool },
    Loop,
}

struct Local {
    name: String,
    slot: Slot,
    kind: LocalKind,
}

/// The function that is being checked.
#[derive(Default)]
struct Scope {
    function: String,
    /// The visible names, innermost last.
    locals: Vec<Local>,
    slots: usize,
    values: Vec<(String, Type)>,
}

impl Scope {
    fn find(&self, name: &str) -> Option<&Local> {
        self.locals.iter().rev().find(|l| l.name == name)
    }

    fn define(&mut self, name: &str, kind: LocalKind) -> Slot {
        let slot = self.slots;
        self.slots += 1;
        if let LocalKind::Value { ty, .. } = &kind {
            self.values.push((name.to_string(), ty.clone()));
        }
        self.locals.push(Local {
            name: name.to_string(),
            slot,
            kind,
        });
        slot
    }
}

struct Checker {
    program: Program,
    names: HashMap<String, Global>,
}

pub fn compile(source: &str) -> Checked<Program> {
    let mut checker = Checker {
        program: Program::default(),
        names: HashMap::new(),
    };
    for item in parse(source)? {
        checker.item(item)?;
    }
    Ok(checker.program)
}

fn plural(count: usize, word: &str) -> String {
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {word}{ending}")
}

fn contains_all(all: &[Dim], part: &[Dim]) -> bool {
    part.iter().all(|d| all.contains(d))
}

/// The axes of `ty` that `dims` name, in their order.
fn axes_of(ty: &[Dim], dims: &[Dim]) -> Vec<usize> {
    dims.iter()
        .filter_map(|d| ty.iter().position(|t| t == d))
        .collect()
}

impl Checker {
    fn item(&mut self, item: Item) -> Checked<()> {
        let nothing = Scope::default();
        let (name, meaning) = match item {
            Item::Dim { name, size } => {
                let size = self
                    .whole(&size, &nothing)?
                    .evaluate(&|_| unreachable!("an item has no loops"))?;
                self.check_new(&name, &nothing)?;
                if !(1..=LARGEST_DIM).contains(&size) {
                    let message =
                        format!("dimension `{name}` must be from 1 to {LARGEST_DIM}, not {size}");
                    return fail(name.at, message);
                }
                self.program.dims.push(Dimension {
                    name: name.text.clone(),
                    size: size as usize,
                });
                (name, Global::Dim(self.program.dims.len() - 1))
            }
            Item::Const { name, value } => {
                self.check_new(&name, &nothing)?;
                self.program.constants += 1;
                (name, Global::Constant(value))
            }
            Item::Function(tree) => {
                self.check_new(&tree.name, &nothing)?;
                let name = tree.name.clone();
                let function = self.function(tree)?;
                self.program.functions.push(function);
                (name, Global::Function(self.program.functions.len() - 1))
            }
        };
        self.names.insert(name.text, meaning);
        Ok(())
    }

    /// Checks that a name can be defined here.
    fn check_new(&self, name: &Name, scope: &Scope) -> Checked<()> {
        if Builtin::find(&name.text).is_some() {
            return fail(name.at, format!("`{name}` is a built-in function"));
        }
        let known = self.names.contains_key(&name.text)
            || scope.function == name.text
            || scope.find(&name.text).is_some();
        if known {
            return fail(name.at, format!("`{name}` is already defined"));
        }
        Ok(())
    }

    fn dim(&self, name: &str, at: Position) -> Checked<Dim> {
        match self.names.get(name) {
            Some(&Global::Dim(dim)) => Ok(dim),
            _ => fail(at, format!("unknown dimension `{name}`")),
        }
    }

    /// A type as it is written in the source.
    fn written_type(&self, names: &[Name]) -> Checked<Type> {
        let mut ty = Type::new();
        for name in names {
            let dim = self.dim(&name.text, name.at)?;
            if ty.contains(&dim) {
                return fail(name.at, format!("dimension `{name}` is repeated"));
            }
            ty.push(dim);
        }
        if let Some(first) = names.first() {
            self.check_size(&ty, first.at)?;
        }
        Ok(ty)
    }

    fn check_size(&self, ty: &[Dim], at: Position) -> Checked<()> {
        if self.program.elements(ty) > MOST_ELEMENTS {
            let message = format!("a tensor has more than {MOST_ELEMENTS} elements");
            return fail(at, message);
        }
        Ok(())
    }

    fn whole(&self, whole: &syntax::Whole, scope: &Scope) -> Checked<Whole> {
        match whole {
            syntax::Whole::Number { value, .. } => Ok(Whole::Number(*value)),
            syntax::Whole::Name(name) => {
                let local = scope.find(&name.text);
                match (local, self.names.get(&name.text)) {
                    (Some(local), _) if matches!(local.kind, LocalKind::Loop) => {
                        Ok(Whole::Loop(local.slot))
                    }
                    (None, Some(&Global::Dim(dim))) => {
                        Ok(Whole::Number(self.program.size(dim) as i64))
                    }
                    (None, None) => fail(name.at, format!("unknown name `{name}`")),
                    _ => fail(name.at, format!("`{name}` is not a whole number")),
                }
            }
            syntax::Whole::Operation {
                operator,
                at,
                left,
                right,
            } => Ok(Whole::Operation {
                operator: *operator,
                at: *at,
                left: Box::new(self.whole(left, scope)?),
                right: Box::new(self.whole(right, scope)?),
            }),
        }
    }

    fn function(&self, tree: syntax::Function) -> Checked<Function> {
        let mut scope = Scope {
            function: tree.name.text.clone(),
            ..Scope::default()
        };
        for parameter in &tree.parameters {
            self.check_new(&parameter.name, &scope)?;
            let ty = self.written_type(&parameter.dims)?;
            let variable = false;
            scope.define(&parameter.name.text, LocalKind::Value { ty, variable });
        }
        let result = self.written_type(&tree.result)?;
        let body = self.block(&tree.body, &mut scope, Some(&result))?;
        if !matches!(body.last(), Some(Statement::Return(_))) {
            let message = format!("`{}` does not return a value", tree.name);
            return fail(tree.name.at, message);
        }
        Ok(Function {
            values: scope.values,
            parameters: tree.parameters.len(),
            result,
            slots: scope.slots,
            body,
            tree,
        })
    }

    /// Checks statements. `result` is the type of the function, or nothing in a loop.
    fn block(
        &self,
        body: &[syntax::Statement],
        scope: &mut Scope,
        result: Option<&Type>,
    ) -> Checked<Vec<Statement>> {
        let visible = scope.locals.len();
        let mut checked = Vec::with_capacity(body.len());
        for statement in body {
            if matches!(checked.last(), Some(Statement::Return(_))) {
                return fail(statement.at, "statement after `return`");
            }
            checked.push(self.statement(statement, scope, result)?);
        }
        scope.locals.truncate(visible);
        Ok(checked)
    }

    fn statement(
        &self,
        statement: &syntax::Statement,
        scope: &mut Scope,
        result: Option<&Type>,
    ) -> Checked<Statement> {
        match &statement.kind {
            syntax::StatementKind::Define {
                name,
                variable,
                value,
            } => {
                let value = self.expression(value, scope)?;
                self.check_new(name, scope)?;
                let kind = LocalKind::Value {
                    ty: value.ty.clone(),
                    variable: *variable,
                };
                Ok(Statement::Set(scope.define(&name.text, kind), value))
            }
            syntax::StatementKind::Assign { name, value } => {
                let (slot, ty) = match scope.find(&name.text) {
                    Some(Local {
                        slot,
                        kind: LocalKind::Value { ty, variable: true },
                        ..
                    }) => (*slot, ty),
                    None if !self.names.contains_key(&name.text) => {
                        return fail(name.at, format!("unknown name `{name}`"));
                    }
                    _ => return fail(name.at, format!("`{name}` is not a variable")),
                };
                let at = value.at;
                let value = self.expression(value, scope)?;
                if value.ty != *ty {
                    let message = format!(
                        "`{name}` has type {} and cannot hold {}",
                        self.program.show(ty),
                        self.program.show(&value.ty)
                    );
                    return fail(at, message);
                }
                Ok(Statement::Set(slot, value))
            }
            syntax::StatementKind::For {
                name,
                from,
                to,
                body,
            } => {
                let from = self.whole(from, scope)?;
                let to = self.whole(to, scope)?;
                self.check_new(name, scope)?;
                let slot = scope.define(&name.text, LocalKind::Loop);
                let body = self.block(body, scope, None)?;
                scope.locals.pop();
                Ok(Statement::For {
                    at: statement.at,
                    slot,
                    from,
                    to,
                    body,
                })
            }
            syntax::StatementKind::Return(value) => {
                let Some(result) = result else {
                    return fail(statement.at, "`return` inside a loop");
                };
                let at = value.at;
                let value = self.expression(value, scope)?;
                if value.ty != *result {
                    let message = format!(
                        "`{}` returns {} but its type is {}",
                        scope.function,
                        self.program.show(&value.ty),
                        self.program.show(result)
                    );
                    return fail(at, message);
                }
                Ok(Statement::Return(value))
            }
        }
    }

    fn expression(&self, expr: &syntax::Expr, scope: &Scope) -> Checked<Expr> {
        let at = expr.at;
        let checked = match &expr.kind {
            syntax::ExprKind::Number { value, .. } => Expr {
                ty: Type::new(),
                kind: ExprKind::Number(*value),
            },
            syntax::ExprKind::Name(name) => self.name(name, at, scope)?,
            syntax::ExprKind::Neg(value) => {
                let value = self.expression(value, scope)?;
                Expr {
                    ty: value.ty.clone(),
                    kind: ExprKind::Unary(Unary::Neg, Box::new(value)),
                }
            }
            syntax::ExprKind::Operation(operator, left, right) => {
                let left = self.expression(left, scope)?;
                let right = self.expression(right, scope)?;
                let operation = match operator {
                    Operator::Add => Binary::Add,
                    Operator::Sub => Binary::Sub,
                    Operator::Mul => Binary::Mul,
                    Operator::Div => Binary::Div,
                    Operator::Matmul => return self.matmul(at, left, right),
                };
                self.binary(at, operation, left, right)?
            }
            syntax::ExprKind::Pick {
                value,
                dim,
                position,
            } => {
                let value = self.expression(value, scope)?;
                let axis = self.axis(&value.ty, dim.at, &dim.text)?;
                let position = self.whole(position, scope)?;
                let mut ty = value.ty.clone();
                ty.remove(axis);
                Expr {
                    ty,
                    kind: ExprKind::Pick {
                        at,
                        value: Box::new(value),
                        axis,
                        position,
                    },
                }
            }
            syntax::ExprKind::Call(name, arguments) => {
                if let Some(&Global::Function(function)) = self.names.get(name) {
                    self.call(at, function, arguments, scope)?
                } else if let Some(builtin) = Builtin::find(name) {
                    self.builtin(at, name, builtin, arguments, scope)?
                } else {
                    return fail(at, format!("unknown function `{name}`"));
                }
            }
        };
        self.check_size(&checked.ty, at)?;
        Ok(checked)
    }

    fn name(&self, name: &str, at: Position, scope: &Scope) -> Checked<Expr> {
        let (ty, kind) = match (scope.find(name), self.names.get(name)) {
            (Some(local), _) => match &local.kind {
                LocalKind::Value { ty, .. } => (ty.clone(), ExprKind::Value(local.slot)),
                LocalKind::Loop => (Type::new(), ExprKind::Loop(local.slot)),
            },
            (None, Some(&Global::Constant(value))) => (Type::new(), ExprKind::Number(value)),
            (None, Some(&Global::Dim(dim))) => {
                let size = self.program.size(dim) as f32;
                (Type::new(), ExprKind::Number(size))
            }
            _ => return fail(at, format!("unknown name `{name}`")),
        };
        Ok(Expr { ty, kind })
    }

    /// The type of an operation on each element of two values.
    fn matched(&self, at: Position, left: &Expr, right: &Expr) -> Checked<Type> {
        if contains_all(&left.ty, &right.ty) {
            Ok(left.ty.clone())
        } else if contains_all(&right.ty, &left.ty) {
            Ok(right.ty.clone())
        } else {
            let message = format!(
                "{} and {} do not match",
                self.program.show(&left.ty),
                self.program.show(&right.ty)
            );
            fail(at, message)
        }
    }

    fn binary(&self, at: Position, operation: Binary, left: Expr, right: Expr) -> Checked<Expr> {
        Ok(Expr {
            ty: self.matched(at, &left, &right)?,
            kind: ExprKind::Binary(operation, Box::new(left), Box::new(right)),
        })
    }

    /// Checks that no dimension of a result is there twice.
    fn check_distinct(&self, at: Position, ty: &[Dim]) -> Checked<()> {
        for (i, dim) in ty.iter().enumerate() {
            if ty[..i].contains(dim) {
                let name = &self.program.dims[*dim].name;
                return fail(at, format!("dimension `{name}` would be repeated"));
            }
        }
        Ok(())
    }

    fn matmul(&self, at: Position, left: Expr, right: Expr) -> Checked<Expr> {
        let (a, b) = (&left.ty, &right.ty);
        let (m, n) = (a.len(), b.len());
        let shown = |ty| self.program.show(ty);
        if m < 2 || n < 2 {
            let message = format!(
                "`@` needs two dimensions on each side, not {} and {}",
                shown(a),
                shown(b)
            );
            return fail(at, message);
        }
        if a[m - 1] != b[n - 2] {
            let message = format!(
                "`@` needs the last of {} to be the second to last of {}",
                shown(a),
                shown(b)
            );
            return fail(at, message);
        }
        if n > 2 && a[..m - 2] != b[..n - 2] {
            let message = format!(
                "`@` needs the same leading dimensions in {} and {}",
                shown(a),
                shown(b)
            );
            return fail(at, message);
        }
        let mut ty = a.clone();
        ty[m - 1] = b[n - 1];
        self.check_distinct(at, &ty)?;
        self.check_size(&ty, at)?;
        Ok(Expr {
            ty,
            kind: ExprKind::Matmul(Box::new(left), Box::new(right)),
        })
    }

    /// The axis of `ty` that a dimension names.
    fn axis(&self, ty: &[Dim], at: Position, name: &str) -> Checked<usize> {
        let dim = self.dim(name, at)?;
        match ty.iter().position(|&d| d == dim) {
            Some(axis) => Ok(axis),
            None => {
                let shown = self.program.show(ty);
                fail(at, format!("{shown} has no dimension `{name}`"))
            }
        }
    }

    fn check_count(at: Position, name: &str, arity: &Arity, given: usize) -> Checked<()> {
        match *arity {
            Arity::Exactly(needed) if given != needed => fail(
                at,
                format!("`{name}` takes {}, not {given}", plural(needed, "argument")),
            ),
            Arity::AtLeastOne if given == 0 => {
                fail(at, format!("`{name}` takes at least 1 argument"))
            }
            _ => Ok(()),
        }
    }

    fn call(
        &self,
        at: Position,
        index: usize,
        arguments: &[Argument],
        scope: &Scope,
    ) -> Checked<Expr> {
        let function = &self.program.functions[index];
        let name = &function.tree.name;
        let arity = Arity::Exactly(function.parameters);
        Self::check_count(at, &name.text, &arity, arguments.len())?;
        let values = arguments
            .iter()
            .map(|argument| self.value(argument, scope))
            .collect::<Checked<Vec<Expr>>>()?;
        for (i, (value, (_, needed))) in values.iter().zip(&function.values).enumerate() {
            if value.ty != *needed {
                let message = format!(
                    "argument {} of `{name}` must be {}, not {}",
                    i + 1,
                    self.program.show(needed),
                    self.program.show(&value.ty)
                );
                return fail(arguments[i].at(), message);
            }
        }
        Ok(Expr {
            ty: function.result.clone(),
            kind: ExprKind::Call(index, values),
        })
    }

    /// An argument that is a value.
    fn value(&self, argument: &Argument, scope: &Scope) -> Checked<Expr> {
        match argument {
            Argument::Dims { at, .. } => fail(*at, "expected a value"),
            Argument::Expr(expr) => self.expression(expr, scope),
        }
    }

    /// The name of an argument that is a dimension.
    fn dim_name(argument: &Argument) -> Checked<&str> {
        match argument {
            Argument::Expr(syntax::Expr {
                kind: syntax::ExprKind::Name(name),
                ..
            }) => Ok(name),
            _ => fail(argument.at(), "expected a dimension"),
        }
    }

    fn dim_argument(&self, argument: &Argument) -> Checked<Dim> {
        self.dim(Self::dim_name(argument)?, argument.at())
    }

    fn whole_argument(argument: &Argument) -> Checked<usize> {
        match argument {
            Argument::Expr(syntax::Expr {
                kind:
                    syntax::ExprKind::Number {
                        text, whole: true, ..
                    },
                ..
            }) => Ok(text.parse().expect("the lexer checked the number")),
            _ => fail(argument.at(), "expected a whole number"),
        }
    }

    /// The axes that arguments name, each once.
    fn axes(&self, ty: &[Dim], arguments: &[Argument]) -> Checked<Vec<usize>> {
        let mut axes = Vec::new();
        for argument in arguments {
            let name = Self::dim_name(argument)?;
            let axis = self.axis(ty, argument.at(), name)?;
            if axes.contains(&axis) {
                return fail(argument.at(), format!("dimension `{name}` is repeated"));
            }
            axes.push(axis);
        }
        Ok(axes)
    }

    fn builtin(
        &self,
        at: Position,
        name: &str,
        builtin: Builtin,
        arguments: &[Argument],
        scope: &Scope,
    ) -> Checked<Expr> {
        Self::check_count(at, name, &builtin.arity(), arguments.len())?;
        if let Builtin::Index = builtin {
            return Ok(Expr {
                ty: vec![self.dim_argument(&arguments[0])?],
                kind: ExprKind::Index,
            });
        }
        let first = self.value(&arguments[0], scope)?;
        let rest = &arguments[1..];
        let program = &self.program;
        let (ty, kind) = match builtin {
            Builtin::Unary(operation) => (
                first.ty.clone(),
                ExprKind::Unary(operation, Box::new(first)),
            ),
            Builtin::Sigmoid => (first.ty.clone(), ExprKind::Sigmoid(Box::new(first))),
            Builtin::Silu => (first.ty.clone(), ExprKind::Silu(Box::new(first))),
            Builtin::Square => (first.ty.clone(), ExprKind::Square(Box::new(first))),
            Builtin::Binary(operation) => {
                let second = self.value(&rest[0], scope)?;
                return self.binary(at, operation, first, second);
            }
            Builtin::Less => {
                let second = self.value(&rest[0], scope)?;
                let ty = self.matched(at, &first, &second)?;
                (ty, ExprKind::Less(Box::new(first), Box::new(second)))
            }
            Builtin::Reduce(_) | Builtin::Mean => {
                let mut axes = self.axes(&first.ty, rest)?;
                if axes.is_empty() {
                    axes = (0..first.ty.len()).collect();
                }
                axes.sort_unstable();
                let mut ty = first.ty.clone();
                for &axis in axes.iter().rev() {
                    ty.remove(axis);
                }
                let value = Box::new(first);
                let kind = match builtin {
                    Builtin::Reduce(reduction) => ExprKind::Reduce(reduction, value, axes),
                    _ => ExprKind::Mean(value, axes),
                };
                (ty, kind)
            }
            Builtin::Softmax { log } => {
                let axis = self.axes(&first.ty, rest)?[0];
                let value = Box::new(first);
                (value.ty.clone(), ExprKind::Softmax { log, value, axis })
            }
            Builtin::Permute => {
                let order = self.axes(&first.ty, rest)?;
                if order.len() != first.ty.len() {
                    let shown = program.show(&first.ty);
                    let message = format!("`permute` must name every dimension of {shown}");
                    return fail(at, message);
                }
                let ty = order.iter().map(|&axis| first.ty[axis]).collect();
                (ty, ExprKind::Permute(Box::new(first), order))
            }
            Builtin::Reshape | Builtin::Rename | Builtin::Expand => {
                let Argument::Dims { names, .. } = &rest[0] else {
                    return fail(rest[0].at(), "expected a list of dimensions");
                };
                let ty = self.written_type(names)?;
                self.check_retyped(at, builtin, &first.ty, &ty)?;
                let value = Box::new(first);
                let kind = match builtin {
                    Builtin::Reshape => ExprKind::Reshape(value),
                    Builtin::Rename => ExprKind::Rename(value),
                    _ => ExprKind::Expand(value),
                };
                (ty, kind)
            }
            Builtin::OneHot => {
                let mut ty = first.ty.clone();
                ty.push(self.dim_argument(&rest[0])?);
                self.check_distinct(at, &ty)?;
                (ty, ExprKind::OneHot(Box::new(first)))
            }
            Builtin::Gather => {
                let positions = self.value(&rest[0], scope)?;
                if first.ty.is_empty() {
                    return fail(at, "`gather` needs a table with a dimension");
                }
                let ty = [&positions.ty[..], &first.ty[1..]].concat();
                self.check_distinct(at, &ty)?;
                (ty, ExprKind::Gather(Box::new(first), Box::new(positions)))
            }
            Builtin::Conv => {
                let filters = self.value(&rest[0], scope)?;
                return self.conv(at, first, filters, &rest[1..]);
            }
            Builtin::Index => unreachable!("it has no value"),
        };
        Ok(Expr { ty, kind })
    }

    /// Checks `reshape`, `rename` or `expand` of a value to another type.
    fn check_retyped(
        &self,
        at: Position,
        builtin: Builtin,
        old: &[Dim],
        new: &[Dim],
    ) -> Checked<()> {
        let program = &self.program;
        match builtin {
            Builtin::Reshape => {
                let (have, need) = (program.elements(old), program.elements(new));
                if have != need {
                    let (old, new) = (program.show(old), program.show(new));
                    let message = format!("{old} has {have} elements and {new} has {need}");
                    return fail(at, message);
                }
            }
            Builtin::Rename => {
                if old.len() != new.len() {
                    let needed = plural(old.len(), "dimension");
                    return fail(at, format!("`rename` needs {needed}, not {}", new.len()));
                }
                for (&a, &b) in old.iter().zip(new) {
                    let (a, b) = (&program.dims[a], &program.dims[b]);
                    if a.size != b.size {
                        let message = format!(
                            "`{}` has size {} and `{}` has size {}",
                            a.name, a.size, b.name, b.size
                        );
                        return fail(at, message);
                    }
                }
            }
            _ => {
                if !contains_all(new, old) {
                    let (old, new) = (program.show(old), program.show(new));
                    return fail(at, format!("{old} does not expand to {new}"));
                }
            }
        }
        Ok(())
    }

    fn conv(&self, at: Position, images: Expr, filters: Expr, rest: &[Argument]) -> Checked<Expr> {
        let rows = self.dim_argument(&rest[0])?;
        let columns = self.dim_argument(&rest[1])?;
        let stride = Self::whole_argument(&rest[2])?;
        let pad = Self::whole_argument(&rest[3])?;
        let program = &self.program;
        let shown = || (program.show(&images.ty), program.show(&filters.ty));
        let (&[batch, channels, height, width], &[out, inner, tall, wide]) =
            (&images.ty[..], &filters.ty[..])
        else {
            let (a, b) = shown();
            let message = format!("`conv` needs four dimensions on each side, not {a} and {b}");
            return fail(at, message);
        };
        if channels != inner {
            let (a, b) = shown();
            let message = format!("`conv` needs the same second dimension in {a} and {b}");
            return fail(at, message);
        }
        if stride < 1 {
            return fail(rest[2].at(), "the stride must be at least 1");
        }
        let places = |size: Dim, filter: Dim| {
            (program.size(size) + 2 * pad)
                .checked_sub(program.size(filter))
                .map_or(0, |room| room / stride + 1)
        };
        let (r, c) = (places(height, tall), places(width, wide));
        let (needed_r, needed_c) = (program.size(rows), program.size(columns));
        if (r, c) != (needed_r, needed_c) {
            let message = format!("`conv` gives {r} by {c}, not {needed_r} by {needed_c}");
            return fail(at, message);
        }
        let ty = vec![batch, out, rows, columns];
        self.check_distinct(at, &ty)?;
        Ok(Expr {
            ty,
            kind: ExprKind::Conv {
                images: Box::new(images),
                filters: Box::new(filters),
                stride,
                pad,
            },
        })
    }
}

/// The order that `from` must be permuted to for its dimensions to come as in
/// `to`, if that is not their order, and the axes of `to` that it then has.
pub fn matching(from: &[Dim], to: &[Dim]) -> (Option<Vec<usize>>, Vec<usize>) {
    let present: Vec<Dim> = to.iter().copied().filter(|d| from.contains(d)).collect();
    let order = axes_of(from, &present);
    let sorted = order.is_sorted();
    ((!sorted).then_some(order), axes_of(to, &present))
}
