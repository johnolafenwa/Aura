//! Expected-boundary injection. The checker selects a member; lowering consumes
//! that decision without re-running literal inference or expression evaluation.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct UnionInjectionId {
    pub module_name: String,
    pub line: usize,
    pub column: usize,
    pub expected_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnionInjection {
    pub union_type: Type,
    pub member_type: Type,
    pub member_index: usize,
}

/// A read (or compound-assignment target) of a union place that the checker
/// proved to hold exactly one member on the current path (ADR-0052 A3/A4).
/// Keyed by the expression span and the written place; the lowering reads
/// the payload projection.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct NarrowedReadId {
    pub module_name: String,
    pub line: usize,
    pub column: usize,
    /// The place as written, such as `holder.point`. Every object in an
    /// assignment target's chain shares the target's span, so the span alone
    /// does not name one read.
    pub place: String,
}

/// The written place of a narrowed read, as [`NarrowedReadId::place`]
/// spells it.
pub(crate) fn narrowed_read_place(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Name(name) => name.clone(),
        ExprKind::Group(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::Specialize { expr: inner, .. } => narrowed_read_place(inner),
        ExprKind::Member { object, field } => format!("{}.{field}", narrowed_read_place(object)),
        ExprKind::Index { object, index } => match &index.kind {
            ExprKind::Int(position) => format!("{}[{position}]", narrowed_read_place(object)),
            _ => format!("{}[?]", narrowed_read_place(object)),
        },
        _ => "?".to_string(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NarrowedRead {
    pub union_type: Type,
    pub member_type: Type,
    pub member_index: usize,
}

impl Program {
    /// The namespace that holds what the checker recorded for `module_name`.
    /// This program's own records are in its type definitions instead.
    fn module_metadata(&self, module_name: &str) -> Option<&super::ModuleNamespace> {
        if module_name == self.module_name {
            return None;
        }
        find_registered_namespace(&self.module_registry, module_name)
            .or_else(|| find_namespace_in_modules(&self.imported_modules, module_name))
    }

    pub(crate) fn narrowed_read(
        &self,
        module_name: &str,
        span: crate::diag::Span,
        place: &str,
    ) -> Option<NarrowedRead> {
        let id = NarrowedReadId {
            module_name: module_name.to_owned(),
            line: span.line,
            column: span.column,
            place: place.to_owned(),
        };
        self.type_definitions
            .narrowed_reads
            .borrow()
            .get(&id)
            .cloned()
            .or_else(|| {
                self.module_metadata(module_name)
                    .and_then(|namespace| namespace.narrowed_reads.get(&id).cloned())
            })
    }

    pub(crate) fn union_injection(
        &self,
        module_name: &str,
        span: crate::diag::Span,
        expected: &Type,
    ) -> Option<UnionInjection> {
        let id = UnionInjectionId {
            module_name: module_name.to_owned(),
            line: span.line,
            column: span.column,
            expected_key: expected.canonical_key(module_name, &self.canonical_type_names),
        };
        self.type_definitions
            .union_injections
            .borrow()
            .get(&id)
            .cloned()
            .or_else(|| {
                self.module_metadata(module_name)
                    .and_then(|namespace| namespace.union_injections.get(&id).cloned())
            })
    }
}

impl FunctionChecker<'_> {
    /// Candidate checks cannot commit moves, loans, obligations, or nested
    /// expression metadata. Alias expansion still charges the compilation budget.
    fn probe_union_member(
        &self,
        expr: &Expr,
        locals: &HashMap<String, LocalBinding>,
        member: &Type,
    ) -> Result<Type> {
        let work = self.type_names.union_probe_work.get();
        if work >= 65_536 {
            return Err(Diagnostic::capacity_at(
                expr.span,
                "union literal probe work exceeds compilation limit of 65536 candidates",
            ));
        }
        self.type_names.union_probe_work.set(work + 1);
        let mut probe = self.clone();
        probe.union_injections = Default::default();
        probe.type_param_calls = Default::default();
        probe.active_match_borrow_places = Rc::new(RefCell::new(
            self.active_match_borrow_places.borrow().clone(),
        ));
        probe.mutable_iteration_places =
            Rc::new(RefCell::new(self.mutable_iteration_places.borrow().clone()));
        probe.rng_clone_obligations =
            Rc::new(RefCell::new(self.rng_clone_obligations.borrow().clone()));
        probe.array_equality_obligations = Rc::new(RefCell::new(
            self.array_equality_obligations.borrow().clone(),
        ));
        probe.expr_result_entries =
            Rc::new(RefCell::new(self.expr_result_entries.borrow().clone()));
        probe.closure_infos = Rc::new(RefCell::new(self.closure_infos.borrow().clone()));
        probe.comprehension_infos =
            Rc::new(RefCell::new(self.comprehension_infos.borrow().clone()));
        probe.type_of_expr_hint(expr, &mut locals.clone(), Some(member))
    }

    fn is_union_contextual_literal(expr: &Expr) -> bool {
        matches!(
            expr.kind,
            ExprKind::Int(_)
                | ExprKind::Float(_)
                | ExprKind::Bool(_)
                | ExprKind::String(_)
                | ExprKind::DurationNanos(_)
                | ExprKind::Tuple(_)
                | ExprKind::List(_)
                | ExprKind::Set(_)
                | ExprKind::Map(_)
                | ExprKind::Lambda { .. }
        ) || Self::is_integer_literal_expr(expr)
            || Self::is_float_literal_expr(expr)
            || matches!(&expr.kind, ExprKind::Unary { op: UnaryOp::Neg, expr: inner } if Self::is_float_literal_expr(inner))
            || Self::is_contextual_none_expr(expr)
    }

    /// The object of a variant construction, `Result` in `Result.Ok(4)` and
    /// `Shape` in `Shape.Empty`.
    fn variant_enum_object(expr: &Expr) -> Option<&Expr> {
        let target = match &expr.kind {
            ExprKind::Call { callee, .. } => callee,
            _ => expr,
        };
        match &target.kind {
            ExprKind::Member { object, .. } => Some(object),
            _ => None,
        }
    }

    fn names_builtin_enum(expr: &Expr) -> bool {
        matches!(
            Self::variant_enum_object(expr).map(|object| &object.kind),
            Some(ExprKind::Name(name)) if Self::is_builtin_enum_name(name)
        )
    }

    /// The members of `union` that are an instance of the enum whose variant
    /// `expr` builds without naming type arguments.
    fn union_members_of_variant(&self, expr: &Expr, union: &super::UnionType) -> Vec<usize> {
        let Some(object) = Self::variant_enum_object(expr) else {
            return Vec::new();
        };
        let enum_name = match &object.kind {
            ExprKind::Name(name) if Self::is_builtin_enum_name(name) => name.clone(),
            ExprKind::Name(name) if self.resolve_enum_info(name).is_some() => {
                self.canonical_enum_name(name)
            }
            _ => {
                let Some(name) = self.qualified_module_item(object).and_then(|(path, name)| {
                    let info = self.module_namespace(&path)?.enums.get(&name)?;
                    Some(self.canonical_enum_name(&self.module_enum_type_name(&path, info)))
                }) else {
                    return Vec::new();
                };
                name
            }
        };
        union
            .members
            .iter()
            .enumerate()
            .filter(|(_, member)| {
                matches!(member, Type::Named(name, _)
                    if *name == enum_name || self.canonical_enum_name(name) == enum_name)
            })
            .map(|(index, _)| index)
            .collect()
    }

    pub(super) fn type_union_injection(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        union: &super::UnionType,
    ) -> Result<Type> {
        let expected = Type::Union(Box::new(union.clone()));
        let contextual = Self::is_union_contextual_literal(expr);
        let mut contracted = false;
        let actual = if contextual {
            if union.members.len() > 128 {
                return Err(Diagnostic::capacity_at(
                    expr.span,
                    "union literal probe capacity exceeded (maximum 128 members)",
                ));
            }
            let mut matches = Vec::new();
            for (index, member) in union.members.iter().enumerate() {
                match self.probe_union_member(expr, locals, member) {
                    Ok(actual) if &actual == member => matches.push(index),
                    Err(error) if error.is_compile_time_capacity() => return Err(error),
                    _ => {}
                }
            }
            if matches.len() > 1 {
                return Err(Diagnostic::coded_at("AU2011", expr.span,
                    format!("literal matches multiple members of '{expected}': {}; annotate one member before injection",
                        matches.iter().map(|index| union.members[*index].to_string()).collect::<Vec<_>>().join(", "))));
            }
            if let Some(index) = matches.first() {
                contracted = true;
                self.type_of_expr_hint(expr, locals, Some(&union.members[*index]))?
            } else {
                self.type_of_expr(expr, locals).map_err(|error| {
                    if error.code == "AU2002" {
                        Diagnostic::coded_at(
                            "AU2010",
                            expr.span,
                            format!("literal has no matching member of '{expected}'"),
                        )
                        .with_help(error.message)
                    } else {
                        error
                    }
                })?
            }
        } else {
            match self.union_members_of_variant(expr, union).as_slice() {
                // `Result.Ok(4)` for `Result[int64, str] | None` can only be
                // the one `Result` among the members.
                [index] => self.type_of_expr_hint(expr, locals, Some(&union.members[*index]))?,
                several if several.len() > 1 && Self::names_builtin_enum(expr) => {
                    return Err(Diagnostic::coded_at(
                        "AU2011",
                        expr.span,
                        format!(
                            "this variant matches multiple members of '{expected}': {}",
                            several
                                .iter()
                                .map(|index| union.members[*index].to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    )
                    .with_help(format!(
                        "name the member's type before the variant, as in `{}.`",
                        union.members[several[0]]
                    )))
                }
                // In particular, an outer union cannot infer a generic call's
                // arguments backward from its result boundary.
                _ => self.type_of_expr(expr, locals)?,
            }
        };
        if actual == expected {
            return Ok(expected);
        }
        let exact = union.members.iter().position(|member| member == &actual);
        let (member_index, actual) = match exact {
            Some(member_index) => (member_index, actual),
            None => {
                // A value of a type that implements a trait converts to the
                // union's trait object member, then injects as that member.
                let trait_objects = union
                    .members
                    .iter()
                    .enumerate()
                    .filter(|(_, member)| self.converts_to_trait_object(&actual, member))
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                match trait_objects.as_slice() {
                    [member_index] => {
                        let member = union.members[*member_index].clone();
                        self.record_trait_object_conversion(expr, &member, actual);
                        (*member_index, member)
                    }
                    [] => {
                        return Err(Diagnostic::coded_at(
                            "AU2010",
                            expr.span,
                            format!("'{actual}' is not a member of '{expected}'"),
                        ))
                    }
                    several => {
                        return Err(Diagnostic::coded_at(
                            "AU2011",
                            expr.span,
                            format!(
                                "'{actual}' converts to multiple members of '{expected}': {}; bind it to one member's type before injection",
                                several
                                    .iter()
                                    .map(|index| union.members[*index].to_string())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        ))
                    }
                }
            }
        };
        if !contracted {
            // The selected member is this value's bare destination.
            self.enforce_callable_destination(expr, &union.members[member_index], &actual)?;
        }
        let id = UnionInjectionId {
            module_name: self.module_name.to_owned(),
            line: expr.span.line,
            column: expr.span.column,
            expected_key: expected.canonical_key(self.module_name, self.canonical_type_names),
        };
        self.union_injections.borrow_mut().insert(
            id,
            UnionInjection {
                union_type: expected.clone(),
                member_type: actual,
                member_index,
            },
        );
        Ok(expected)
    }
}
