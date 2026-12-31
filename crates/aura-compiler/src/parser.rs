mod conditional;
pub(crate) use conditional::root_imports;
pub(crate) const CONDITION_RESULT: &str = "conditional predicate";
mod module_state;
mod proof_steps;
mod recovery;
pub(crate) use recovery::parse_for_path_recovering;
pub use recovery::{failed_bindings, parse_recovering};
mod property_setters;
mod refinements;
mod tensor_shapes;
pub use refinements::Refinement;

use crate::ast::{
    Argument, AssertStmt, AssignStmt, AssignTarget, AssocTypeBinding, AssocTypeDecl, BinaryOp,
    BindingPattern, BindingTarget, BreakStmt, ClassDecl, ClassPattern, ClassPatternField,
    CompareLink, CompareOp, ComprehensionClause, ComprehensionOutput, ConstantDecl, ContinueStmt,
    ContractClause, ContractKind, Decorator, DestructureStmt, DocString, EnumDecl,
    EnumPayloadFieldDecl, EnumVariantDecl, Expr, ExprKind, ExprStmt, ExternFunctionDecl,
    ExternOpaqueClassDecl, FieldDecl, ForStmt, FormatPart, FunctionDecl, FunctionTypeParam,
    IfBranch, IfStmt, ImplDecl, ImportDecl, ImportKind, ImportName, Item, LambdaCapture,
    LambdaParam, LiteralPattern, LiteralPatternKind, MapEntryExpr, MatchArm, MatchExprArm,
    MatchStmt, Module, Param, ParamMode, Pattern, ReceiverKind, RestPattern, ReturnStmt,
    SequencePattern, Stmt, TraitDecl, TuplePattern, TypeAliasDecl, TypeRef, TypeRefKind, UnaryOp,
    VariantPattern, ViewKind, ViewReturn, ViewStmt, WhileStmt, WithStmt,
};
use crate::call::STEPPED_SLICE_BUILTIN;
use crate::diag::{Diagnostic, Result, Span};
use crate::integer::IntegerValue;
use crate::lexer::{lex, Token, TokenKind};
use crate::limits::{MAX_DOCSTRING_BYTES, MAX_MODULE_DOCUMENTATION_BYTES, RECURSION_LIMIT};

type TypeParamBounds = std::collections::BTreeMap<String, Vec<TypeRef>>;
type ParsedTypeParams = (Vec<String>, TypeParamBounds);

fn parse_error(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::coded_at("AU1101", span, message)
}

fn unsupported_decorator_error(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::coded_at("AU2005", span, message)
        .with_help("decorators apply to module-level functions and class methods; write `@property` alone above a getter")
}

fn misplaced_decorator_error(span: Span) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2047",
        span,
        "a decorator must come directly before a module-level function definition",
    )
}

/// A contract clause after the first statement of its body.
fn misplaced_contract_error(span: Span, kind: ContractKind) -> Diagnostic {
    let place = match kind {
        ContractKind::Requires | ContractKind::Ensures => {
            "a function body, after any docstring and"
        }
        ContractKind::Invariant => "a loop body,",
        ContractKind::Decreases => "a function or loop body, after any docstring and",
    };
    Diagnostic::coded_at(
        "AU2048",
        span,
        format!(
            "`{}` clauses must come first in {place} before any other statement",
            kind.keyword()
        ),
    )
}

/// A function's contract: the requires of its refined parameters, the
/// clauses `written` in its body, then the ensures of a refined result.
fn with_refinements(
    refined: Vec<ContractClause>,
    written: Vec<ContractClause>,
) -> Vec<ContractClause> {
    if refined.is_empty() {
        return written;
    }
    let (requires, ensures): (Vec<_>, Vec<_>) = refined
        .into_iter()
        .partition(|clause| clause.kind == ContractKind::Requires);
    requires.into_iter().chain(written).chain(ensures).collect()
}

/// An `example` clause where none may stand.
fn misplaced_example_error(span: Span, message: &str) -> Diagnostic {
    Diagnostic::coded_at("AU2157", span, message)
}

/// The hidden function an `example` clause becomes: it binds the
/// example's value and asserts it, with a message the verifier reads.
fn example_function(name: String, condition: Expr, span: Span, text: String) -> FunctionDecl {
    const HOLDS: &str = "__aura_example_holds";
    let holds = Stmt::Assign(crate::ast::AssignStmt {
        member_span: None,
        mutable: false,
        target: crate::ast::AssignTarget::Name(HOLDS.to_string()),
        annotation: Some(TypeRef::named("bool", Vec::new(), false, span)),
        op: None,
        value: condition,
        span,
    });
    let check = Stmt::Assert(AssertStmt {
        condition: Expr {
            kind: ExprKind::Name(HOLDS.to_string()),
            span,
        },
        message: Some(Expr {
            kind: ExprKind::String(format!("{}{text}", crate::ast::EXAMPLE_MESSAGE_PREFIX)),
            span,
        }),
        span,
        clause: None,
        todo: false,
        by: None,
        proof_only: false,
        reveals: Vec::new(),
    });
    FunctionDecl {
        public: false,
        name,
        type_params: Vec::new(),
        type_param_bounds: std::collections::BTreeMap::new(),
        receiver: None,
        params: Vec::new(),
        return_type: TypeRef::named("None", Vec::new(), false, span),
        view_return: None,
        body: vec![holds, check],
        span,
        property: None,
        decorators: Vec::new(),
        proof: None,
        machine: None,
        doc: None,
        contracts: Vec::new(),
        spec: false,
        lemma: false,
        opaque: false,
        allowed_lints: Vec::new(),
        export: None,
    }
}

/// The hidden method that checks a class's `invariant` clauses on entry.
/// It is public with its class, so construction in another module can
/// call it.
fn class_invariant_method(
    public: bool,
    span: Span,
    invariants: Vec<ContractClause>,
) -> FunctionDecl {
    FunctionDecl {
        public,
        name: crate::ast::CLASS_INVARIANT_METHOD.to_string(),
        type_params: Vec::new(),
        type_param_bounds: std::collections::BTreeMap::new(),
        receiver: Some(ReceiverKind::Borrow),
        params: Vec::new(),
        return_type: TypeRef::named("None", Vec::new(), false, span),
        view_return: None,
        body: vec![Stmt::Pass(crate::ast::PassStmt { span })],
        span,
        property: None,
        decorators: Vec::new(),
        proof: None,
        machine: None,
        doc: None,
        contracts: invariants,
        spec: false,
        lemma: false,
        opaque: false,
        allowed_lints: Vec::new(),
        export: None,
    }
}

/// Rewrites each `forall(x in xs, condition)` into `all([condition for x
/// in xs])`, and each `exists(...)` into `any(...)`, innermost first. A
/// call of another shape is left for the checker to reject.
pub(crate) fn rewrite_quantifiers(expr: &mut Expr) {
    expr.for_each_child_mut(&mut rewrite_quantifiers);
    let span = expr.span;
    let ExprKind::Call { callee, args } = &mut expr.kind else {
        return;
    };
    let reduction = match &callee.kind {
        ExprKind::Name(name) if name == "forall" => "all",
        ExprKind::Name(name) if name == "exists" => "any",
        _ => return,
    };
    let (binding, condition, trigger) = match args.as_slice() {
        [binding, condition] => (binding, condition, None),
        // `trigger=` names the terms that let the solver use the fact
        // (ADR-0243); a tuple names several that must all appear.
        [binding, condition, trigger] if trigger.name.as_deref() == Some("trigger") => {
            (binding, condition, Some(&trigger.value))
        }
        _ => return,
    };
    if binding.name.is_some() || condition.name.is_some() {
        return;
    }
    let triggers = match trigger.map(|trigger| &trigger.kind) {
        None => Vec::new(),
        Some(ExprKind::Tuple(items)) => items.clone(),
        Some(_) => vec![trigger.expect("matched Some").clone()],
    };
    let ExprKind::Membership {
        value,
        container,
        negated: false,
        ..
    } = &binding.value.kind
    else {
        return;
    };
    let Some(target) = quantifier_target(value) else {
        return;
    };
    let comprehension = Expr {
        kind: ExprKind::Comprehension {
            output: ComprehensionOutput::List(Box::new(condition.value.clone())),
            clauses: vec![crate::ast::ComprehensionClause {
                direct_reduction: false,
                target,
                iterable: (**container).clone(),
                filters: Vec::new(),
                span: binding.value.span,
                triggers,
            }],
        },
        span: binding.value.span,
    };
    *expr = Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr {
                kind: ExprKind::Name(reduction.to_string()),
                span: callee.span,
            }),
            args: vec![Argument {
                name: None,
                value: comprehension,
                span: binding.span,
            }],
        },
        span,
    };
}

/// The binding of a quantifier: a name, or a tuple of names.
fn quantifier_target(expr: &Expr) -> Option<BindingTarget> {
    match &expr.kind {
        ExprKind::Name(name) => Some(BindingTarget::Name {
            name: name.clone(),
            span: expr.span,
        }),
        ExprKind::Tuple(items) => {
            let elements = items
                .iter()
                .map(quantifier_target)
                .collect::<Option<Vec<_>>>()?;
            Some(BindingTarget::Tuple {
                elements,
                span: expr.span,
            })
        }
        ExprKind::Group(inner) => quantifier_target(inner),
        _ => None,
    }
}

/// Replaces each `old(expr)` with a hidden name and records `expr`, which
/// the function evaluates on entry.
fn rewrite_olds(expr: &mut Expr, olds: &mut Vec<crate::ast::OldValue>) {
    if let ExprKind::Call { callee, args } = &expr.kind {
        if matches!(&callee.kind, ExprKind::Name(name) if name == "old")
            && args.len() == 1
            && args[0].name.is_none()
        {
            let name = format!("old value {}:{}", expr.span.line, expr.span.column);
            olds.push(crate::ast::OldValue {
                name: name.clone(),
                expr: args[0].value.clone(),
            });
            expr.kind = ExprKind::Name(name);
            return;
        }
    }
    expr.for_each_child_mut(&mut |child| rewrite_olds(child, olds));
}

/// Where a run of contract clauses appears.
#[derive(Copy, Clone, PartialEq, Eq)]
enum ClauseContext {
    Function,
    Loop,
    Class,
}

/// A clause whose kind does not belong in `context`.
fn wrong_place_contract_error(
    span: Span,
    kind: ContractKind,
    context: ClauseContext,
) -> Diagnostic {
    if context == ClauseContext::Class {
        return Diagnostic::coded_at(
            "AU2048",
            span,
            format!(
                "a class body states only `invariant` clauses; `{}` belongs at the top of a {} body",
                kind.keyword(),
                if kind == ContractKind::Decreases { "function or `while` loop" } else { "method" }
            ),
        );
    }
    // A function and a loop both take `decreases`.
    let message = if let ContractKind::Requires | ContractKind::Ensures = kind {
        format!(
            "`{}` clauses belong at the top of a function body; a loop states `invariant` and `decreases`",
            kind.keyword()
        )
    } else {
        "`invariant` clauses belong at the top of a loop body or in a class body; a function states `requires`, `ensures`, and `decreases`".to_string()
    };
    Diagnostic::coded_at("AU2048", span, message)
}

fn property_target_error(span: Span) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2044",
        span,
        "`@property` must come directly before a method in a class body",
    )
}

fn pattern_span(pattern: &Pattern) -> Span {
    pattern.span()
}

fn rest_error(span: Span, message: &str) -> Diagnostic {
    Diagnostic::coded_at("AU2041", span, message)
}

/// A rest pattern appears only as a direct element of a tuple or sequence
/// pattern, at most once in each.
fn validate_rest_patterns(pattern: &Pattern, rest_allowed: bool) -> Result<()> {
    let validate_elements = |elements: &[Pattern]| -> Result<()> {
        let mut seen = false;
        for element in elements {
            if let Pattern::Rest(rest) = element {
                if seen {
                    return Err(rest_error(
                        rest.span,
                        "a tuple or sequence pattern may contain only one `*` rest element",
                    ));
                }
                seen = true;
            }
            validate_rest_patterns(element, true)?;
        }
        Ok(())
    };
    match pattern {
        Pattern::Rest(rest) if !rest_allowed => Err(rest_error(
            rest.span,
            "a `*` rest pattern is allowed only as an element of a tuple or sequence pattern",
        )),
        Pattern::Rest(_)
        | Pattern::Binding(_)
        | Pattern::Literal(_)
        | Pattern::Wildcard(_)
        | Pattern::Type(_) => Ok(()),
        Pattern::Tuple(tuple) => validate_elements(&tuple.elements),
        Pattern::Sequence(sequence) => validate_elements(&sequence.elements),
        Pattern::Or(or_pattern) => or_pattern
            .alternatives
            .iter()
            .try_for_each(|alternative| validate_rest_patterns(alternative, false)),
        Pattern::Variant(variant) => variant
            .subpatterns
            .iter()
            .try_for_each(|subpattern| validate_rest_patterns(subpattern, false)),
        Pattern::Class(class) => class
            .fields
            .iter()
            .try_for_each(|field| validate_rest_patterns(&field.pattern, false)),
    }
}

/// A rest target appears only as a direct element of a tuple target, at
/// most once in each.
fn validate_rest_targets(target: &BindingTarget, rest_allowed: bool) -> Result<()> {
    match target {
        BindingTarget::Rest { span, .. } if !rest_allowed => Err(rest_error(
            *span,
            "a `*` rest target is allowed only as an element of a tuple target",
        )),
        BindingTarget::Rest { .. } | BindingTarget::Name { .. } => Ok(()),
        BindingTarget::Tuple { elements, .. } => {
            let mut seen = false;
            for element in elements {
                if let BindingTarget::Rest { span, .. } = element {
                    if seen {
                        return Err(rest_error(
                            *span,
                            "a tuple target may contain only one `*` rest element",
                        ));
                    }
                    seen = true;
                }
                validate_rest_targets(element, true)?;
            }
            Ok(())
        }
    }
}

pub fn parse(source: &str) -> Result<Module> {
    parse_with_module_scope(source, false)
}

pub(crate) fn parse_with_module_scope(source: &str, declaration_module: bool) -> Result<Module> {
    parse_configured(
        source,
        declaration_module,
        Some(conditional::Resolver::new(None)),
    )
}

/// Validate every suite without resolving a build configuration or a package.
pub fn parse_all_syntax(source: &str) -> Result<Module> {
    parse_all_syntax_with_module_scope(source, false)
}

pub(crate) fn parse_all_syntax_with_module_scope(
    source: &str,
    declaration_module: bool,
) -> Result<Module> {
    parse_configured(source, declaration_module, None)
}

pub(crate) fn parse_for_path(
    source: &str,
    loader: &mut crate::ModuleLoader,
    path: &std::path::Path,
    declaration_module: bool,
) -> Result<Module> {
    parse_configured(
        source,
        declaration_module,
        Some(conditional::Resolver::new(Some((loader, path)))),
    )
}

fn parse_configured(
    source: &str,
    declaration_module: bool,
    resolver: Option<conditional::Resolver<'_>>,
) -> Result<Module> {
    let tokens = lex(source)?;
    let mut parser = Parser::new(tokens);
    parser.module_storage = declaration_module || parser.has_explicit_entry();
    parser.source_lines = source.lines().map(str::to_owned).collect();
    let mut module = parser.parse_with_possible_entry()?;
    refinements::apply_alias_refinements(&mut module);
    if let Some(mut resolver) = resolver {
        parser.select_conditionals(&mut module, &mut resolver, declaration_module)?;
        parser.finish_naked_functions(&mut module)?;
    }
    check_module_documentation_limit(&module)?;
    record_decorator_text(&mut module, source);
    Ok(module)
}

/// Copies each decorator's source text, from its `@` line up to the next
/// decorator or the definition. Comment lines inside the group are skipped.
fn record_decorator_text(module: &mut Module, source: &str) {
    let lines = source.lines().collect::<Vec<_>>();
    for function in module.items.iter_mut().flat_map(|item| match item {
        Item::Function(function) => std::slice::from_mut(function),
        Item::Class(class) => class.methods.as_mut_slice(),
        _ => &mut [],
    }) {
        let ends = function
            .decorators
            .iter()
            .skip(1)
            .map(|decorator| decorator.span.line)
            .chain([function.span.line])
            .collect::<Vec<_>>();
        for (decorator, end) in function.decorators.iter_mut().zip(ends) {
            let start = decorator.span.line.saturating_sub(1);
            decorator.text = lines[start..end.saturating_sub(1).max(start + 1)]
                .iter()
                .map(|line| line.trim())
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
}

/// Parses compiler-generated source with every line number shifted by
/// `line_offset`, so its spans stay apart from the user's source.
pub(crate) fn parse_generated(source: &str, line_offset: usize) -> Result<Module> {
    let mut tokens = lex(source)?;
    for token in &mut tokens {
        token.span.line += line_offset;
    }
    Parser::new(tokens).parse_module()
}

/// Docstrings that belong to the module's public interface, in source order.
pub(crate) fn public_docstrings(module: &Module) -> Vec<&DocString> {
    let mut docs = Vec::new();
    docs.extend(module.doc.as_ref());
    for item in &module.items {
        match item {
            Item::Class(class_decl) if class_decl.public => {
                docs.extend(class_decl.doc.as_ref());
                for field in class_decl.fields.iter().filter(|field| field.public) {
                    docs.extend(field.doc.as_ref());
                }
                for method in class_decl.methods.iter().filter(|method| method.public) {
                    docs.extend(method.doc.as_ref());
                }
            }
            Item::Enum(enum_decl) if enum_decl.public => docs.extend(enum_decl.doc.as_ref()),
            Item::Function(function_decl) if function_decl.public => {
                docs.extend(function_decl.doc.as_ref());
            }
            Item::Trait(trait_decl) if trait_decl.public => {
                docs.extend(trait_decl.doc.as_ref());
                for method in &trait_decl.methods {
                    docs.extend(method.doc.as_ref());
                }
            }
            Item::Impl(impl_decl) => {
                for method in &impl_decl.methods {
                    docs.extend(method.doc.as_ref());
                }
            }
            _ => {}
        }
    }
    docs.sort_by_key(|doc| (doc.span.line, doc.span.column));
    docs
}

fn check_module_documentation_limit(module: &Module) -> Result<()> {
    let docs = public_docstrings(module);
    let total = docs.iter().map(|doc| doc.text.len()).sum::<usize>();
    let mut running = 0usize;
    for doc in docs {
        running += doc.text.len();
        if running > MAX_MODULE_DOCUMENTATION_BYTES {
            return Err(Diagnostic::coded_at(
                "AU2042",
                doc.span,
                format!(
                    "public documentation of this module is {total} bytes; the limit is {MAX_MODULE_DOCUMENTATION_BYTES} bytes"
                ),
            ));
        }
    }
    Ok(())
}

pub fn parse_expression(source: &str) -> Result<Expr> {
    parse_expression_with_recursion_depth(source, 0)
}

fn parse_expression_with_recursion_depth(source: &str, recursion_depth: usize) -> Result<Expr> {
    let tokens = lex(source)?;
    let mut parser = Parser::with_recursion_depth(tokens, recursion_depth);
    parser.skip_newlines();
    let expr = parser.parse_expr()?;
    parser.skip_newlines();
    if !parser.at_eof() {
        return Err(parser.error_here("unexpected trailing tokens after expression"));
    }
    Ok(expr)
}

mod layout_controls;

struct Parser {
    recovery: Option<recovery::Recovery>,
    tokens: Vec<Token>,
    declaration_ifs: Vec<conditional::Suite>,
    projected: bool,
    in_declaration_arm: bool,
    index: usize,
    recursion_depth: usize,
    current_function_returns_view: bool,
    /// The `type Name = T` lines of the `impl` block being parsed, so a
    /// `Self.Name` type in its methods names `T`.
    impl_assoc_types: Vec<AssocTypeBinding>,
    /// Whether the fields being parsed are those of an `extern "C"` class,
    /// where `array[T, N]` spells a fixed-size C array.
    extern_fields: bool,
    c_bit_widths: std::collections::BTreeMap<String, u8>,
    /// Declarations generated for an `extern "C" union`, which join the
    /// module's items.
    asm_spans: Vec<Span>,
    deferred_naked: bool,
    generated_items: Vec<Item>,
    /// The source, line by line, for contract clause text. Empty for
    /// generated source.
    module_storage: bool,
    source_lines: Vec<String>,
    /// The clauses of the refinements read on the signature being parsed:
    /// see `refinements`.
    refinements: Vec<ContractClause>,
    /// Whether the type being read is the whole type of a parameter or a
    /// result, which may be a tensor shape type.
    shape_site: bool,
    /// The tensor shapes read on the signature being parsed.
    shapes: Vec<tensor_shapes::TensorShape>,
    /// The names of the parameters of the signature being parsed.
    signature_params: Vec<String>,
    /// The `ghost` locals of the function being parsed. Reads of one in a
    /// ghost value, an `assert`, or a loop clause name it `ghost <name>`.
    ghost_locals: std::collections::BTreeSet<String>,
    /// The `example` clauses of the function being parsed, each with its
    /// span and text (ADR-0232).
    pending_examples: Vec<(Expr, Span, String)>,
    /// How many example functions the module has so far.
    example_count: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self::with_recursion_depth(tokens, 0)
    }

    fn with_recursion_depth(tokens: Vec<Token>, recursion_depth: usize) -> Self {
        Self {
            recovery: None,
            tokens,
            declaration_ifs: Vec::new(),
            projected: false,
            in_declaration_arm: false,
            index: 0,
            recursion_depth,
            current_function_returns_view: false,
            impl_assoc_types: Vec::new(),
            extern_fields: false,
            asm_spans: Vec::new(),
            deferred_naked: false,
            c_bit_widths: Default::default(),
            generated_items: Vec::new(),
            module_storage: false,
            source_lines: Vec::new(),
            refinements: Vec::new(),
            shape_site: false,
            shapes: Vec::new(),
            signature_params: Vec::new(),
            ghost_locals: Default::default(),
            pending_examples: Vec::new(),
            example_count: 0,
        }
    }

    /// Names each read of a `ghost` local in `expr` by its ghost name.
    fn rename_ghost_reads(&self, expr: &mut Expr) {
        if self.ghost_locals.is_empty() {
            return;
        }
        rename_ghost_reads(&self.ghost_locals, expr);
    }

    fn enter_recursion(&mut self, kind: &str) -> Result<()> {
        if self.recursion_depth >= RECURSION_LIMIT {
            return Err(self.error_here(format!(
                "{} nesting exceeds the supported recursion limit of {}",
                kind, RECURSION_LIMIT
            )));
        }
        self.recursion_depth += 1;
        Ok(())
    }

    fn exit_recursion(&mut self) {
        self.recursion_depth = self.recursion_depth.saturating_sub(1);
    }

    fn check_expression_chain_limit(&self, count: usize) -> Result<()> {
        if count >= RECURSION_LIMIT {
            Err(self.error_here(format!(
                "expression chain exceeds the supported recursion limit of {}",
                RECURSION_LIMIT
            )))
        } else {
            Ok(())
        }
    }

    fn parse_module(&mut self) -> Result<Module> {
        self.parse_module_suite(false)
    }

    fn parse_module_suite(&mut self, nested: bool) -> Result<Module> {
        let mut imports = Vec::new();
        let mut constants = Vec::new();
        let mut items = Vec::new();
        let mut module_asm = Vec::new();
        let mut top_level_stmts = Vec::new();
        // Module constants are the bindings above the first top-level
        // statement. From the first statement on, `name = value` is an
        // immutable script local, so a script reads top to bottom.
        let mut seen_statement = false;
        self.skip_newlines();
        let doc = if nested { None } else { self.take_docstring()? };
        self.skip_newlines();

        while !(self.at_eof() || nested && self.at_simple(&TokenKind::Dedent)) {
            let start = self.index;
            let result = (|| {
                let suite = (self.at_simple(&TokenKind::KwIf) && !self.projected)
                    .then(|| self.declaration_kind(&imports, &constants, seen_statement))
                    .flatten();
                if let Some(required) = suite {
                    for mut branch in self.parse_declaration_arms(required, |parser| {
                        parser.parse_module_suite(true)
                    })? {
                        imports.append(&mut branch.imports);
                        constants.append(&mut branch.constants);
                        items.append(&mut branch.items);
                        top_level_stmts.append(&mut branch.top_level_stmts);
                        module_asm.append(&mut branch.module_asm);
                    }
                } else if matches!(self.current_kind(), TokenKind::Identifier(n) if n == "module_asm")
                    && matches!(self.peek_kind(1), Some(TokenKind::LParen))
                {
                    let expr = self.parse_expr()?;
                    module_asm.push(crate::inline_asm::module_template(&expr)?.to_string());
                    self.asm_spans.push(expr.span);
                    self.expect_statement_terminator()?;
                } else if self.at_keyword_import() || self.at_from_import_start() {
                    imports.push(self.parse_import()?);
                } else if self.at_type_alias_start() {
                    items.push(self.parse_item()?);
                } else if self.at_module_constant_start() && !seen_statement {
                    constants.push(self.parse_module_constant()?);
                } else if seen_statement
                    && self.at_simple(&TokenKind::KwPublic)
                    && matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
                    && !matches!(self.peek_kind(2), Some(TokenKind::StringLiteral(_)))
                {
                    return Err(Diagnostic::coded_at(
                        "AU1101",
                        self.current_span(),
                        "a public module constant must come before the first top-level statement",
                    ));
                } else if self.at_simple(&TokenKind::At)
                    && !matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "property")
                {
                    self.parse_decorated_declaration(&mut items, &mut constants, seen_statement)?;
                } else if self.at_simple(&TokenKind::KwPublic)
                    || self.at_simple(&TokenKind::At)
                    || self.at_copy_class_start()
                    || self.at_keyword_class()
                    || self.at_keyword_enum()
                    || self.at_keyword_extern()
                    || self.at_keyword_def()
                    || self.at_spec_def_start()
                    || self.at_opaque_spec_def_start()
                    || self.at_lemma_def_start()
                    || self.at_export_def_start()
                    || self.at_keyword_trait()
                    || self.at_keyword_impl()
                {
                    items.push(self.parse_item()?);
                } else {
                    let statement = self.parse_stmt()?;
                    if let Stmt::Expr(stmt) = &statement {
                        if crate::inline_asm::is_asm(&stmt.expr) {
                            return Err(Diagnostic::coded_at(
                                "AU2093",
                                stmt.span,
                                "use module_asm at module scope",
                            ));
                        }
                    }
                    seen_statement = true;
                    top_level_stmts.push(statement);
                }
                Ok(())
            })();
            if let Err(error) = result {
                self.synchronize(start, error)?;
            }
            self.skip_newlines();
        }

        if !nested {
            items.append(&mut self.generated_items);
        }
        Ok(Module {
            inactive_lines: Vec::new(),
            module_asm,
            asm_span: self.asm_spans.first().copied(),
            doc,
            imports,
            constants,
            items,
            top_level_stmts,
        })
    }

    fn at_const_marker(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == "const")
            && matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
    }

    fn at_module_constant_start(&self) -> bool {
        if self.at_const_marker() {
            return true;
        }
        match self.current_kind() {
            TokenKind::KwMut => self.module_storage,
            TokenKind::KwPublic if matches!(self.peek_kind(1), Some(TokenKind::KwMut)) => true,
            // `_ = expr` discards a value; it is a statement, not a constant.
            TokenKind::Identifier(name) if name == "_" => false,
            TokenKind::Identifier(_) => {
                matches!(self.peek_kind(1), Some(TokenKind::Equal | TokenKind::Colon))
            }
            TokenKind::KwPublic => {
                matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
                    && !(matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "spec" || name == "lemma")
                        && matches!(self.peek_kind(2), Some(TokenKind::KwDef)))
                    // `public copy class Name:` declares a class.
                    && !(matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "copy")
                        && matches!(self.peek_kind(2), Some(TokenKind::KwClass)))
                    // `public export "C" def name` declares a function.
                    && !(matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "export")
                        && matches!(self.peek_kind(2), Some(TokenKind::StringLiteral(_))))
            }
            _ => false,
        }
    }

    fn parse_module_constant(&mut self) -> Result<ConstantDecl> {
        let public = self.eat_simple(&TokenKind::KwPublic).is_some();
        let required = self.at_const_marker();
        if required {
            self.bump();
        }
        let mutable = self.eat_simple(&TokenKind::KwMut).is_some();
        let (name, span) = self.expect_identifier_with_span()?;
        let annotation = if self.eat_simple(&TokenKind::Colon).is_some() {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect_simple(TokenKind::Equal)?;
        let value = self.parse_expr()?;
        self.expect_statement_terminator()?;
        Ok(ConstantDecl {
            required,
            placement: None,
            mutable,
            public,
            name,
            annotation,
            value,
            span,
        })
    }

    fn parse_item(&mut self) -> Result<Item> {
        if self.at_simple(&TokenKind::At)
            && !matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "property")
        {
            return self.parse_decorated_function(false).map(Item::Function);
        }
        if self.at_simple(&TokenKind::At) {
            let property = self.parse_property_marker()?;
            let public = self.eat_simple(&TokenKind::KwPublic).is_some();
            let mut function = self.parse_marked_function(property, false, public)?;
            function.property = Some(property);
            return Ok(Item::Function(function));
        }
        let public = self.eat_simple(&TokenKind::KwPublic).is_some();
        if self.at_type_alias_start() {
            Ok(Item::TypeAlias(self.parse_type_alias(public)?))
        } else if self.at_copy_class_start() || self.at_keyword_class() {
            Ok(Item::Class(self.parse_class(public)?))
        } else if self.at_keyword_enum() {
            Ok(Item::Enum(self.parse_enum(public)?))
        } else if self.at_keyword_extern() {
            self.parse_extern_item(public)
        } else if self.at_keyword_def() {
            Ok(Item::Function(self.parse_function(public)?))
        } else if self.at_export_def_start() {
            Ok(Item::Function(self.parse_export_function(public)?))
        } else if self.at_spec_def_start() || self.at_opaque_spec_def_start() {
            let opaque = self.at_opaque_spec_def_start();
            if opaque {
                self.bump();
            }
            self.bump();
            let mut function = self.parse_function(public)?;
            function.spec = true;
            function.opaque = opaque;
            for stmt in &mut function.body {
                if let Stmt::Return(ReturnStmt {
                    value: Some(value), ..
                }) = stmt
                {
                    rewrite_quantifiers(value);
                }
            }
            Ok(Item::Function(function))
        } else if self.at_lemma_def_start() {
            self.bump();
            let mut function = self.parse_function(public)?;
            function.lemma = true;
            Ok(Item::Function(function))
        } else if self.at_keyword_trait() {
            Ok(Item::Trait(self.parse_trait(public)?))
        } else if self.at_keyword_impl() {
            if public {
                return Err(self.error_here("`public` is not allowed on `impl` blocks"));
            }
            Ok(Item::Impl(self.parse_impl()?))
        } else {
            Err(self.error_here("expected `class`, `enum`, `extern`, `def`, `trait`, or `impl`"))
        }
    }

    /// `spec def`: `spec` is a keyword only before `def`.
    fn at_spec_def_start(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == "spec")
            && matches!(self.peek_kind(1), Some(TokenKind::KwDef))
    }

    /// `export "C" def`: `export` is a keyword only before an ABI string.
    fn at_export_def_start(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == "export")
            && matches!(
                self.peek_kind(1),
                Some(TokenKind::StringLiteral(_) | TokenKind::TripleStringLiteral(_))
            )
    }

    /// The function of an `export "C" def` declaration: an ordinary
    /// function a freestanding build also defines as a C symbol.
    fn parse_export_function(&mut self, public: bool) -> Result<FunctionDecl> {
        self.bump();
        let abi_token = self.bump();
        let abi = match abi_token.kind {
            TokenKind::StringLiteral(abi) if abi == "C" => abi,
            _ => {
                return Err(parse_error(
                    abi_token.span,
                    "`export` supports only the `\"C\"` ABI: write `export \"C\" def`",
                ));
            }
        };
        if !self.at_keyword_def() {
            return Err(self.error_here(
                "expected `def` after `export \"C\"`; only a function can be exported",
            ));
        }
        let mut function = self.parse_function(public)?;
        function.export = Some(abi);
        Ok(function)
    }

    /// `lemma def`: `lemma` is a keyword only before `def`.
    fn at_lemma_def_start(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == "lemma")
            && matches!(self.peek_kind(1), Some(TokenKind::KwDef))
    }

    fn at_type_alias_start(&self) -> bool {
        let mut offset = usize::from(self.at_simple(&TokenKind::KwPublic));
        if !matches!(self.peek_kind(offset), Some(TokenKind::Identifier(name)) if name == "type")
            || !matches!(self.peek_kind(offset + 1), Some(TokenKind::Identifier(_)))
        {
            return false;
        }
        offset += 2;
        if matches!(self.peek_kind(offset), Some(TokenKind::LBracket)) {
            let mut depth = 0usize;
            loop {
                match self.peek_kind(offset) {
                    Some(TokenKind::LBracket) => depth += 1,
                    Some(TokenKind::RBracket) => {
                        depth -= 1;
                        if depth == 0 {
                            offset += 1;
                            break;
                        }
                    }
                    Some(TokenKind::Eof) | None => return false,
                    _ => {}
                }
                offset += 1;
            }
        }
        matches!(self.peek_kind(offset), Some(TokenKind::Equal))
    }

    fn parse_type_alias(&mut self, public: bool) -> Result<TypeAliasDecl> {
        let span = self.bump().span;
        let name = self.expect_identifier()?;
        let (type_params, type_param_bounds) = self.parse_optional_type_params(true)?;
        self.expect_simple(TokenKind::Equal)?;
        let target = self.parse_type()?;
        let refinement = self.parse_refinement()?;
        // A callable alias may end with `:` and its contract.
        let contracts = if self.eat_simple(&TokenKind::Colon).is_some() {
            self.parse_signature_contract("a callable type")?
        } else {
            self.expect_statement_terminator()?;
            Vec::new()
        };
        Ok(TypeAliasDecl {
            public,
            name,
            type_params,
            type_param_bounds,
            target,
            span,
            contracts,
            refinement,
        })
    }

    /// The indented block of `requires` and `ensures` clauses after a
    /// bodyless signature's `:`, which `what` names.
    fn parse_signature_contract(&mut self, what: &str) -> Result<Vec<ContractClause>> {
        self.expect_newline()?;
        self.expect_simple(TokenKind::Indent)?;
        let contracts = self.parse_contract_clauses(ClauseContext::Function)?;
        self.skip_newlines();
        if let Some(clause) = contracts
            .iter()
            .find(|clause| clause.kind == ContractKind::Decreases)
        {
            return Err(Diagnostic::coded_at(
                "AU2048",
                clause.span,
                format!("{what} states only `requires` and `ensures`"),
            ));
        }
        if contracts.is_empty() || !self.at_simple(&TokenKind::Dedent) {
            return Err(self.error_here(format!(
                "{what} has no Aura body; its indented block holds only `requires` and `ensures` clauses"
            )));
        }
        self.expect_simple(TokenKind::Dedent)?;
        Ok(contracts)
    }

    fn parse_extern_item(&mut self, public: bool) -> Result<Item> {
        let span = self.expect_keyword(TokenKind::KwExtern)?.span;
        let abi_token = self.bump();
        let abi = match abi_token.kind {
            TokenKind::StringLiteral(abi) if abi == "C" => abi,
            TokenKind::StringLiteral(_) | TokenKind::TripleStringLiteral(_) => {
                return Err(parse_error(
                    abi_token.span,
                    "FFI v0 supports only `extern \"C\"` declarations",
                ));
            }
            _ => {
                return Err(parse_error(
                    abi_token.span,
                    "expected ABI string `\"C\"` after `extern`",
                ));
            }
        };

        if self.eat_simple(&TokenKind::KwOpaque).is_some() {
            self.expect_keyword(TokenKind::KwClass)?;
            let (name, name_span) = self.expect_identifier_with_span()?;
            if self.at_simple(&TokenKind::LBracket) {
                return Err(self
                    .error_here("FFI v0 opaque handle declarations cannot have type parameters"));
            }
            if self.at_simple(&TokenKind::Colon) {
                return Err(self.error_here(
                    "`extern` opaque classes have no Aura body; remove `:` and the indented block",
                ));
            }
            let drop = if matches!(self.peek_kind_at(self.index), Some(TokenKind::Identifier(word)) if word == "drop")
            {
                self.bump();
                Some(self.expect_identifier_with_span().map_err(|error| {
                    error.with_help(
                        "name the extern function that releases the handle, such as `drop sqlite3_close`",
                    )
                })?)
            } else {
                None
            };
            self.expect_newline()?;
            return Ok(Item::ExternOpaqueClass(ExternOpaqueClassDecl {
                public,
                abi,
                name,
                name_span,
                span,
                drop,
            }));
        }

        if self.at_layout_modifier() {
            return self.parse_controlled_c_class(public).map(Item::Class);
        }
        if self.at_simple(&TokenKind::KwClass) {
            return Ok(Item::Class(self.parse_extern_class(public)?));
        }
        // `union` is a word only here, between the ABI and a name.
        if matches!(self.current_kind(), TokenKind::Identifier(word) if word == "union")
            && matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
        {
            return Ok(Item::Class(self.parse_extern_union(public)?));
        }

        self.expect_keyword(TokenKind::KwDef)?;
        let (name, name_span) = self.expect_identifier_with_span()?;
        if self.at_simple(&TokenKind::LBracket) {
            return Err(self.error_here("FFI v0 `extern` declarations cannot have type parameters"));
        }
        self.reject_reserved_ffi_signature_syntax()?;
        self.expect_simple(TokenKind::LParen)?;
        self.take_refinements();
        let (_, mut params) = self.parse_params(false)?;
        self.expect_simple(TokenKind::RParen)?;
        if params.iter().any(|param| param.default.is_some()) {
            return Err(parse_error(
                params
                    .iter()
                    .find(|param| param.default.is_some())
                    .map(|param| param.span)
                    .unwrap_or(span),
                "`extern` function parameters cannot have default values",
            ));
        }
        if !self.at_simple(&TokenKind::Arrow) {
            return Err(parse_error(
                self.current_span(),
                "`extern` function declarations require an explicit return type; write `-> None` when the function returns no value",
            ));
        }
        let (mut return_type, view_return) = self.parse_return_annotation(span)?;
        if view_return.is_some() {
            return Err(parse_error(
                span,
                "`extern` functions cannot return Aura views",
            ));
        }
        for param in &mut params {
            take_callback_c_strings(&mut param.ty)?;
        }
        let c_string_params = params
            .iter_mut()
            .map(|param| take_c_string(&mut param.ty))
            .collect();
        let pointer_params = params
            .iter_mut()
            .map(|param| take_pointer(&mut param.ty))
            .collect();
        let c_string_result = take_c_string(&mut return_type);
        let symbol = self.parse_extern_symbol_clause()?;
        let blocking = matches!(self.peek_kind_at(self.index), Some(TokenKind::Identifier(word)) if word == "blocking");
        if blocking {
            self.bump();
        }
        // An indented block holds only the trusted contract.
        let refined = self.take_refinements();
        let written = if self.eat_simple(&TokenKind::Colon).is_some() {
            self.parse_signature_contract("an `extern` function")?
        } else {
            self.expect_newline()?;
            Vec::new()
        };
        let contracts = with_refinements(refined, written);

        Ok(Item::ExternFunction(ExternFunctionDecl {
            blocking,
            public,
            abi,
            name,
            name_span,
            symbol,
            params,
            return_type,
            c_string_params,
            pointer_params,
            c_string_result,
            span,
            contracts,
        }))
    }

    /// The optional `symbol "name"` clause after an extern function's
    /// return type: the C symbol the declaration binds, when it is not the
    /// Aura name. `symbol` is a word only here.
    fn parse_extern_symbol_clause(&mut self) -> Result<Option<String>> {
        if !matches!(self.peek_kind_at(self.index), Some(TokenKind::Identifier(word)) if word == "symbol")
        {
            return Ok(None);
        }
        self.bump();
        let token = self.bump();
        let TokenKind::StringLiteral(symbol) = token.kind else {
            return Err(parse_error(
                token.span,
                "expected the C symbol name as a string after `symbol`, such as `symbol \"sqlite3_close\"`",
            ));
        };
        let valid = !symbol.is_empty()
            && symbol
                .chars()
                .all(|character| character.is_ascii_graphic() && character != '"');
        if !valid {
            return Err(parse_error(
                token.span,
                "a C symbol name is one or more printable ASCII characters with no spaces",
            ));
        }
        Ok(Some(symbol))
    }

    fn reject_reserved_ffi_signature_syntax(&self) -> Result<()> {
        let mut index = self.index;
        while let Some(kind) = self.peek_kind_at(index) {
            if matches!(kind, TokenKind::Newline | TokenKind::Eof) {
                break;
            }
            if matches!(kind, TokenKind::Dot)
                && matches!(self.peek_kind_at(index + 1), Some(TokenKind::Dot))
                && matches!(self.peek_kind_at(index + 2), Some(TokenKind::Dot))
            {
                return Err(parse_error(
                    self.tokens[index].span,
                    "FFI v0 does not support variadic declarations; declare fixed parameters explicitly",
                ));
            }
            if matches!(kind, TokenKind::Star) {
                return Err(parse_error(
                    self.tokens[index].span,
                    "use `ptr[T]` for a typed pointer in an extern declaration",
                ));
            }
            index += 1;
        }
        Ok(())
    }

    fn parse_import(&mut self) -> Result<ImportDecl> {
        if self.at_keyword_import() {
            let span = self.expect_keyword(TokenKind::KwImport)?.span;
            let path = self.parse_identifier_path()?;
            let alias = if self.eat_simple(&TokenKind::KwAs).is_some() {
                Some(self.parse_import_alias()?)
            } else {
                None
            };
            self.expect_newline()?;
            return Ok(ImportDecl {
                kind: ImportKind::Module { path, alias },
                span,
            });
        }

        let span = self.expect_keyword(TokenKind::KwFrom)?.span;
        let module_path = self.parse_identifier_path()?;
        self.expect_keyword(TokenKind::KwImport)?;
        let parenthesized = self.eat_simple(&TokenKind::LParen).is_some();
        let mut names = Vec::new();
        let mut targets = std::collections::BTreeSet::new();
        let mut local_names = std::collections::BTreeSet::new();
        loop {
            let (name, name_span) = self.expect_identifier_with_span()?;
            if !targets.insert(name.clone()) {
                return Err(Diagnostic::coded_at(
                    "AU2999",
                    name_span,
                    format!("import target `{name}` appears more than once in this declaration"),
                ));
            }
            let alias = if self.eat_simple(&TokenKind::KwAs).is_some() {
                Some(self.parse_import_alias()?)
            } else {
                None
            };
            let local_name = alias.as_deref().unwrap_or(&name);
            if !local_names.insert(local_name.to_string()) {
                return Err(Diagnostic::coded_at(
                    "AU2999",
                    name_span,
                    format!("duplicate import binding `{local_name}`"),
                ));
            }
            names.push(ImportName {
                name,
                alias,
                span: name_span,
            });
            if self.eat_simple(&TokenKind::Comma).is_none() {
                break;
            }
            if parenthesized && self.at_simple(&TokenKind::RParen) {
                break;
            }
            if !parenthesized && self.at_simple(&TokenKind::Newline) {
                return Err(parse_error(
                    self.current_span(),
                    "an unparenthesized import list cannot end with a comma; wrap the names in parentheses",
                ));
            }
        }
        if parenthesized {
            self.expect_simple(TokenKind::RParen)?;
        }
        self.expect_newline()?;
        Ok(ImportDecl {
            kind: ImportKind::From { module_path, names },
            span,
        })
    }

    fn parse_import_alias(&mut self) -> Result<String> {
        let token = self.bump();
        match token.kind {
            TokenKind::Identifier(name) if name == "_" => Err(Diagnostic::coded_at(
                "AU2999",
                token.span,
                "`_` cannot be used as an import alias",
            )),
            TokenKind::Identifier(name) => Ok(name),
            TokenKind::Newline | TokenKind::Eof => {
                Err(parse_error(token.span, "expected identifier after `as`"))
            }
            _ => Err(Diagnostic::coded_at(
                "AU2999",
                token.span,
                "reserved words cannot be used as import aliases",
            )),
        }
    }

    fn parse_class(&mut self, public: bool) -> Result<ClassDecl> {
        let copy = if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "copy") {
            self.bump();
            true
        } else {
            false
        };
        let span = self.expect_keyword(TokenKind::KwClass)?.span;
        let name = self.expect_identifier()?;
        let (type_params, type_param_bounds) = self.parse_optional_type_params(true)?;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        self.expect_simple(TokenKind::Indent)?;

        self.skip_newlines();
        let doc = self.take_docstring()?;
        let mut fields: Vec<FieldDecl> = Vec::new();
        let mut methods = Vec::new();
        let mut invariants = Vec::new();
        self.parse_class_members(&mut fields, &mut methods, &mut invariants)?;
        self.expect_simple(TokenKind::Dedent)?;
        if let Some(method) = methods
            .iter()
            .find(|method| method.name == crate::ast::CLASS_INVARIANT_METHOD)
        {
            return Err(Diagnostic::coded_at(
                "AU2048",
                method.span,
                "`__invariant__` is reserved for checking a class's `invariant` clauses; rename the method",
            ));
        }
        if let Some(first) = invariants.first() {
            methods.push(class_invariant_method(public, first.span, invariants));
        }

        Ok(ClassDecl {
            public,
            copy,
            name,
            type_params,
            type_param_bounds,
            fields,
            methods,
            span,
            doc,
            c_layout: false,
            c_arrays: std::collections::BTreeMap::new(),
            layout_controls: Default::default(),
            c_union: None,
        })
    }

    fn parse_class_members(
        &mut self,
        fields: &mut Vec<FieldDecl>,
        methods: &mut Vec<FunctionDecl>,
        invariants: &mut Vec<ContractClause>,
    ) -> Result<()> {
        let mut members_are_selected = !self.in_declaration_arm;
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::KwIf) {
                // The syntax pass combines alternatives. Only the projected
                // pass knows which preceding methods can name a setter.
                members_are_selected = false;
                self.parse_declaration_arms(true, |parser| {
                    parser.parse_class_members(fields, methods, invariants)
                })?;
                continue;
            }
            if self.at_lemma_def_start() {
                return Err(Diagnostic::coded_at(
                    "AU2048",
                    self.current_span(),
                    "a `lemma def` is a module-level function; state the lemma outside the class",
                ));
            }
            // `spec def` and `public spec def` declare a spec method.
            let public_spec = self.at_simple(&TokenKind::KwPublic)
                && matches!(self.peek_kind_at(self.index + 1), Some(TokenKind::Identifier(name)) if name == "spec")
                && matches!(self.peek_kind_at(self.index + 2), Some(TokenKind::KwDef));
            if public_spec || self.at_spec_def_start() {
                if public_spec {
                    self.bump();
                }
                self.bump();
                let mut method = self.parse_function_with_receiver(true, public_spec)?;
                method.spec = true;
                for stmt in &mut method.body {
                    if let Stmt::Return(ReturnStmt {
                        value: Some(value), ..
                    }) = stmt
                    {
                        rewrite_quantifiers(value);
                    }
                }
                methods.push(method);
                continue;
            }
            if let Some(kind) = self.at_contract_clause() {
                if kind != ContractKind::Invariant {
                    return Err(wrong_place_contract_error(
                        self.current_span(),
                        kind,
                        ClauseContext::Class,
                    ));
                }
                invariants.push(self.parse_contract_clause(kind)?);
                continue;
            }
            if self.at_field_docstring(fields.last()) {
                let field_doc = self.take_docstring()?;
                fields
                    .last_mut()
                    .expect("a field docstring follows a field")
                    .doc = field_doc;
                continue;
            }
            self.reject_misplaced_docstring(
                "a string in a class body must be the class docstring or directly follow a field",
            )?;
            if self.at_type_alias_start() {
                return Err(parse_error(
                    self.current_span(),
                    "type aliases are only allowed at module scope",
                ));
            }
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            if self.at_simple(&TokenKind::KwPass) {
                self.parse_pass_stmt()?;
                continue;
            }
            let preceding: &[FunctionDecl] = if members_are_selected { methods } else { &[] };
            if self.at_property_setter(preceding) {
                let setter = self.parse_property_setter(preceding)?;
                methods.push(setter);
                continue;
            }
            if self.at_simple(&TokenKind::At)
                && !matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "property")
            {
                methods.push(self.parse_decorated_function(true)?);
                continue;
            }
            if self.at_simple(&TokenKind::At) {
                let property = self.parse_property_marker()?;
                let method_public = self.eat_simple(&TokenKind::KwPublic).is_some();
                methods.push(self.parse_marked_function(property, true, method_public)?);
                continue;
            }
            let method_public = self.at_simple(&TokenKind::KwPublic)
                && matches!(self.peek_kind_at(self.index + 1), Some(TokenKind::KwDef));
            if method_public {
                self.bump();
            }
            if self.at_keyword_def() {
                methods.push(self.parse_function_with_receiver(true, method_public)?);
            } else {
                fields.push(self.parse_field()?);
                invariants.extend(self.take_refinements());
            }
        }

        Ok(())
    }

    /// Parses the class of an `extern "C" class` declaration: a `copy`
    /// class of fields only, laid out as a C struct.
    fn parse_extern_class(&mut self, public: bool) -> Result<ClassDecl> {
        let outer = std::mem::replace(&mut self.extern_fields, true);
        let class = self.parse_class(public);
        self.extern_fields = outer;
        let mut class = class?;
        class.layout_controls.bit_widths = std::mem::take(&mut self.c_bit_widths);
        class.layout_controls.microsoft_bit_fields = !class.layout_controls.bit_widths.is_empty()
            && crate::current_build_config().os == "windows";
        let name = &class.name;
        let rejected = if !class.type_params.is_empty() {
            Some((
                class.span,
                format!("`extern \"C\"` class `{name}` cannot have type parameters"),
            ))
        } else if let Some(method) = class.methods.first() {
            Some((
                method.span,
                format!(
                    "`extern \"C\"` class `{name}` declares only fields; a C struct has no methods or invariants"
                ),
            ))
        } else if let Some(field) = class.fields.iter().find(|field| field.default.is_some()) {
            Some((
                field.span,
                format!(
                    "field `{}` of `extern \"C\"` class `{name}` cannot have a default value",
                    field.name
                ),
            ))
        } else if class.fields.is_empty() {
            Some((
                class.span,
                format!(
                    "`extern \"C\"` class `{name}` needs at least one field; declare `extern \"C\" opaque class {name}` for a type whose layout C keeps to itself"
                ),
            ))
        } else {
            None
        };
        if let Some((span, message)) = rejected {
            return Err(parse_error(span, message));
        }
        for field in &mut class.fields {
            let mut lengths = Vec::new();
            take_c_array(&mut field.ty, &mut lengths)?;
            if !lengths.is_empty() {
                class.c_arrays.insert(field.name.clone(), lengths);
            }
        }
        // A class with an array field holds a list, so it is not Copy.
        class.copy = class.c_arrays.is_empty();
        class.c_layout = true;
        Ok(class)
    }

    /// Parses an `extern "C" union`: a block of members that all start at
    /// offset 0. The union becomes a class that holds its bytes, with a
    /// read-only property and an associated `from_<member>` function for
    /// each member. The declarations those need are generated here and
    /// join the module's items.
    fn parse_extern_union(&mut self, public: bool) -> Result<ClassDecl> {
        // The members parse as the fields of an `extern "C"` class.
        let keyword = self.current_span();
        self.tokens[self.index].kind = TokenKind::KwClass;
        let mut members = self.parse_extern_class(public).map_err(|mut error| {
            error.message = error
                .message
                .replace("`extern \"C\"` class", "`extern \"C\"` union")
                .replace("at least one field", "at least one member");
            error
        })?;
        if !members.layout_controls.bit_widths.is_empty() {
            return Err(Diagnostic::coded_at(
                "AU2085",
                members.span,
                "declare bit-fields inside a C class",
            ));
        }
        let holder = crate::ast::c_union_members_class(&members.name);
        let name = std::mem::replace(&mut members.name, holder);
        if let Some(member) = members
            .fields
            .iter()
            .find(|field| field.name == crate::c_layout::UNION_BYTES_FIELD)
        {
            return Err(parse_error(
                member.span,
                format!(
                    "`extern \"C\"` union `{name}` cannot have a member named `{}`; that is the name of the field that holds the union's bytes",
                    crate::c_layout::UNION_BYTES_FIELD
                ),
            ));
        }
        let visible = if public { "public " } else { "" };
        let symbol = crate::ffi::REINTERPRET_SYMBOL;
        let mut class_text = format!(
            "{visible}class {name}:\n    {visible}bytes: list[uint8] = [0 for _ in range(0)]\n"
        );
        let mut items_text = String::new();
        for field in &members.fields {
            let member = &field.name;
            // A member that is a class crosses as itself. A scalar or an
            // array crosses as the one field of a class declared for it.
            let boxed = members.c_arrays.contains_key(member)
                || matches!(&field.ty.kind, TypeRefKind::Named { name, .. } if name == "fixed" || C_SCALAR_TYPE_NAMES.contains(&name.as_str()));
            let copy = if members.c_arrays.contains_key(member) {
                "[:]"
            } else {
                ""
            };
            let (read, stored, crossing) = if boxed {
                (
                    ".value",
                    format!("__{name}_box_{member}(value=value{copy})"),
                    format!("__{name}_box_{member}"),
                )
            } else {
                ("", "value".to_string(), "uint8".to_string())
            };
            class_text.push_str(&format!(
                "    @property\n    {visible}def {member}(self) -> uint8:\n        return __{name}_get_{member}(self){read}\n\
                 \x20   {visible}def from_{member}(value: uint8) -> {name}:\n        return __{name}_set_{member}({stored})\n"
            ));
            class_text.push_str(&format!(
                "    {visible}def __write_{member}(mut self, value: uint8) -> None:\n        updated = __{name}_set_{member}({stored})\n        for i in range(0):\n            self.bytes[i] = updated.bytes[i]\n"
            ));
            if boxed {
                items_text.push_str(&format!(
                    "extern \"C\" class __{name}_box_{member}:\n    value: uint8\n"
                ));
            }
            items_text.push_str(&format!(
                "extern \"C\" def __{name}_get_{member}(value: {name}) -> {crossing} symbol \"{symbol}\"\n\
                 extern \"C\" def __{name}_set_{member}(value: {crossing}) -> {name} symbol \"{symbol}\"\n"
            ));
        }
        // Each generated token takes the place of the `union` word, at a
        // column of its own.
        // A name that is reserved where the generated code puts it, such
        // as `view` or `__invariant__`, is reported at the union.
        let generated_error = |error: Diagnostic| {
            parse_error(
                keyword,
                format!(
                    "`extern \"C\"` union `{name}` cannot use these union or member names: {}",
                    error.message
                ),
            )
        };
        let mut tokens = lex(&format!("{class_text}{items_text}")).map_err(generated_error)?;
        for (index, token) in tokens.iter_mut().enumerate() {
            token.span = Span::new(
                keyword.line,
                keyword.column + (index + 1) * crate::diag::GENERATED_COLUMN_STRIDE,
            );
        }
        let generated = Parser::new(tokens)
            .parse_module()
            .map_err(generated_error)?;
        let mut union = None;
        for mut item in generated.items {
            match &mut item {
                Item::Class(class) if class.name == name => {
                    for (pair, member) in class.methods.chunks_mut(3).zip(&members.fields) {
                        pair[0].return_type = member.ty.clone();
                        pair[0].doc = member.doc.clone();
                        pair[1].params[0].ty = member.ty.clone();
                        pair[2].params[0].ty = member.ty.clone();
                    }
                    class.span = members.span;
                    class.doc = members.doc.take();
                    class.c_layout = true;
                    class.c_union = Some(members.name.clone());
                    union = Some(class.clone());
                    continue;
                }
                Item::ExternFunction(function) => {
                    let member = |prefix: &str| {
                        let member = function.name.strip_prefix(&format!("__{name}_{prefix}_"))?;
                        members.fields.iter().find(|field| field.name == member)
                    };
                    if let Some(member) = member("get") {
                        if !matches!(&function.return_type.kind, TypeRefKind::Named { name: to, .. } if to.starts_with("__"))
                        {
                            function.return_type = member.ty.clone();
                        }
                    }
                    if let Some(member) = member("set") {
                        if !matches!(&function.params[0].ty.kind, TypeRefKind::Named { name: from, .. } if from.starts_with("__"))
                        {
                            function.params[0].ty = member.ty.clone();
                        }
                    }
                }
                Item::Class(class) => {
                    let member =
                        class
                            .name
                            .strip_prefix(&format!("__{name}_box_"))
                            .and_then(|member| {
                                members.fields.iter().find(|field| field.name == member)
                            });
                    if let Some(member) = member {
                        class.fields[0].ty = member.ty.clone();
                        if let Some(lengths) = members.c_arrays.get(&member.name) {
                            class.c_arrays.insert("value".to_string(), lengths.clone());
                            class.copy = false;
                        }
                    }
                }
                _ => {}
            }
            self.generated_items.push(item);
        }
        self.generated_items.push(Item::Class(members));
        Ok(union.expect("the generated declarations hold the union's class"))
    }

    fn parse_enum(&mut self, public: bool) -> Result<EnumDecl> {
        let span = self.expect_keyword(TokenKind::KwEnum)?.span;
        let name = self.expect_identifier()?;
        let (type_params, type_param_bounds) = self.parse_optional_type_params(true)?;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        self.expect_simple(TokenKind::Indent)?;

        self.skip_newlines();
        let doc = self.take_docstring()?;
        let mut variants = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            self.reject_misplaced_docstring(
                "a string in an enum body must be the enum docstring; enum variants have no documentation",
            )?;
            variants.push(self.parse_enum_variant()?);
        }

        if variants.is_empty() {
            return Err(self.error_here("an enum must declare at least one variant"));
        }
        self.expect_simple(TokenKind::Dedent)?;

        Ok(EnumDecl {
            public,
            name,
            type_params,
            type_param_bounds,
            variants,
            span,
            doc,
        })
    }

    fn parse_enum_variant(&mut self) -> Result<EnumVariantDecl> {
        let span = self.current_span();
        let name = self.expect_identifier()?;
        let (payloads, named_payloads) = if self.eat_simple(&TokenKind::LParen).is_some() {
            let mut payloads = Vec::new();
            let mut saw_named = false;
            let mut saw_unnamed = false;
            loop {
                let field_span = self.current_span();
                let (field_name, field_ty) =
                    if matches!(self.current_kind(), TokenKind::Identifier(_))
                        && matches!(self.peek_kind(1), Some(TokenKind::Colon))
                    {
                        let field_name = self.expect_identifier()?;
                        self.expect_simple(TokenKind::Colon)?;
                        let field_ty = self.parse_type()?;
                        saw_named = true;
                        (Some(field_name), field_ty)
                    } else {
                        let field_ty = self.parse_type()?;
                        saw_unnamed = true;
                        (None, field_ty)
                    };
                payloads.push(EnumPayloadFieldDecl {
                    name: field_name,
                    ty: field_ty,
                    span: field_span,
                });
                if !self.eat_list_comma(&TokenKind::RParen) {
                    break;
                }
            }
            self.expect_simple(TokenKind::RParen)?;
            if saw_named && saw_unnamed {
                return Err(parse_error(
                    span,
                    "enum variant payloads must be either all named or all positional",
                ));
            }
            (payloads, saw_named)
        } else {
            (Vec::new(), false)
        };
        self.expect_newline()?;
        Ok(EnumVariantDecl {
            name,
            payloads,
            named_payloads,
            span,
        })
    }

    fn parse_field(&mut self) -> Result<FieldDecl> {
        let public = self.eat_simple(&TokenKind::KwPublic).is_some();
        let span = self.current_span();
        self.reject_view_field()?;
        let name = self.expect_identifier()?;
        self.expect_simple(TokenKind::Colon)?;
        self.reject_view_field()?;
        let ty = self.parse_type()?;
        if self.extern_fields {
            self.parse_field_width(&name, &ty)?;
        }
        // A field's refinement is about `self`, the field's value, and
        // becomes a class invariant about `self.name`.
        if let Some(mut refinement) = self.parse_refinement()? {
            if self.extern_fields {
                return Err(Diagnostic::coded_at(
                    "AU2160",
                    refinement.span,
                    "a field of an `extern \"C\"` class cannot have a refinement",
                ));
            }
            refinement = refinements::field_refinement(refinement, &name, span);
            self.refinements
                .push(refinements::clause(ContractKind::Invariant, refinement));
        }
        let default = if self.eat_simple(&TokenKind::Equal).is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        self.expect_newline()?;

        Ok(FieldDecl {
            public,
            name,
            ty,
            default,
            span,
            doc: None,
        })
    }

    fn reject_view_field(&self) -> Result<()> {
        if matches!(self.peek_kind(0), Some(TokenKind::Identifier(word)) if word == "view")
            && matches!(
                self.peek_kind(1),
                Some(TokenKind::Identifier(_)) | Some(TokenKind::KwMut)
            )
        {
            return Err(Diagnostic::coded_at(
                "AU2063",
                self.current_span(),
                "a class cannot store a view field",
            ));
        }
        Ok(())
    }

    /// Parses a group of `@expression` lines and the function or method
    /// they decorate. Comments and blank lines may sit inside the group.
    fn parse_decorated_declaration(
        &mut self,
        items: &mut Vec<Item>,
        constants: &mut Vec<ConstantDecl>,
        seen_statement: bool,
    ) -> Result<()> {
        let first = self.current_span();
        let decorators = self.parse_decorator_group()?;
        if !seen_statement
            && self.at_module_constant_start()
            && decorators
                .iter()
                .any(|d| crate::machine_attributes::attribute(d).is_some())
        {
            let mut constant = self.parse_module_constant()?;
            constant.placement = Some(Box::new(crate::machine_data::placement(&decorators)?));
            constants.push(constant);
            return Ok(());
        }
        let public = self.eat_simple(&TokenKind::KwPublic).is_some();
        let mut function = if self.at_keyword_def() {
            self.parse_function(public)?
        } else if self.at_export_def_start() {
            self.parse_export_function(public)?
        } else {
            return Err(misplaced_decorator_error(first));
        };
        let mut decorators = decorators;
        crate::proof_markers::take(&mut function, &mut decorators)?;
        self.attach_machine_attributes(&mut function, decorators)?;
        items.push(Item::Function(function));
        Ok(())
    }

    fn parse_decorated_function(&mut self, method: bool) -> Result<FunctionDecl> {
        let first = self.current_span();
        let decorators = self.parse_decorator_group()?;
        if let Some(machine) = decorators
            .iter()
            .find(|d| crate::machine_attributes::attribute(d).is_some())
        {
            return Err(Diagnostic::coded_at(
                "AU2095",
                machine.span,
                "machine attributes require a module-level declaration",
            ));
        }
        let public = self.eat_simple(&TokenKind::KwPublic).is_some();
        if !self.at_keyword_def() {
            if method {
                return Err(Diagnostic::coded_at(
                    "AU2047",
                    first,
                    "a method decorator must come directly before a method definition",
                ));
            }
            return Err(misplaced_decorator_error(first));
        }
        let mut function = self.parse_function_with_receiver(method, public)?;
        let mut decorators = decorators;
        crate::proof_markers::take(&mut function, &mut decorators)?;
        function.decorators = decorators;
        Ok(function)
    }

    fn parse_decorator_group(&mut self) -> Result<Vec<Decorator>> {
        let mut decorators = Vec::new();
        while self.at_simple(&TokenKind::At) {
            let at = self.expect_simple(TokenKind::At)?.span;
            if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "property") {
                return Err(property_target_error(at));
            }
            decorators.push(Decorator {
                expr: self.parse_expr()?,
                span: at,
                text: String::new(),
            });
            self.expect_newline()?;
            self.skip_newlines();
        }
        Ok(decorators)
    }

    /// Parses the reserved stand-alone `@property` marker.
    fn parse_property_marker(&mut self) -> Result<Span> {
        let span = self.expect_simple(TokenKind::At)?.span;
        let name = match self.current_kind() {
            TokenKind::Identifier(name) => name.clone(),
            _ => {
                return Err(unsupported_decorator_error(
                    span,
                    "a decorator must name `property`",
                ))
            }
        };
        self.bump();
        if name != "property" {
            return Err(unsupported_decorator_error(
                span,
                format!("decorator `@{name}` is not supported"),
            ));
        }
        if !self.at_simple(&TokenKind::Newline) {
            return Err(unsupported_decorator_error(
                self.current_span(),
                "`@property` takes no arguments and stands alone on its line",
            ));
        }
        self.expect_newline()?;
        self.skip_newlines();
        if self.at_simple(&TokenKind::At) && !self.at_proof_marker() {
            let second = self.parse_property_marker()?;
            return Err(Diagnostic::coded_at(
                "AU2044",
                second,
                "a method can be marked `@property` only once",
            ));
        }
        Ok(span)
    }

    /// Parses the method or function that follows an `@property` line.
    fn parse_marked_function(
        &mut self,
        property: Span,
        allow_receiver: bool,
        public: bool,
    ) -> Result<FunctionDecl> {
        // A property may carry proof markers on the lines below `@property`.
        let mut decorators = self.parse_proof_marker_lines()?;
        let public = public || self.eat_simple(&TokenKind::KwPublic).is_some();
        if !self.at_keyword_def() {
            return Err(property_target_error(property));
        }
        let mut function = self.parse_function_with_receiver(allow_receiver, public)?;
        crate::proof_markers::take(&mut function, &mut decorators)?;
        function.property = Some(property);
        Ok(function)
    }

    /// The `@trusted`, `@verified` and `@allow` lines at the cursor.
    fn parse_proof_marker_lines(&mut self) -> Result<Vec<Decorator>> {
        let mut decorators = Vec::new();
        while self.at_simple(&TokenKind::At) && self.at_proof_marker() {
            let at = self.expect_simple(TokenKind::At)?.span;
            decorators.push(Decorator {
                expr: self.parse_expr()?,
                span: at,
                text: String::new(),
            });
            self.expect_newline()?;
            self.skip_newlines();
        }
        Ok(decorators)
    }

    fn parse_function(&mut self, public: bool) -> Result<FunctionDecl> {
        self.parse_function_with_receiver(false, public)
    }

    fn parse_function_with_receiver(
        &mut self,
        allow_receiver: bool,
        public: bool,
    ) -> Result<FunctionDecl> {
        let span = self.expect_keyword(TokenKind::KwDef)?.span;
        let name = self.expect_identifier()?;
        let (type_params, type_param_bounds) = self.parse_optional_type_params(true)?;
        self.expect_simple(TokenKind::LParen)?;
        self.take_refinements();
        let (receiver, params) = self.parse_params(allow_receiver)?;
        self.expect_simple(TokenKind::RParen)?;
        let (return_type, view_return) = self.parse_return_annotation(span)?;
        let refined = self.take_refinements();
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let previous_view_return = self.current_function_returns_view;
        self.current_function_returns_view = view_return.is_some();
        let previous_ghosts = std::mem::take(&mut self.ghost_locals);
        let outer_examples = std::mem::take(&mut self.pending_examples);
        let body = self.parse_function_body();
        let examples = std::mem::replace(&mut self.pending_examples, outer_examples);
        self.ghost_locals = previous_ghosts;
        self.current_function_returns_view = previous_view_return;
        let (doc, contracts, mut body) = body?;
        self.add_example_functions(&name, examples);
        let contracts = with_refinements(refined, contracts);
        if body.is_empty() {
            // A body of only a docstring or clauses has no statements.
            if let Some(span) = contracts
                .last()
                .map(|clause| clause.span)
                .or(doc.as_ref().map(|doc| doc.span))
            {
                body.push(Stmt::Pass(crate::ast::PassStmt { span }));
            }
        }

        Ok(FunctionDecl {
            public,
            name,
            type_params,
            type_param_bounds,
            receiver,
            params,
            return_type,
            view_return,
            body,
            span,
            property: None,
            decorators: Vec::new(),
            proof: None,
            machine: None,
            doc,
            contracts,
            spec: false,
            lemma: false,
            opaque: false,
            allowed_lints: Vec::new(),
            export: None,
        })
    }

    fn parse_trait(&mut self, public: bool) -> Result<TraitDecl> {
        let span = self.expect_keyword(TokenKind::KwTrait)?.span;
        let name = self.expect_identifier()?;
        let (type_params, _) = self.parse_optional_type_params(false)?;
        self.expect_simple(TokenKind::Colon)?;
        let mut supertraits = Vec::new();
        if !self.at_simple(&TokenKind::Newline) {
            loop {
                supertraits.push(self.parse_type()?);
                if self.eat_simple(&TokenKind::Comma).is_none() {
                    break;
                }
            }
            self.expect_simple(TokenKind::Colon)?;
        }
        self.expect_newline()?;
        self.expect_simple(TokenKind::Indent)?;

        self.skip_newlines();
        let doc = self.take_docstring()?;
        let mut methods = Vec::new();
        let mut assoc_types: Vec<AssocTypeDecl> = Vec::new();
        let mut type_params = type_params;
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            if self.at_simple(&TokenKind::KwPass) {
                self.parse_pass_stmt()?;
                continue;
            }
            if self.at_assoc_type_start() {
                let assoc_span = self.bump().span;
                let assoc_name = self.expect_identifier()?;
                if !methods.is_empty() {
                    return Err(parse_error(
                        assoc_span,
                        "a trait declares its associated types before its methods",
                    ));
                }
                if assoc_types.iter().any(|assoc| assoc.name == assoc_name) {
                    return Err(parse_error(
                        assoc_span,
                        format!("associated type `{assoc_name}` is declared twice"),
                    ));
                }
                let mut bounds = Vec::new();
                if self.eat_simple(&TokenKind::Colon).is_some() {
                    loop {
                        bounds.push(self.parse_type()?);
                        if self.eat_simple(&TokenKind::Comma).is_none() {
                            break;
                        }
                    }
                }
                self.expect_statement_terminator()?;
                type_params.push(crate::ast::assoc_type_param_name(&assoc_name));
                assoc_types.push(AssocTypeDecl {
                    name: assoc_name,
                    bounds,
                    span: assoc_span,
                });
                continue;
            }
            self.reject_misplaced_docstring(
                "a string in a trait body must be the trait docstring or a method's first statement",
            )?;
            if self.at_simple(&TokenKind::At) {
                let property = self.parse_property_marker()?;
                if !self.at_keyword_def() {
                    return Err(property_target_error(property));
                }
                let mut method = self.parse_trait_method()?;
                method.property = Some(property);
                methods.push(method);
                continue;
            }
            methods.push(self.parse_trait_method()?);
        }

        self.expect_simple(TokenKind::Dedent)?;
        Ok(TraitDecl {
            public,
            name,
            type_params,
            supertraits,
            methods,
            span,
            doc,
            assoc_types,
        })
    }

    fn parse_impl(&mut self) -> Result<ImplDecl> {
        let span = self.expect_keyword(TokenKind::KwImpl)?.span;
        let (type_params, type_param_bounds) = self.parse_optional_type_params(true)?;
        let mut trait_name = self.expect_identifier()?;
        while self.eat_simple(&TokenKind::Dot).is_some() {
            trait_name.push('.');
            trait_name.push_str(&self.expect_identifier()?);
        }
        let mut trait_args = Vec::new();
        if self.eat_simple(&TokenKind::LBracket).is_some() {
            loop {
                trait_args.push(self.parse_type()?);
                if !self.eat_list_comma(&TokenKind::RBracket) {
                    break;
                }
            }
            self.expect_simple(TokenKind::RBracket)?;
        }
        self.expect_keyword(TokenKind::KwFor)?;
        let for_type = self.parse_type()?;
        let delegation = if matches!(self.peek_kind(0), Some(TokenKind::Identifier(name)) if name == "by")
        {
            self.bump();
            Some(self.expect_identifier_with_span()?)
        } else {
            None
        };
        if self.eat_simple(&TokenKind::Colon).is_none() {
            // `impl Trait for Type` with no body asks for derived methods.
            self.expect_statement_terminator()?;
            return Ok(ImplDecl {
                type_params,
                type_param_bounds,
                trait_name,
                trait_args,
                for_type,
                methods: Vec::new(),
                span,
                derived: delegation.is_none(),
                delegation,
                assoc_types: Vec::new(),
            });
        }
        self.expect_newline()?;
        self.expect_simple(TokenKind::Indent)?;

        let mut methods = Vec::new();
        let previous_assoc_types = std::mem::take(&mut self.impl_assoc_types);
        let body = self.parse_impl_body(&mut methods);
        let assoc_types = std::mem::replace(&mut self.impl_assoc_types, previous_assoc_types);
        body?;
        Ok(ImplDecl {
            type_params,
            type_param_bounds,
            trait_name,
            trait_args,
            for_type,
            methods,
            span,
            derived: false,
            delegation,
            assoc_types,
        })
    }

    /// The `type` lines and methods of an `impl` block, through its dedent.
    fn parse_impl_body(&mut self, methods: &mut Vec<FunctionDecl>) -> Result<()> {
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            if self.at_simple(&TokenKind::KwPass) {
                self.parse_pass_stmt()?;
                continue;
            }
            if self.at_assoc_type_start() {
                let assoc_span = self.bump().span;
                let name = self.expect_identifier()?;
                if !methods.is_empty() {
                    return Err(parse_error(
                        assoc_span,
                        "an implementation fixes its associated types before its methods",
                    ));
                }
                if self.impl_assoc_types.iter().any(|assoc| assoc.name == name) {
                    return Err(parse_error(
                        assoc_span,
                        format!("associated type `{name}` is fixed twice"),
                    ));
                }
                self.expect_simple(TokenKind::Equal)?;
                let target = self.parse_type()?;
                self.expect_statement_terminator()?;
                self.impl_assoc_types.push(AssocTypeBinding {
                    name,
                    target,
                    span: assoc_span,
                });
                continue;
            }
            self.reject_misplaced_docstring(
                "an implementation block has no documentation; document its methods instead",
            )?;
            if self.at_simple(&TokenKind::At) && !self.at_proof_marker() {
                let property = self.parse_property_marker()?;
                methods.push(self.parse_marked_function(property, true, false)?);
                continue;
            }
            if self.at_simple(&TokenKind::At) {
                methods.push(self.parse_marked_impl_method()?);
                continue;
            }
            methods.push(self.parse_function_with_receiver(true, false)?);
        }
        self.expect_simple(TokenKind::Dedent)?;
        Ok(())
    }

    /// `@trusted`, `@verified` or `@allow` at the start of a line: the proof
    /// markers an `impl` method may carry (ADR-0290).
    fn at_proof_marker(&self) -> bool {
        matches!(self.peek_kind(1), Some(TokenKind::Identifier(name))
            if name == "trusted" || name == "verified" || name == "allow")
    }

    /// An `impl` method under proof marker lines. A trait implementation
    /// cannot weaken the trait's `requires`, so `@trusted("reason")` is how
    /// a method whose body may trap, such as `Add for int64`, states that
    /// its run-time checks stay (ADR-0290). No other decorator is allowed.
    fn parse_marked_impl_method(&mut self) -> Result<FunctionDecl> {
        let mut decorators = self.parse_proof_marker_lines()?;
        if self.at_simple(&TokenKind::At) {
            let span = self.current_span();
            return Err(unsupported_decorator_error(
                span,
                "an implementation method takes only `@trusted`, `@verified` and `@allow` here",
            ));
        }
        let mut function = self.parse_function_with_receiver(true, false)?;
        crate::proof_markers::take(&mut function, &mut decorators)?;
        Ok(function)
    }

    /// `type Name` at the start of a line in a trait or `impl` body.
    fn at_assoc_type_start(&self) -> bool {
        matches!(self.peek_kind(0), Some(TokenKind::Identifier(name)) if name == "type")
            && matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
    }

    fn parse_trait_method(&mut self) -> Result<FunctionDecl> {
        let span = self.expect_keyword(TokenKind::KwDef)?.span;
        let name = self.expect_identifier()?;
        let (type_params, type_param_bounds) = self.parse_optional_type_params(true)?;
        self.expect_simple(TokenKind::LParen)?;
        self.take_refinements();
        let (receiver, params) = self.parse_params(true)?;
        self.expect_simple(TokenKind::RParen)?;
        let (return_type, view_return) = self.parse_return_annotation(span)?;
        let refined = self.take_refinements();
        // A body of only a docstring and clauses leaves the method
        // signature-only.
        let (doc, contracts, body) = if self.eat_simple(&TokenKind::Colon).is_some() {
            self.expect_newline()?;
            let previous_view_return = self.current_function_returns_view;
            self.current_function_returns_view = view_return.is_some();
            let previous_ghosts = std::mem::take(&mut self.ghost_locals);
            let body = self.parse_trait_method_body();
            self.ghost_locals = previous_ghosts;
            self.current_function_returns_view = previous_view_return;
            body?
        } else {
            self.expect_newline()?;
            (None, Vec::new(), Vec::new())
        };
        let contracts = with_refinements(refined, contracts);
        Ok(FunctionDecl {
            public: false,
            name,
            type_params,
            type_param_bounds,
            receiver,
            params,
            return_type,
            view_return,
            body,
            span,
            property: None,
            decorators: Vec::new(),
            proof: None,
            machine: None,
            doc,
            contracts,
            spec: false,
            lemma: false,
            opaque: false,
            allowed_lints: Vec::new(),
            export: None,
        })
    }

    fn parse_return_annotation(&mut self, span: Span) -> Result<(TypeRef, Option<ViewReturn>)> {
        if self.eat_simple(&TokenKind::Arrow).is_none() {
            return Ok((TypeRef::named("None", Vec::new(), false, span), None));
        }

        if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "view")
            && matches!(
                self.peek_kind(1),
                Some(
                    TokenKind::KwMut
                        | TokenKind::KwIndirect
                        | TokenKind::KwDef
                        | TokenKind::Identifier(_)
                        | TokenKind::LParen
                )
            )
        {
            let view_span = self.bump().span;
            let mutable = self.eat_simple(&TokenKind::KwMut).is_some();
            let return_type = self.parse_type()?;
            if self.eat_simple(&TokenKind::KwFrom).is_none() {
                return Err(parse_error(
                    self.current_span(),
                    "a view return type requires `from` and one receiver or parameter origin",
                ));
            }
            let origin = self.expect_identifier()?;
            return Ok((
                return_type,
                Some(ViewReturn {
                    mutable,
                    origin,
                    span: view_span,
                }),
            ));
        }

        self.shape_site = true;
        let return_type = self.parse_type();
        self.shape_site = false;
        let mut return_type = return_type?;
        self.take_tensor_shape("result", ContractKind::Ensures, &mut return_type);
        self.parse_signature_refinement(ContractKind::Ensures)?;
        Ok((return_type, None))
    }

    fn parse_optional_type_params(&mut self, allow_bounds: bool) -> Result<ParsedTypeParams> {
        let mut type_params = Vec::new();
        let mut bounds = TypeParamBounds::new();
        if self.eat_simple(&TokenKind::LBracket).is_none() {
            return Ok((type_params, bounds));
        }

        loop {
            let name = self.expect_identifier()?;
            let mut param_bounds = Vec::new();
            if allow_bounds && self.eat_simple(&TokenKind::Colon).is_some() {
                loop {
                    param_bounds.push(self.parse_type()?);
                    if self.eat_simple(&TokenKind::Plus).is_none() {
                        break;
                    }
                }
            }
            type_params.push(name);
            if !param_bounds.is_empty() {
                bounds.insert(type_params.last().unwrap().clone(), param_bounds);
            }
            if !self.eat_list_comma(&TokenKind::RBracket) {
                break;
            }
        }

        self.expect_simple(TokenKind::RBracket)?;
        Ok((type_params, bounds))
    }

    fn parse_params(&mut self, allow_receiver: bool) -> Result<(Option<ReceiverKind>, Vec<Param>)> {
        let mut receiver = None;
        let mut params = Vec::new();
        let mut keyword_only = false;

        if self.at_simple(&TokenKind::RParen) {
            return Ok((receiver, params));
        }

        loop {
            if self.parse_keyword_boundary(&mut keyword_only, &TokenKind::RParen)? {
                continue;
            }
            if allow_receiver && receiver.is_none() && !keyword_only {
                if self.at_typed_receiver_start() {
                    return Err(Diagnostic::coded_at(
                        "AU3004",
                        self.current_span(),
                        "`self: Type` is not a method receiver; use `self` for shared access, `own self` to consume, or `mut self` to mutate",
                    ));
                }

                if self.at_mut_receiver_start() {
                    if !params.is_empty() {
                        return Err(parse_error(
                            self.current_span(),
                            "method receiver must be the first parameter",
                        ));
                    }
                    self.bump();
                    self.expect_identifier()?;
                    receiver = Some(ReceiverKind::BorrowMut);
                    if !self.eat_list_comma(&TokenKind::RParen) {
                        break;
                    }
                    continue;
                }

                if self.at_own_receiver_start() {
                    if !params.is_empty() {
                        return Err(parse_error(
                            self.current_span(),
                            "method receiver must be the first parameter",
                        ));
                    }
                    self.bump();
                    self.expect_identifier()?;
                    receiver = Some(ReceiverKind::Value);
                    if !self.eat_list_comma(&TokenKind::RParen) {
                        break;
                    }
                    continue;
                }

                if self.at_value_receiver_start() {
                    if !params.is_empty() {
                        return Err(parse_error(
                            self.current_span(),
                            "method receiver must be the first parameter",
                        ));
                    }
                    self.bump();
                    receiver = Some(ReceiverKind::Borrow);
                    if !self.eat_list_comma(&TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
            }

            let span = self.current_span();
            if self.at_simple(&TokenKind::KwOwn) {
                return Err(parse_error(
                    self.current_span(),
                    "ordinary owned parameters must be written as `name: own Type`",
                ));
            }
            let mut mode = ParamMode::Default;
            let name = self.expect_identifier()?;
            self.expect_simple(TokenKind::Colon)?;
            if self.eat_simple(&TokenKind::KwOwn).is_some() {
                mode = ParamMode::Own;
            } else if self.eat_simple(&TokenKind::KwMut).is_some() {
                mode = ParamMode::BorrowMut;
            }
            self.shape_site = true;
            let ty = self.parse_type();
            self.shape_site = false;
            let mut ty = ty?;
            self.take_tensor_shape(&name, ContractKind::Requires, &mut ty);
            self.signature_params.push(name.clone());
            self.parse_signature_refinement(ContractKind::Requires)?;
            let default = if self.eat_simple(&TokenKind::Equal).is_some() {
                Some(self.parse_expr()?)
            } else {
                None
            };
            params.push(Param {
                name,
                mode,
                ty,
                default,
                keyword_only,
                span,
            });

            if !self.eat_list_comma(&TokenKind::RParen) {
                break;
            }
        }

        Ok((receiver, params))
    }

    fn parse_keyword_boundary(&mut self, keyword_only: &mut bool, end: &TokenKind) -> Result<bool> {
        let Some(star) = self.eat_simple(&TokenKind::Star) else {
            return Ok(false);
        };
        if *keyword_only {
            return Err(parse_error(
                star.span,
                "only one '*' keyword-only boundary is allowed",
            ));
        }
        *keyword_only = true;
        if self.eat_simple(&TokenKind::Comma).is_none() || self.at_simple(end) {
            return Err(parse_error(
                star.span,
                "expected a named parameter after '*'",
            ));
        }
        Ok(true)
    }

    fn at_mut_receiver_start(&self) -> bool {
        matches!(
            (
                self.current_kind(),
                self.peek_kind_at(self.index + 1),
                self.peek_kind_at(self.index + 2),
            ),
            (TokenKind::KwMut, Some(TokenKind::Identifier(name)), next)
                if name == "self" && !matches!(next, Some(TokenKind::Colon))
        )
    }

    fn at_own_receiver_start(&self) -> bool {
        matches!(
            (
                self.current_kind(),
                self.peek_kind_at(self.index + 1),
                self.peek_kind_at(self.index + 2),
            ),
            (TokenKind::KwOwn, Some(TokenKind::Identifier(name)), next)
                if name == "self" && !matches!(next, Some(TokenKind::Colon))
        )
    }

    fn at_typed_receiver_start(&self) -> bool {
        matches!(
            (self.current_kind(), self.peek_kind_at(self.index + 1)),
            (TokenKind::Identifier(name), Some(TokenKind::Colon)) if name == "self"
        )
    }

    fn at_value_receiver_start(&self) -> bool {
        matches!(
            (self.current_kind(), self.peek_kind_at(self.index + 1)),
            (TokenKind::Identifier(name), next) if name == "self" && !matches!(next, Some(TokenKind::Colon))
        )
    }

    fn parse_stmt(&mut self) -> Result<Stmt> {
        if let TokenKind::Identifier(keyword) = self.current_kind() {
            if matches!(keyword.as_str(), "const" | "let" | "var")
                && matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
                && matches!(self.peek_kind(2), Some(TokenKind::Equal | TokenKind::Colon))
            {
                return Err(Diagnostic::coded_at(
                    "AU1101",
                    self.current_span(),
                    format!("Aura has no `{keyword}` keyword"),
                )
                .with_help(
                    "write the binding as `name = value`: it is immutable unless declared `mut name = value`, and a binding above the first top-level statement is a module constant",
                ));
            }
        }
        self.enter_recursion("statement")?;
        let result = self.parse_stmt_inner();
        self.exit_recursion();
        if let Ok(Stmt::Expr(stmt)) = &result {
            if crate::inline_asm::is_asm(&stmt.expr) {
                self.asm_spans.push(stmt.span);
            }
        }
        result
    }

    fn parse_stmt_inner(&mut self) -> Result<Stmt> {
        if self.at_simple(&TokenKind::KwDef) {
            return self.parse_local_function();
        }
        if let Some(kind) = self.at_contract_clause() {
            return Err(misplaced_contract_error(self.current_span(), kind));
        }
        if self.at_simple(&TokenKind::At) {
            let property = self.parse_property_marker()?;
            return Err(property_target_error(property));
        }
        if self.at_type_alias_start() {
            return Err(parse_error(
                self.current_span(),
                "type aliases are only allowed at module scope",
            ));
        }
        if self.at_simple(&TokenKind::KwTry) && matches!(self.peek_kind(1), Some(TokenKind::Colon))
        {
            Err(Diagnostic::coded_at(
                "AU2005",
                self.current_span(),
                "`try`/`except` is not supported; use `Result` with `match` today",
            ))
        } else if self.at_simple(&TokenKind::KwReturn) {
            self.parse_return_stmt()
        } else if self.at_yield_stmt() {
            self.parse_yield_stmt()
        } else if self.at_simple(&TokenKind::KwAssert) {
            self.parse_assert_stmt()
        } else if self.at_simple(&TokenKind::KwPass) {
            self.parse_pass_stmt()
        } else if self.at_simple(&TokenKind::KwIf) {
            self.parse_if_stmt()
        } else if self.at_simple(&TokenKind::KwMatch) {
            self.parse_match_stmt()
        } else if self.at_simple(&TokenKind::KwFor) {
            self.parse_for_stmt()
        } else if self.at_simple(&TokenKind::KwWith) {
            self.parse_with_stmt()
        } else if self.at_simple(&TokenKind::KwWhile) {
            self.parse_while_stmt()
        } else if self.at_simple(&TokenKind::KwBreak) {
            self.parse_break_stmt()
        } else if self.at_simple(&TokenKind::KwContinue) {
            self.parse_continue_stmt()
        } else if self.is_view_binding_stmt() {
            self.parse_view_stmt()
        } else if self.at_simple(&TokenKind::Star) || self.is_destructure_assignment_stmt() {
            self.parse_destructure_stmt()
        } else if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "_")
            && matches!(self.peek_kind(1), Some(TokenKind::Equal))
        {
            self.parse_discard_stmt()
        } else if self.at_todo_stmt() {
            self.parse_todo_stmt()
        } else if self.at_calc_stmt() {
            self.parse_calc_stmt()
        } else if self.at_reveal_stmt() {
            self.parse_reveal_stmt()
        } else if self.at_ghost_stmt() {
            self.parse_ghost_stmt()
        } else if self.is_assignment_stmt() {
            let stmt = self.parse_assign()?;
            if let AssignTarget::Name(name) = &stmt.target {
                if self.ghost_locals.contains(name) {
                    return Err(Diagnostic::coded_at(
                        "AU2048",
                        stmt.span,
                        format!(
                            "`{name}` is a `ghost` local; only `ghost {name} = value` may change it"
                        ),
                    ));
                }
            }
            Ok(Stmt::Assign(stmt))
        } else {
            self.parse_expr_stmt()
        }
    }

    fn parse_return_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwReturn)?.span;
        let view = if self.current_function_returns_view
            && matches!(self.current_kind(), TokenKind::Identifier(name) if name == "view")
            && !matches!(self.peek_kind(1), Some(TokenKind::Newline | TokenKind::Eof))
        {
            self.bump();
            Some(if self.eat_simple(&TokenKind::KwMut).is_some() {
                ViewKind::Mutable
            } else {
                ViewKind::Shared
            })
        } else {
            None
        };
        let value = if self.at_simple(&TokenKind::Newline) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect_statement_terminator()?;
        Ok(Stmt::Return(ReturnStmt { value, view, span }))
    }

    fn is_view_binding_stmt(&self) -> bool {
        if !matches!(self.current_kind(), TokenKind::Identifier(name) if name == "view") {
            return false;
        }
        matches!(
            (self.peek_kind(1), self.peek_kind(2), self.peek_kind(3)),
            (Some(TokenKind::Identifier(_)), Some(TokenKind::Equal), _)
                | (
                    Some(TokenKind::KwMut),
                    Some(TokenKind::Identifier(_)),
                    Some(TokenKind::Equal)
                )
        )
    }

    fn parse_view_stmt(&mut self) -> Result<Stmt> {
        let span = self.bump().span;
        let mutable = self.eat_simple(&TokenKind::KwMut).is_some();
        let name = self.expect_identifier()?;
        self.expect_simple(TokenKind::Equal)?;
        let source = self.parse_expr()?;
        self.expect_statement_terminator()?;
        Ok(Stmt::View(ViewStmt {
            name,
            mutable,
            source,
            span,
        }))
    }

    /// Whether a `ghost` local's assignment starts here: `ghost` before a
    /// name, or before `mut`.
    /// `todo` alone on a line: a stub body (ADR-0221).
    fn at_todo_stmt(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == "todo")
            && matches!(
                self.peek_kind(1),
                Some(TokenKind::Newline | TokenKind::Eof | TokenKind::Dedent) | None
            )
    }

    /// A `todo` stub stops the run when reached. It lowers to
    /// `assert False, TODO_MESSAGE`, marked so the checker treats it as the
    /// end of every path and the verifier reports the function as
    /// runtime-checked.
    fn parse_todo_stmt(&mut self) -> Result<Stmt> {
        let span = self.bump().span;
        self.expect_statement_terminator()?;
        Ok(Stmt::Assert(AssertStmt {
            condition: Expr {
                kind: ExprKind::Bool(false),
                span,
            },
            message: Some(Expr {
                kind: ExprKind::String(crate::ast::TODO_MESSAGE.to_string()),
                span,
            }),
            span,
            clause: None,
            todo: true,
            by: None,
            proof_only: false,
            reveals: Vec::new(),
        }))
    }

    fn at_ghost_stmt(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == "ghost")
            && match self.peek_kind(1) {
                Some(TokenKind::KwMut) => true,
                Some(TokenKind::Identifier(_)) => !matches!(
                    self.peek_kind(2),
                    Some(TokenKind::Newline | TokenKind::Eof | TokenKind::LParen | TokenKind::Dot)
                ),
                _ => false,
            }
    }

    /// `ghost [mut] name[: T] = value`: a local only the verifier reads. It
    /// is named `ghost <name>`, which no source name can collide with.
    fn parse_ghost_stmt(&mut self) -> Result<Stmt> {
        let ghost_span = self.bump().span;
        let mut stmt = self.parse_assign()?;
        let AssignTarget::Name(name) = &stmt.target else {
            return Err(Diagnostic::coded_at(
                "AU2048",
                ghost_span,
                "`ghost` declares a local: write `ghost name = value`",
            ));
        };
        let name = name.clone();
        self.rename_ghost_reads(&mut stmt.value);
        self.ghost_locals.insert(name.clone());
        stmt.target = AssignTarget::Name(ghost_name(&name));
        stmt.span = ghost_span;
        Ok(Stmt::Assign(stmt))
    }

    fn parse_assert_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwAssert)?.span;
        let mut condition = self.parse_non_tuple_expr()?;
        self.rename_ghost_reads(&mut condition);
        let mut by = self.parse_by_hints()?;
        let message = if by.is_none() && self.eat_simple(&TokenKind::Comma).is_some() {
            let message = self.parse_non_tuple_expr()?;
            by = self.parse_by_hints()?;
            Some(message)
        } else {
            None
        };
        self.expect_statement_terminator()?;
        Ok(Stmt::Assert(AssertStmt {
            condition,
            message,
            span,
            clause: None,
            todo: false,
            // A check with hints is a proof step: only the verifier
            // performs it, as nothing the hints do runs (ADR-0241).
            proof_only: by.is_some(),
            by,
            reveals: Vec::new(),
        }))
    }

    fn parse_assign(&mut self) -> Result<AssignStmt> {
        let mutable = self.eat_simple(&TokenKind::KwMut).is_some();
        let span = self.current_span();
        let target = self.parse_assign_target()?;
        let member_span =
            matches!(target, AssignTarget::Member { .. }).then(|| self.tokens[self.index - 1].span);
        let annotation = if matches!(target, AssignTarget::Name(_))
            && self.eat_simple(&TokenKind::Colon).is_some()
        {
            Some(self.parse_type()?)
        } else {
            None
        };
        let op = self.parse_assignment_operator()?;
        let value = self.parse_expr()?;
        self.expect_statement_terminator()?;

        Ok(AssignStmt {
            member_span,
            mutable,
            target,
            annotation,
            op,
            value,
            span,
        })
    }

    fn parse_destructure_stmt(&mut self) -> Result<Stmt> {
        if self.eat_simple(&TokenKind::KwMut).is_some() {
            return Err(parse_error(
                self.current_span(),
                "`mut` destructuring is not supported yet; bind the tuple first and mutate named values explicitly",
            ));
        }

        let span = self.current_span();
        let target = self.parse_binding_target_sequence(false)?;
        self.reject_duplicate_binding_names(&target)?;

        if !self.at_simple(&TokenKind::Equal) {
            if self.is_assignment_operator_kind(Some(self.current_kind())) {
                return Err(parse_error(
                    self.current_span(),
                    "destructuring only supports plain `=`; compound assignment requires a single assignable place",
                ));
            }
            return Err(parse_error(
                self.current_span(),
                "expected `=` after destructuring target",
            ));
        }
        self.bump();

        let value = self.parse_expr()?;
        self.expect_statement_terminator()?;
        Ok(Stmt::Destructure(DestructureStmt {
            target,
            value,
            span,
        }))
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwIf)?.span;
        let mut branches = Vec::new();
        let condition = self.parse_expr()?;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let body = self.parse_block()?;
        branches.push(IfBranch {
            condition,
            body,
            span,
        });

        while self.at_simple(&TokenKind::KwElif) {
            let branch_span = self.expect_keyword(TokenKind::KwElif)?.span;
            let condition = self.parse_expr()?;
            self.expect_simple(TokenKind::Colon)?;
            self.expect_newline()?;
            let body = self.parse_block()?;
            branches.push(IfBranch {
                condition,
                body,
                span: branch_span,
            });
        }

        let else_body = if self.at_simple(&TokenKind::KwElse) {
            self.bump();
            self.expect_simple(TokenKind::Colon)?;
            self.expect_newline()?;
            Some(self.parse_block()?)
        } else {
            None
        };

        Ok(Stmt::If(IfStmt {
            branches,
            else_body,
            span,
        }))
    }

    fn parse_match_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwMatch)?.span;
        let capability = self.parse_match_capability()?;
        let scrutinee = self.parse_expr()?;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        self.expect_simple(TokenKind::Indent)?;

        let mut arms = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            arms.push(self.parse_match_arm()?);
        }

        self.expect_simple(TokenKind::Dedent)?;

        Ok(Stmt::Match(MatchStmt {
            scrutinee,
            capability,
            arms,
            span,
        }))
    }

    fn parse_for_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwFor)?.span;
        let target = self.parse_binding_target_sequence(false)?;
        self.reject_duplicate_binding_names(&target)?;
        self.expect_simple(TokenKind::KwIn)?;
        let borrow_mode = self.parse_optional_for_mode()?;
        let iterable = self.parse_expr()?;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let (contracts, body) = self.parse_loop_block()?;
        Ok(Stmt::For(ForStmt {
            target,
            iterable,
            borrow_mode,
            contracts,
            body,
            span,
        }))
    }

    /// Parses `with item, item, ...:`. A header with several items is sugar
    /// for nested single-item statements: each later item becomes the only
    /// statement of the previous item's body and keeps its own span.
    fn parse_with_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwWith)?.span;
        // Each further item nests the rest in one more `with` statement, so
        // it counts against the recursion limit like a nested block.
        let depth = self.recursion_depth;
        let parsed = self.parse_with_items_and_body(span);
        self.recursion_depth = depth;
        let (mut items, mut body) = parsed?;
        while let Some((binding, value, span)) = items.pop() {
            body = vec![Stmt::With(WithStmt {
                binding,
                value,
                body,
                span,
            })];
        }
        Ok(body.pop().expect("a with header has at least one item"))
    }

    #[allow(clippy::type_complexity)]
    fn parse_with_items_and_body(
        &mut self,
        span: Span,
    ) -> Result<(Vec<(String, Expr, Span)>, Vec<Stmt>)> {
        let mut items = vec![self.parse_with_item(span)?];
        while !self.at_simple(&TokenKind::Colon) {
            if self.eat_simple(&TokenKind::Comma).is_none() {
                return Err(self.error_here("expected ',' or ':' after with item"));
            }
            if self.at_simple(&TokenKind::Colon) {
                return Err(self.error_here("expected a with item after ','"));
            }
            self.enter_recursion("with item")?;
            let item_span = self.current_span();
            items.push(self.parse_with_item(item_span)?);
        }
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let body = self.parse_block()?;
        Ok((items, body))
    }

    fn parse_with_item(&mut self, span: Span) -> Result<(String, Expr, Span)> {
        if matches!(self.current_kind(), TokenKind::Identifier(_))
            && matches!(self.peek_kind(1), Some(TokenKind::Equal))
        {
            let binding = self.expect_identifier()?;
            self.expect_simple(TokenKind::Equal)?;
            let value = self.parse_expr()?;
            Ok((binding, value, span))
        } else {
            let value = self.parse_expr()?;
            if self.eat_simple(&TokenKind::KwAs).is_none() {
                return Err(self.error_here(
                    "expected `as name` after a with item, or write the item as `name = value`",
                ));
            }
            let binding = self.expect_identifier()?;
            Ok((binding, value, span))
        }
    }

    fn parse_match_arm(&mut self) -> Result<MatchArm> {
        let span = self.expect_keyword(TokenKind::KwCase)?.span;
        let pattern = self.parse_pattern()?;
        validate_rest_patterns(&pattern, false)?;
        let guard = if self.eat_simple(&TokenKind::KwIf).is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let body = self.parse_block()?;
        Ok(MatchArm {
            pattern,
            guard,
            body,
            span,
        })
    }

    fn parse_match_expr_arm(&mut self) -> Result<MatchExprArm> {
        let span = self.expect_keyword(TokenKind::KwCase)?.span;
        let pattern = self.parse_pattern()?;
        validate_rest_patterns(&pattern, false)?;
        let guard = if self.eat_simple(&TokenKind::KwIf).is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        self.expect_simple(TokenKind::Colon)?;
        let value = if self.at_simple(&TokenKind::Newline) {
            self.expect_newline()?;
            self.expect_simple(TokenKind::Indent)?;
            let value = self.parse_expr()?;
            self.expect_statement_terminator()?;
            self.expect_simple(TokenKind::Dedent)?;
            value
        } else {
            let value = self.parse_expr()?;
            self.expect_match_expr_arm_terminator()?;
            value
        };
        Ok(MatchExprArm {
            pattern,
            guard,
            value,
            span,
        })
    }

    fn parse_pattern(&mut self) -> Result<Pattern> {
        self.enter_recursion("pattern")?;
        let result = self.parse_or_pattern();
        self.exit_recursion();
        result
    }

    fn parse_or_pattern(&mut self) -> Result<Pattern> {
        let first = self.parse_pattern_inner()?;
        if self.eat_simple(&TokenKind::Pipe).is_none() {
            return Ok(first);
        }
        let span = pattern_span(&first);
        let mut alternatives = vec![first];
        loop {
            if matches!(
                self.current_kind(),
                TokenKind::Colon
                    | TokenKind::Comma
                    | TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::KwIf
            ) {
                return Err(parse_error(
                    self.current_span(),
                    "or-pattern requires a pattern after `|`",
                ));
            }
            alternatives.push(self.parse_pattern_inner()?);
            if self.eat_simple(&TokenKind::Pipe).is_none() {
                break;
            }
        }
        Ok(Pattern::Or(crate::ast::OrPattern { alternatives, span }))
    }

    fn at_type_pattern(&self) -> bool {
        let mut depth = 0usize;
        let function_type = self.at_simple(&TokenKind::KwDef);
        for token in &self.tokens[self.index..] {
            match &token.kind {
                TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RParen | TokenKind::RBracket if depth > 0 => depth -= 1,
                TokenKind::KwAs if depth == 0 => return true,
                TokenKind::Pipe if depth == 0 && !function_type => return false,
                TokenKind::Comma
                | TokenKind::Colon
                | TokenKind::KwIf
                | TokenKind::RParen
                | TokenKind::RBracket
                    if depth == 0 =>
                {
                    return false
                }
                TokenKind::Newline | TokenKind::Eof => return false,
                _ => {}
            }
        }
        false
    }

    fn parse_pattern_inner(&mut self) -> Result<Pattern> {
        let span = self.current_span();
        if self.at_type_pattern() {
            let ty = self.parse_type()?;
            self.expect_simple(TokenKind::KwAs)?;
            let binding_span = self.current_span();
            let name = self.expect_identifier()?;
            return Ok(Pattern::Type(crate::ast::TypePattern {
                ty,
                binding: BindingPattern {
                    name,
                    span: binding_span,
                },
                span,
            }));
        }
        if self.eat_simple(&TokenKind::Star).is_some() {
            let name_span = self.current_span();
            let name = self.expect_identifier().map_err(|_| {
                parse_error(
                    name_span,
                    "a rest pattern is `*name` or `*_`; expected a name after `*`",
                )
            })?;
            return Ok(Pattern::Rest(RestPattern {
                name: (name != "_").then_some(name),
                span,
            }));
        }
        if self.eat_simple(&TokenKind::LBracket).is_some() {
            let mut elements = Vec::new();
            if !self.at_simple(&TokenKind::RBracket) {
                loop {
                    elements.push(self.parse_pattern()?);
                    if !self.eat_list_comma(&TokenKind::RBracket) {
                        break;
                    }
                }
            }
            self.expect_simple(TokenKind::RBracket)?;
            return Ok(Pattern::Sequence(SequencePattern { elements, span }));
        }
        if self.eat_simple(&TokenKind::LParen).is_some() {
            if self.at_simple(&TokenKind::RParen) {
                return Err(parse_error(span, "empty tuple patterns are not supported"));
            }

            let first = self.parse_pattern()?;
            if self.eat_simple(&TokenKind::Comma).is_none() {
                self.expect_simple(TokenKind::RParen)?;
                return Ok(first);
            }

            let mut elements = vec![first];
            if self.eat_simple(&TokenKind::RParen).is_some() {
                return Ok(Pattern::Tuple(TuplePattern { elements, span }));
            }

            loop {
                elements.push(self.parse_pattern()?);
                if !self.eat_list_comma(&TokenKind::RParen) {
                    break;
                }
            }
            self.expect_simple(TokenKind::RParen)?;
            return Ok(Pattern::Tuple(TuplePattern { elements, span }));
        }

        if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "_") {
            self.bump();
            return Ok(Pattern::Wildcard(span));
        }
        match self.current_kind().clone() {
            TokenKind::BoolLiteral(value) => {
                self.bump();
                return Ok(Pattern::Literal(LiteralPattern {
                    kind: LiteralPatternKind::Bool(value),
                    span,
                }));
            }
            TokenKind::StringLiteral(value) | TokenKind::TripleStringLiteral(value) => {
                self.bump();
                return Ok(Pattern::Literal(LiteralPattern {
                    kind: LiteralPatternKind::String(value),
                    span,
                }));
            }
            TokenKind::FloatLiteral(value) => {
                self.bump();
                return Ok(Pattern::Literal(LiteralPattern {
                    kind: LiteralPatternKind::Float(value),
                    span,
                }));
            }
            TokenKind::IntLiteral(value) => {
                self.bump();
                return Ok(Pattern::Literal(LiteralPattern {
                    kind: LiteralPatternKind::Int(IntegerValue::from_literal(value)),
                    span,
                }));
            }
            TokenKind::Minus => {
                let minus = self.bump();
                let kind = match self.current_kind().clone() {
                    TokenKind::IntLiteral(value) => {
                        self.bump();
                        let negative = match IntegerValue::from_literal(value).checked_neg() {
                            Some(value) => value,
                            None => {
                                return Err(parse_error(
                                    minus.span,
                                    "negative integer literal in pattern is outside the supported range",
                                ));
                            }
                        };
                        LiteralPatternKind::Int(negative)
                    }
                    TokenKind::FloatLiteral(value) => {
                        self.bump();
                        LiteralPatternKind::Float(-value)
                    }
                    _ => {
                        return Err(parse_error(
                            minus.span,
                            "match patterns currently support enum variants, `_`, and boolean/string/integer/float literals",
                        ));
                    }
                };
                return Ok(Pattern::Literal(LiteralPattern {
                    kind,
                    span: minus.span,
                }));
            }
            _ => {}
        }
        if !matches!(self.current_kind(), TokenKind::Identifier(_)) {
            return Err(parse_error(
                span,
                "match patterns currently support enum variants, `_`, and boolean/string/integer/float literals",
            ));
        }
        let mut segments = vec![self.expect_identifier()?];
        while self.eat_simple(&TokenKind::Dot).is_some() {
            segments.push(self.expect_identifier()?);
        }
        if segments.len() == 1
            && !matches!(self.current_kind(), TokenKind::LParen)
            && segments[0]
                .chars()
                .next()
                .is_some_and(|ch| ch == '_' || ch.is_ascii_lowercase())
        {
            return Ok(Pattern::Binding(BindingPattern {
                name: segments.remove(0),
                span,
            }));
        }
        if self.at_simple(&TokenKind::LParen)
            && (matches!(self.peek_kind(1), Some(TokenKind::RParen))
                || (matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
                    && matches!(self.peek_kind(2), Some(TokenKind::Equal))))
        {
            return self.parse_class_pattern(segments.join("."), span);
        }
        let variant_name = segments
            .pop()
            .expect("pattern should contain a variant segment");
        let enum_name = if segments.is_empty() {
            None
        } else {
            Some(segments.join("."))
        };
        let subpatterns = if self.eat_simple(&TokenKind::LParen).is_some() {
            let mut subpatterns = Vec::new();
            if !self.at_simple(&TokenKind::RParen) {
                loop {
                    if matches!(self.current_kind(), TokenKind::Identifier(_))
                        && matches!(self.peek_kind(1), Some(TokenKind::Equal))
                    {
                        return Err(Diagnostic::coded_at(
                            "AU2040",
                            self.current_span(),
                            "a pattern cannot mix positional and keyword subpatterns; a class pattern takes only `field=pattern` subpatterns",
                        ));
                    }
                    subpatterns.push(self.parse_pattern()?);
                    if !self.eat_list_comma(&TokenKind::RParen) {
                        break;
                    }
                }
            }
            self.expect_simple(TokenKind::RParen)?;
            subpatterns
        } else {
            Vec::new()
        };
        Ok(Pattern::Variant(VariantPattern {
            enum_name,
            variant_name,
            subpatterns,
            span,
        }))
    }

    /// `Name(field=pattern, ...)` after the class path and before `(`.
    fn parse_class_pattern(&mut self, class_name: String, span: Span) -> Result<Pattern> {
        self.expect_simple(TokenKind::LParen)?;
        let mut fields = Vec::new();
        while !self.at_simple(&TokenKind::RParen) {
            let name_span = self.current_span();
            if !(matches!(self.current_kind(), TokenKind::Identifier(_))
                && matches!(self.peek_kind(1), Some(TokenKind::Equal)))
            {
                return Err(Diagnostic::coded_at(
                    "AU2040",
                    name_span,
                    format!(
                        "class pattern `{class_name}` takes only keyword field subpatterns; write `field=pattern`"
                    ),
                ));
            }
            let name = self.expect_identifier()?;
            self.expect_simple(TokenKind::Equal)?;
            let pattern = self.parse_pattern()?;
            fields.push(ClassPatternField {
                name,
                name_span,
                pattern,
            });
            if !self.eat_list_comma(&TokenKind::RParen) {
                break;
            }
        }
        self.expect_simple(TokenKind::RParen)?;
        Ok(Pattern::Class(ClassPattern {
            class_name,
            fields,
            span,
        }))
    }

    fn parse_while_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwWhile)?.span;
        let condition = self.parse_expr()?;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let (contracts, body) = self.parse_loop_block()?;
        Ok(Stmt::While(WhileStmt {
            condition,
            contracts,
            body,
            span,
        }))
    }

    fn parse_break_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwBreak)?.span;
        self.expect_newline()?;
        Ok(Stmt::Break(BreakStmt { span }))
    }

    fn parse_continue_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwContinue)?.span;
        self.expect_newline()?;
        Ok(Stmt::Continue(ContinueStmt { span }))
    }

    fn parse_pass_stmt(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwPass)?.span;
        self.expect_newline()?;
        Ok(Stmt::Pass(crate::ast::PassStmt { span }))
    }

    fn parse_expr_stmt(&mut self) -> Result<Stmt> {
        let span = self.current_span();
        let expr = self.parse_expr()?;
        self.expect_statement_terminator()?;
        Ok(Stmt::Expr(ExprStmt {
            expr,
            span,
            discarded: false,
        }))
    }

    /// `_ = expr` evaluates `expr` and drops its value on purpose.
    fn parse_discard_stmt(&mut self) -> Result<Stmt> {
        let span = self.current_span();
        self.bump();
        self.expect_simple(TokenKind::Equal)?;
        let expr = self.parse_expr()?;
        self.expect_statement_terminator()?;
        Ok(Stmt::Expr(ExprStmt {
            expr,
            span,
            discarded: true,
        }))
    }

    /// Parses a function body: an optional docstring, then the `requires`
    /// and `ensures` clauses, then the statements.
    fn parse_function_body(
        &mut self,
    ) -> Result<(Option<DocString>, Vec<ContractClause>, Vec<Stmt>)> {
        self.expect_simple(TokenKind::Indent)?;
        self.skip_newlines();
        let doc = self.take_docstring()?;
        let contracts = self.parse_contract_clauses(ClauseContext::Function)?;
        let mut body = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            let start = self.index;
            match self.parse_stmt() {
                Ok(statement) => body.push(statement),
                Err(error) => self.synchronize(start, error)?,
            }
        }
        self.expect_simple(TokenKind::Dedent)?;
        Ok((doc, contracts, body))
    }

    /// Parses a trait method body: a function body whose clauses are only
    /// `requires` and `ensures`, which every implementation inherits.
    fn parse_trait_method_body(
        &mut self,
    ) -> Result<(Option<DocString>, Vec<ContractClause>, Vec<Stmt>)> {
        let outer_examples = std::mem::take(&mut self.pending_examples);
        let body = self.parse_function_body();
        let examples = std::mem::replace(&mut self.pending_examples, outer_examples);
        if let Some((_, span, _)) = examples.first() {
            return Err(misplaced_example_error(
                *span,
                "a trait method has no body to run an `example` against; write it on an implementation",
            ));
        }
        let body = body?;
        if let Some(clause) = body
            .1
            .iter()
            .find(|clause| clause.kind == ContractKind::Decreases)
        {
            return Err(Diagnostic::coded_at(
                "AU2048",
                clause.span,
                "a trait method states only `requires` and `ensures`, which every implementation inherits",
            ));
        }
        Ok(body)
    }

    /// Parses the clauses at the top of a body, each on its own line.
    fn parse_contract_clauses(&mut self, context: ClauseContext) -> Result<Vec<ContractClause>> {
        let mut clauses = Vec::new();
        loop {
            self.skip_newlines();
            if self.at_example_clause() {
                if context != ClauseContext::Function {
                    return Err(misplaced_example_error(
                        self.current_span(),
                        "an `example` clause belongs at the top of a function body, with its `requires` and `ensures`",
                    ));
                }
                self.parse_example_clause()?;
                continue;
            }
            let Some(kind) = self.at_contract_clause() else {
                break;
            };
            let allowed = match kind {
                ContractKind::Requires | ContractKind::Ensures => {
                    context == ClauseContext::Function
                }
                ContractKind::Invariant => context != ClauseContext::Function,
                ContractKind::Decreases => context != ClauseContext::Class,
            };
            if !allowed {
                return Err(wrong_place_contract_error(
                    self.current_span(),
                    kind,
                    context,
                ));
            }
            clauses.push(self.parse_contract_clause(kind)?);
        }
        Ok(clauses)
    }

    /// Whether the current token starts an `example` clause.
    fn at_example_clause(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(word) if word == crate::ast::EXAMPLE_KEYWORD)
            && self.at_contextual_statement_keyword(crate::ast::EXAMPLE_KEYWORD)
    }

    /// `example condition`: a `bool` expression that calls the function
    /// on concrete arguments (ADR-0232). It is kept until the function's
    /// name is known, then becomes a hidden function of its own.
    fn parse_example_clause(&mut self) -> Result<()> {
        let span = self.bump().span;
        let condition = self.parse_expr()?;
        let end_line = self
            .tokens
            .get(self.index.saturating_sub(1))
            .map_or(span.line, |token| token.span.line);
        self.expect_statement_terminator()?;
        let text = self.clause_text(ContractKind::Requires, span.line, end_line);
        let text = text
            .trim()
            .strip_prefix(crate::ast::EXAMPLE_KEYWORD)
            .map(str::trim)
            .unwrap_or(text.trim())
            .to_string();
        self.pending_examples.push((condition, span, text));
        Ok(())
    }

    /// Adds a hidden module-level function for each example of function
    /// `name`. Each one asserts its example, so `aura test` can run it and
    /// `aura verify` can check it against the contract.
    fn add_example_functions(&mut self, name: &str, examples: Vec<(Expr, Span, String)>) {
        for (condition, span, text) in examples {
            self.example_count += 1;
            let function = example_function(
                format!(
                    "{}{}_{name}",
                    crate::ast::EXAMPLE_FUNCTION_PREFIX,
                    self.example_count
                ),
                condition,
                span,
                text,
            );
            self.generated_items.push(Item::Function(function));
        }
    }

    /// Parses one clause line whose keyword is the current token.
    fn parse_contract_clause(&mut self, kind: ContractKind) -> Result<ContractClause> {
        {
            let span = self.bump().span;
            let condition = self.parse_expr()?;
            // A match expression ends with layout tokens, which sit on the
            // line after its last arm.
            let end_line = self.tokens[..self.index]
                .iter()
                .rev()
                .find(|token| {
                    !matches!(
                        token.kind,
                        TokenKind::Newline | TokenKind::Dedent | TokenKind::Indent
                    )
                })
                .map_or(span.line, |token| token.span.line);
            self.expect_statement_terminator()?;
            let text = self.clause_text(kind, span.line, end_line);
            let mut condition = condition;
            self.rename_ghost_reads(&mut condition);
            rewrite_quantifiers(&mut condition);
            let mut olds = Vec::new();
            if kind == ContractKind::Ensures {
                rewrite_olds(&mut condition, &mut olds);
            }
            Ok(ContractClause {
                kind,
                condition,
                span,
                text,
                end_line,
                olds,
            })
        }
    }

    /// A clause's condition as written, joining the lines of a clause that
    /// spans several.
    fn clause_text(&self, kind: ContractKind, start_line: usize, end_line: usize) -> String {
        let start = start_line.saturating_sub(1);
        let end = end_line.max(start_line).min(self.source_lines.len());
        let text = self
            .source_lines
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|line| line.trim())
            .collect::<Vec<_>>()
            .join(" ");
        text.strip_prefix(kind.keyword())
            .unwrap_or(&text)
            .trim()
            .to_string()
    }

    /// The clause a line starting here begins, if it begins one. Clause words
    /// are keywords only before an expression: `requires = 1`,
    /// `requires.x`, `requires[0]`, and the call `requires(x)` stay ordinary
    /// statements. A parenthesis after a space starts a clause.
    fn at_contract_clause(&self) -> Option<ContractKind> {
        let TokenKind::Identifier(word) = self.current_kind() else {
            return None;
        };
        let kind = ContractKind::from_keyword(word)?;
        self.at_contextual_statement_keyword(word).then_some(kind)
    }

    /// Whether the current token is `yield` starting a yield statement:
    /// followed on the same rules as a contract keyword by an expression.
    fn at_yield_stmt(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(word) if word == crate::ast::YIELD_KEYWORD)
            && self.at_contextual_statement_keyword(crate::ast::YIELD_KEYWORD)
    }

    fn at_contextual_statement_keyword(&self, word: &str) -> bool {
        let keyword = &self.tokens[self.index];
        let Some(next) = self.tokens.get(self.index + 1) else {
            return false;
        };
        let starts_expression = match &next.kind {
            TokenKind::Identifier(_)
            | TokenKind::IntLiteral(_)
            | TokenKind::DurationLiteral(_)
            | TokenKind::FloatLiteral(_)
            | TokenKind::BoolLiteral(_)
            | TokenKind::StringLiteral(_)
            | TokenKind::FStringLiteral(_)
            | TokenKind::BytesLiteral(_)
            | TokenKind::KwNot
            | TokenKind::KwTry
            | TokenKind::KwMatch
            | TokenKind::Minus
            | TokenKind::LBracket
            | TokenKind::LBrace => true,
            // `requires(x)` is a call; `requires (x)` is a clause.
            TokenKind::LParen => {
                next.span.line != keyword.span.line
                    || next.span.column > keyword.span.column + word.len()
            }
            _ => false,
        };
        // `requires [x]` and `requires -x` read as clauses only with a space.
        let spaced = next.span.column > keyword.span.column + word.len();
        starts_expression
            && (spaced || !matches!(next.kind, TokenKind::LBracket | TokenKind::Minus))
    }

    /// `yield expr`, kept as a call of the hidden name `yield ` until the
    /// generator pass rewrites it (see `sema::generators`).
    fn parse_yield_stmt(&mut self) -> Result<Stmt> {
        let span = self.current_span();
        self.bump();
        let value = self.parse_expr()?;
        self.expect_statement_terminator()?;
        let value_span = value.span;
        Ok(Stmt::Expr(ExprStmt {
            expr: Expr {
                kind: ExprKind::Call {
                    callee: Box::new(Expr {
                        kind: ExprKind::Name(crate::ast::YIELD_MARKER.to_string()),
                        span,
                    }),
                    args: vec![crate::ast::Argument {
                        name: None,
                        value,
                        span: value_span,
                    }],
                },
                span,
            },
            span,
            discarded: false,
        }))
    }

    /// True when the current token is a plain triple-quoted string that is a
    /// complete statement.
    fn at_docstring(&self) -> bool {
        matches!(self.current_kind(), TokenKind::TripleStringLiteral(_))
            && self.statement_ends_after_current()
    }

    fn statement_ends_after_current(&self) -> bool {
        matches!(
            self.peek_kind(1),
            Some(TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof)
        )
    }

    /// A field docstring is on the line directly after the field it follows.
    fn at_field_docstring(&self, field: Option<&FieldDecl>) -> bool {
        if field.is_none() || !self.at_docstring() {
            return false;
        }
        matches!(
            self.tokens.get(self.index.wrapping_sub(1)),
            Some(Token { kind: TokenKind::Newline, span }) if span.line + 1 == self.current_span().line
        )
    }

    fn take_docstring(&mut self) -> Result<Option<DocString>> {
        let text = match self.current_kind() {
            TokenKind::TripleStringLiteral(text) if self.statement_ends_after_current() => {
                text.clone()
            }
            _ => return Ok(None),
        };
        let span = self.bump().span;
        if text.len() > MAX_DOCSTRING_BYTES {
            return Err(Diagnostic::coded_at(
                "AU2042",
                span,
                format!(
                    "docstring is {} bytes; the limit is {MAX_DOCSTRING_BYTES} bytes",
                    text.len()
                ),
            ));
        }
        self.eat_simple(&TokenKind::Newline);
        Ok(Some(DocString { text, span }))
    }

    fn reject_misplaced_docstring(&self, message: &str) -> Result<()> {
        if matches!(self.current_kind(), TokenKind::TripleStringLiteral(_)) {
            return Err(Diagnostic::coded_at(
                "AU2042",
                self.current_span(),
                format!("misplaced docstring: {message}"),
            ));
        }
        Ok(())
    }

    /// Parses a loop body with its leading `invariant` and `decreases`
    /// clauses.
    fn parse_loop_block(&mut self) -> Result<(Vec<ContractClause>, Vec<Stmt>)> {
        self.expect_simple(TokenKind::Indent)?;
        let contracts = self.parse_contract_clauses(ClauseContext::Loop)?;
        let mut body = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            let start = self.index;
            match self.parse_stmt() {
                Ok(statement) => body.push(statement),
                Err(error) => self.synchronize(start, error)?,
            }
        }
        if body.is_empty() {
            body.push(Stmt::Pass(crate::ast::PassStmt {
                span: contracts
                    .last()
                    .map_or(self.current_span(), |clause| clause.span),
            }));
        }
        self.expect_simple(TokenKind::Dedent)?;
        Ok((contracts, body))
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>> {
        self.expect_simple(TokenKind::Indent)?;

        let mut body = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            let start = self.index;
            match self.parse_stmt() {
                Ok(statement) => body.push(statement),
                Err(error) => self.synchronize(start, error)?,
            }
        }

        self.expect_simple(TokenKind::Dedent)?;
        Ok(body)
    }

    fn parse_type(&mut self) -> Result<TypeRef> {
        self.enter_recursion("type")?;
        let result = self.parse_type_inner();
        self.exit_recursion();
        result
    }

    fn parse_type_inner(&mut self) -> Result<TypeRef> {
        if self.at_simple(&TokenKind::Pipe) {
            return Err(parse_error(
                self.current_span(),
                "expected a type before '|'",
            ));
        }
        let first = self.parse_type_atom_inner()?;
        let span = first.span;
        let Some(pipe) = self.eat_simple(&TokenKind::Pipe) else {
            return Ok(first);
        };
        if tensor_shapes::has_shape(&first) {
            return Err(tensor_shapes::misplaced_shape(span));
        }
        let mut members = vec![first];
        let mut previous_pipe = pipe.span;
        loop {
            if matches!(
                self.current_kind(),
                TokenKind::Newline
                    | TokenKind::Eof
                    | TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::Comma
                    | TokenKind::Colon
                    | TokenKind::Pipe
            ) {
                let span = if self.at_simple(&TokenKind::Pipe) {
                    self.current_span()
                } else {
                    previous_pipe
                };
                return Err(parse_error(span, "expected a type after '|'"));
            }
            members.push(self.parse_type_atom()?);
            let Some(pipe) = self.eat_simple(&TokenKind::Pipe) else {
                break;
            };
            previous_pipe = pipe.span;
        }
        Ok(TypeRef::union(members, span))
    }

    fn parse_type_atom(&mut self) -> Result<TypeRef> {
        self.enter_recursion("type")?;
        let result = self.parse_type_atom_inner();
        self.exit_recursion();
        result
    }

    fn parse_type_atom_inner(&mut self) -> Result<TypeRef> {
        let ty = self.parse_type_atom_core()?;
        // Inside an `impl` block, `Self.Name` is the type the block fixed.
        if let TypeRefKind::Named { name, args } = &ty.kind {
            if let Some(assoc) = name.strip_prefix("Self.") {
                if let Some(binding) = self
                    .impl_assoc_types
                    .iter()
                    .find(|binding| binding.name == assoc && args.is_empty())
                {
                    let mut target = binding.target.clone();
                    target.span = ty.span;
                    return Ok(target);
                }
            }
        }
        Ok(ty)
    }

    fn parse_type_atom_core(&mut self) -> Result<TypeRef> {
        // Only the outermost type of a parameter or result may have a
        // tensor shape; the types inside it read this as false.
        let shape_site = std::mem::take(&mut self.shape_site);
        let span = self.current_span();
        let capability = match self.current_kind() {
            TokenKind::KwMut => Some("mut"),
            TokenKind::KwOwn => Some("own"),
            _ => None,
        };
        if let Some(capability) = capability {
            if matches!(self.peek_kind(1), Some(TokenKind::KwDef)) {
                return Err(parse_error(span, format!("`{capability} def` is only valid inside Callable[...] or TaskCallable[...]")));
            }
            return Err(parse_error(span, format!("`{capability}` is not valid in a type position; capability modifiers belong only on parameters and receivers or on supported `for` and `match` selectors (`mut` also declares mutable local bindings)")));
        }
        let indirect = self.eat_simple(&TokenKind::KwIndirect).is_some();
        let ty = if self.eat_simple(&TokenKind::KwDef).is_some() {
            if indirect {
                return Err(parse_error(span, "`indirect` is not valid on function types; function values already use pointer-like representation"));
            }
            self.parse_function_type(span)?
        } else if self.eat_simple(&TokenKind::LParen).is_some() {
            if indirect {
                return Err(parse_error(
                    span,
                    "`indirect` applies only to named types, not tuple types",
                ));
            }
            if self.at_simple(&TokenKind::RParen) {
                return Err(parse_error(span, "empty tuple types are not supported"));
            }
            let first = self.parse_type()?;
            if self.eat_simple(&TokenKind::Comma).is_none() {
                self.expect_simple(TokenKind::RParen)?;
                first
            } else {
                let mut elements = vec![first];
                if self.eat_simple(&TokenKind::RParen).is_none() {
                    loop {
                        elements.push(self.parse_type()?);
                        if !self.eat_list_comma(&TokenKind::RParen) {
                            break;
                        }
                    }
                    self.expect_simple(TokenKind::RParen)?;
                }
                TypeRef::tuple(elements, false, span)
            }
        } else {
            let name = self.parse_identifier_path()?.join(".");
            if name == crate::sema::TRAIT_OBJECT_TYPE_NAME {
                if let Some(trait_object) = self.parse_trait_object_type(span, indirect)? {
                    return Ok(trait_object);
                }
            }
            if matches!(name.as_str(), "Callable" | "TaskCallable")
                && self.eat_simple(&TokenKind::LBracket).is_some()
            {
                if indirect {
                    return Err(parse_error(
                        span,
                        "`indirect` is not valid on owned callable types",
                    ));
                }
                let call_kind = if self.eat_simple(&TokenKind::KwMut).is_some() {
                    ReceiverKind::BorrowMut
                } else if self.eat_simple(&TokenKind::KwOwn).is_some() {
                    ReceiverKind::Value
                } else {
                    ReceiverKind::Borrow
                };
                let signature_span = self.expect_simple(TokenKind::KwDef)?.span;
                self.enter_recursion("type")?;
                let signature = self.parse_function_type(signature_span);
                self.exit_recursion();
                let signature = signature?;
                self.expect_simple(TokenKind::RBracket)?;
                TypeRef::callable(name == "TaskCallable", call_kind, signature, span)
            } else {
                let mut args = Vec::new();
                if self.eat_simple(&TokenKind::LBracket).is_some() {
                    let mut closed = false;
                    loop {
                        // `array[T, N]`: the length of a C array field.
                        if matches!(name.as_str(), C_ARRAY_TYPE_NAME | "fixed") && args.len() == 1 {
                            if let TokenKind::IntLiteral(length) = self.current_kind() {
                                let length = length.to_string();
                                let length_span = self.bump().span;
                                if name == C_ARRAY_TYPE_NAME && !self.extern_fields {
                                    return Err(parse_error(
                                        span,
                                        "`array[T, N]` is the type of a field of an `extern \"C\"` class and names no type elsewhere; use `list[T]`",
                                    ));
                                }
                                args.push(TypeRef::named(length, Vec::new(), false, length_span));
                                self.expect_simple(TokenKind::RBracket)?;
                                closed = true;
                                break;
                            }
                        }
                        // `Tensor[E, (B, T, C)]`: a tensor shape type.
                        if args.len() == 1
                            && name.rsplit('.').next() == Some("Tensor")
                            && self.at_simple(&TokenKind::LParen)
                        {
                            args.push(self.parse_tensor_shape(shape_site)?);
                        } else {
                            args.push(self.parse_type()?);
                        }
                        if !self.eat_list_comma(&TokenKind::RBracket) {
                            break;
                        }
                    }
                    if !closed {
                        self.expect_simple(TokenKind::RBracket)?;
                    }
                }
                TypeRef::named(name, args, indirect, span)
            }
        };
        Ok(ty)
    }

    /// The rest of a trait object type after `dyn`: a trait name and its
    /// type arguments, as in `dyn Tool` and `dyn Mapper[int64]`. `dyn` is a
    /// keyword only here, before a trait name in a type position. `None`
    /// when `dyn` stands alone and is an ordinary name.
    fn parse_trait_object_type(&mut self, span: Span, indirect: bool) -> Result<Option<TypeRef>> {
        if self.at_simple(&TokenKind::LBracket) {
            return Err(parse_error(
                self.current_span(),
                "a trait object type is written `dyn Trait`, without brackets",
            ));
        }
        if !matches!(self.current_kind(), TokenKind::Identifier(_)) {
            return Ok(None);
        }
        if indirect {
            return Err(parse_error(
                span,
                "`indirect` is not valid on a trait object type; a trait object already holds its value behind a handle",
            ));
        }
        let trait_span = self.current_span();
        let trait_name = self.parse_identifier_path()?.join(".");
        let mut args = Vec::new();
        if self.eat_simple(&TokenKind::LBracket).is_some() {
            loop {
                args.push(self.parse_type()?);
                if !self.eat_list_comma(&TokenKind::RBracket) {
                    break;
                }
            }
            self.expect_simple(TokenKind::RBracket)?;
        }
        Ok(Some(TypeRef::trait_object(
            TypeRef::named(trait_name, args, false, trait_span),
            span,
        )))
    }

    fn parse_function_type(&mut self, span: Span) -> Result<TypeRef> {
        self.expect_simple(TokenKind::LParen)?;
        let mut params = Vec::new();
        let mut keyword_only = false;
        if self.eat_simple(&TokenKind::RParen).is_none() {
            loop {
                if self.parse_keyword_boundary(&mut keyword_only, &TokenKind::RParen)? {
                    continue;
                }
                let param_span = self.current_span();
                let name = if matches!(
                    self.current_kind(),
                    TokenKind::Identifier(_) | TokenKind::KwFrom
                ) && matches!(self.peek_kind(1), Some(TokenKind::Colon))
                {
                    let name = self.expect_identifier()?;
                    self.expect_simple(TokenKind::Colon)?;
                    Some(name)
                } else {
                    None
                };
                if keyword_only && name.is_none() {
                    return Err(parse_error(
                        param_span,
                        "expected a named parameter after '*'",
                    ));
                }
                let mode = if self.eat_simple(&TokenKind::KwMut).is_some() {
                    ParamMode::BorrowMut
                } else if self.eat_simple(&TokenKind::KwOwn).is_some() {
                    ParamMode::Own
                } else {
                    ParamMode::Default
                };
                if matches!(self.current_kind(), TokenKind::KwMut | TokenKind::KwOwn) {
                    return Err(parse_error(
                        self.current_span(),
                        "function type parameters accept only one capability modifier",
                    ));
                }
                if matches!(
                    self.current_kind(),
                    TokenKind::Comma | TokenKind::RParen | TokenKind::Arrow
                ) {
                    let message = if mode == ParamMode::Default {
                        "expected a function parameter type"
                    } else {
                        "expected a type after the function parameter capability"
                    };
                    return Err(parse_error(self.current_span(), message));
                }
                let ty = self.parse_type()?;
                let has_default = if self.eat_simple(&TokenKind::Equal).is_some() {
                    if !matches!(
                        (self.peek_kind(0), self.peek_kind(1), self.peek_kind(2)),
                        (
                            Some(TokenKind::Dot),
                            Some(TokenKind::Dot),
                            Some(TokenKind::Dot)
                        )
                    ) {
                        return Err(parse_error(
                            self.current_span(),
                            "callable types use '= ...' to promise a default",
                        ));
                    }
                    self.bump();
                    self.bump();
                    self.bump();
                    true
                } else {
                    false
                };
                params.push(FunctionTypeParam {
                    name,
                    mode,
                    ty,
                    keyword_only,
                    has_default,
                    span: param_span,
                });
                if !self.eat_list_comma(&TokenKind::RParen) {
                    break;
                }
            }
            self.expect_simple(TokenKind::RParen)?;
        }
        if self.eat_simple(&TokenKind::Arrow).is_none() {
            return Err(parse_error(
                self.current_span(),
                "expected `->` and a return type after function type parameters",
            ));
        }
        // `-> view [mut] T from name` names a stored callable's argument
        // origin (C9); the checker resolves `name` against the parameters.
        if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "view")
            && matches!(
                self.peek_kind(1),
                Some(
                    TokenKind::KwMut
                        | TokenKind::KwIndirect
                        | TokenKind::KwDef
                        | TokenKind::Identifier(_)
                        | TokenKind::LParen
                )
            )
        {
            let view_span = self.bump().span;
            let mutable = self.eat_simple(&TokenKind::KwMut).is_some();
            let return_type = self.parse_type_atom()?;
            if self.eat_simple(&TokenKind::KwFrom).is_none() {
                return Err(parse_error(
                    self.current_span(),
                    "a view return type requires `from` and one named parameter origin",
                ));
            }
            let origin = self.expect_identifier()?;
            return Ok(TypeRef::function_with_view_return(
                params,
                return_type,
                Some(ViewReturn {
                    mutable,
                    origin,
                    span: view_span,
                }),
                span,
            ));
        }
        let return_type = self.parse_type_atom()?;
        Ok(TypeRef::function_with_params(params, return_type, span))
    }

    fn parse_identifier_path(&mut self) -> Result<Vec<String>> {
        let mut path = vec![self.expect_identifier()?];
        while self.eat_simple(&TokenKind::Dot).is_some() {
            path.push(self.expect_identifier()?);
        }
        Ok(path)
    }

    fn parse_expr(&mut self) -> Result<Expr> {
        self.enter_recursion("expression")?;
        let result = self.parse_non_tuple_expr_inner();
        self.exit_recursion();
        result
    }

    /// Parse an expression whose outermost form cannot consume a statement-level
    /// comma. Tuple expressions will be layered above this entry point so
    /// comma-delimited statement syntax can keep an explicit boundary.
    fn parse_non_tuple_expr(&mut self) -> Result<Expr> {
        self.enter_recursion("expression")?;
        let result = self.parse_non_tuple_expr_inner();
        self.exit_recursion();
        result
    }

    fn parse_non_tuple_expr_inner(&mut self) -> Result<Expr> {
        if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "lambda") {
            self.parse_lambda()
        } else {
            self.parse_conditional()
        }
    }

    fn parse_closure_captures(&mut self) -> Result<Option<Vec<LambdaCapture>>> {
        let captures = if self.eat_simple(&TokenKind::LBracket).is_some() {
            let mut captures = Vec::new();
            if self.eat_simple(&TokenKind::RBracket).is_none() {
                loop {
                    let mode = if self.eat_simple(&TokenKind::KwOwn).is_some() {
                        ParamMode::Own
                    } else if self.eat_simple(&TokenKind::KwMut).is_some() {
                        ParamMode::BorrowMut
                    } else {
                        ParamMode::Default
                    };
                    let capture_span = self.current_span();
                    let name = self.expect_identifier()?;
                    if captures
                        .iter()
                        .any(|capture: &LambdaCapture| capture.name == name)
                    {
                        return Err(parse_error(
                            capture_span,
                            format!("duplicate lambda capture `{name}`"),
                        ));
                    }
                    captures.push(LambdaCapture {
                        name,
                        mode,
                        span: capture_span,
                    });
                    if !self.eat_list_comma(&TokenKind::RBracket) {
                        break;
                    }
                }
                self.expect_simple(TokenKind::RBracket)?;
            }
            Some(captures)
        } else {
            None
        };

        Ok(captures)
    }

    fn parse_local_function(&mut self) -> Result<Stmt> {
        let span = self.expect_keyword(TokenKind::KwDef)?.span;
        let name_span = self.current_span();
        let name = self.expect_identifier()?;
        let captures = self.parse_closure_captures()?;
        self.expect_simple(TokenKind::LParen)?;
        let outer = self.take_refinements();
        let (_, params) = self.parse_params(false)?;
        self.expect_simple(TokenKind::RParen)?;
        if let Some(param) = params.iter().find(|param| param.default.is_some()) {
            return Err(parse_error(
                param.span,
                "local function parameters cannot have defaults",
            ));
        }
        if !self.at_simple(&TokenKind::Arrow) {
            return Err(parse_error(
                span,
                "a local function needs a written return type",
            ));
        }
        let (result, view) = self.parse_return_annotation(span)?;
        self.reject_refinements("a local function")?;
        self.refinements = outer;
        if view.is_some() {
            return Err(parse_error(span, "a local function cannot return a view"));
        }
        self.expect_simple(TokenKind::Colon)?;
        self.expect_newline()?;
        let old_view_return = std::mem::replace(&mut self.current_function_returns_view, false);
        let old_ghosts = std::mem::take(&mut self.ghost_locals);
        let outer_examples = std::mem::take(&mut self.pending_examples);
        let body = self.parse_local_function_body();
        let examples = std::mem::replace(&mut self.pending_examples, outer_examples);
        self.current_function_returns_view = old_view_return;
        self.ghost_locals = old_ghosts;
        let (contracts, statements) = body?;
        if let Some((_, span, _)) = examples.first() {
            return Err(misplaced_example_error(
                *span,
                "an `example` clause belongs to a module-level function; test a local function through the function that makes it",
            ));
        }
        if let Some(clause) = contracts
            .iter()
            .find(|clause| clause.kind == ContractKind::Decreases)
        {
            return Err(Diagnostic::coded_at(
                "AU2048",
                clause.span,
                "a local function cannot have a `decreases` clause",
            )
            .with_help("move the function to module level to prove its recursion ends"));
        }
        let signature = TypeRef::function_with_params(
            params
                .iter()
                .map(|param| FunctionTypeParam {
                    name: Some(param.name.clone()),
                    mode: param.mode,
                    ty: param.ty.clone(),
                    keyword_only: param.keyword_only,
                    has_default: false,
                    span: param.span,
                })
                .collect(),
            result,
            span,
        );
        let params = params
            .into_iter()
            .map(|param| LambdaParam {
                name: param.name,
                mode: param.mode,
                keyword_only: param.keyword_only,
                ty: None,
                span: param.span,
            })
            .collect();
        Ok(Stmt::Assign(AssignStmt {
            member_span: None,
            mutable: false,
            op: None,
            span: name_span,
            target: AssignTarget::Name(name.clone()),
            annotation: Some(signature),
            value: Expr {
                span,
                kind: ExprKind::Lambda {
                    captures,
                    params,
                    return_type: None,
                    body: crate::ast::ClosureBody::Function {
                        name,
                        statements,
                        contracts,
                    },
                },
            },
        }))
    }

    /// A local function's body: its `requires` and `ensures` clauses, then
    /// its statements.
    fn parse_local_function_body(&mut self) -> Result<(Vec<ContractClause>, Vec<Stmt>)> {
        self.expect_simple(TokenKind::Indent)?;
        self.skip_newlines();
        let contracts = self.parse_contract_clauses(ClauseContext::Function)?;
        let mut body = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_simple(&TokenKind::Newline) {
                self.bump();
                continue;
            }
            let start = self.index;
            match self.parse_stmt() {
                Ok(statement) => body.push(statement),
                Err(error) => self.synchronize(start, error)?,
            }
        }
        self.expect_simple(TokenKind::Dedent)?;
        Ok((contracts, body))
    }

    fn parse_lambda(&mut self) -> Result<Expr> {
        let token = self.bump();
        debug_assert!(matches!(
            token.kind,
            TokenKind::Identifier(ref name) if name == "lambda"
        ));

        let captures = self.parse_closure_captures()?;

        let (params, return_type) = if self.at_simple(&TokenKind::LParen) {
            self.parse_typed_lambda_signature(token.span)?
        } else {
            (self.parse_untyped_lambda_params()?, None)
        };

        if self.eat_simple(&TokenKind::Colon).is_none() {
            return Err(parse_error(
                self.current_span(),
                if return_type.is_none() && params.iter().all(|param| param.ty.is_none()) {
                    "expected `:` after lambda parameter list"
                } else {
                    "expected `:` after the lambda signature"
                },
            ));
        }
        if self.at_eof() {
            return Err(parse_error(
                self.current_span(),
                "expected a lambda body after `:`",
            ));
        }
        if self.at_simple(&TokenKind::Newline) {
            // `lambda (value: int64) -> int64:` at the end of a line opens an
            // indented statement body, like a local `def`.
            self.expect_newline()?;
            if !self.at_simple(&TokenKind::Indent) {
                return Err(parse_error(
                    self.current_span(),
                    "expected an indented lambda body on the next line",
                ));
            }
            let old_view_return = std::mem::replace(&mut self.current_function_returns_view, false);
            let old_ghosts = std::mem::take(&mut self.ghost_locals);
            let body = self.parse_block();
            self.current_function_returns_view = old_view_return;
            self.ghost_locals = old_ghosts;
            let statements = body?;
            return Ok(Expr {
                kind: ExprKind::Lambda {
                    captures,
                    params,
                    return_type,
                    body: crate::ast::ClosureBody::Function {
                        name: "lambda".to_string(),
                        statements,
                        contracts: Vec::new(),
                    },
                },
                span: token.span,
            });
        }

        let body = self.parse_non_tuple_expr()?;
        if self.at_simple(&TokenKind::Colon) && looks_like_lambda_type_annotation(&body) {
            return Err(parse_error(
                self.current_span(),
                "write typed lambda parameters in parentheses: `lambda (value: int64): expression`",
            ));
        }
        Ok(Expr {
            kind: ExprKind::Lambda {
                captures,
                params,
                return_type,
                body: crate::ast::ClosureBody::Expression(Box::new(body)),
            },
            span: token.span,
        })
    }

    /// Parses `(name: Type, ...) [-> Result]` after `lambda` and its capture
    /// list. Every parameter in the parentheses has a written type.
    #[allow(clippy::type_complexity)]
    fn parse_typed_lambda_signature(
        &mut self,
        span: Span,
    ) -> Result<(Vec<LambdaParam>, Option<Box<TypeRef>>)> {
        self.expect_simple(TokenKind::LParen)?;
        let mut name_at = 0;
        while matches!(
            self.peek_kind(name_at),
            Some(TokenKind::KwMut | TokenKind::KwOwn | TokenKind::Star | TokenKind::Comma)
        ) {
            name_at += 1;
        }
        if matches!(self.peek_kind(name_at), Some(TokenKind::Identifier(_)))
            && matches!(
                self.peek_kind(name_at + 1),
                Some(TokenKind::Comma | TokenKind::RParen)
            )
        {
            return Err(parse_error(
                self.current_span(),
                "a parameter in a parenthesized lambda parameter list needs a type, as in `lambda (value: int64): ...`; without parentheses the parameter takes its type from context",
            ));
        }
        let (_, params) = self.parse_params(false)?;
        self.expect_simple(TokenKind::RParen)?;
        if let Some(param) = params.iter().find(|param| param.default.is_some()) {
            return Err(parse_error(
                param.span,
                "lambda parameters cannot have defaults; pass values explicitly when calling the closure",
            ));
        }
        let return_type = if self.at_simple(&TokenKind::Arrow) {
            let (result, view) = self.parse_return_annotation(span)?;
            if view.is_some() {
                return Err(parse_error(span, "a lambda cannot return a view"));
            }
            Some(Box::new(result))
        } else {
            None
        };
        let params = params
            .into_iter()
            .map(|param| LambdaParam {
                name: param.name,
                mode: param.mode,
                keyword_only: param.keyword_only,
                ty: Some(param.ty),
                span: param.span,
            })
            .collect();
        Ok((params, return_type))
    }

    fn parse_untyped_lambda_params(&mut self) -> Result<Vec<LambdaParam>> {
        let mut params: Vec<LambdaParam> = Vec::new();
        let mut keyword_only = false;
        if !self.at_simple(&TokenKind::Colon) {
            loop {
                if self.parse_keyword_boundary(&mut keyword_only, &TokenKind::Colon)? {
                    continue;
                }
                let mode = if self.eat_simple(&TokenKind::KwOwn).is_some() {
                    ParamMode::Own
                } else if self.eat_simple(&TokenKind::KwMut).is_some() {
                    ParamMode::BorrowMut
                } else {
                    ParamMode::Default
                };
                let param_span = self.current_span();
                let name = match self.current_kind() {
                    TokenKind::Identifier(name) if name != "lambda" => name.clone(),
                    TokenKind::KwFrom => "from".to_string(),
                    _ => {
                        return Err(parse_error(
                            param_span,
                            "expected a parameter name in lambda parameter list",
                        ))
                    }
                };
                self.bump();

                if self.at_simple(&TokenKind::Equal) {
                    return Err(parse_error(
                        self.current_span(),
                        "lambda parameters cannot have defaults; pass values explicitly when calling the closure",
                    ));
                }
                if params.iter().any(|param| param.name == name) {
                    return Err(parse_error(
                        param_span,
                        format!("duplicate lambda parameter `{name}`"),
                    ));
                }
                params.push(LambdaParam {
                    name,
                    mode,
                    keyword_only,
                    ty: None,
                    span: param_span,
                });

                if self.eat_simple(&TokenKind::Comma).is_none() {
                    break;
                }
                if self.at_simple(&TokenKind::Colon) {
                    return Err(parse_error(
                        self.current_span(),
                        "expected a parameter name after `,` in lambda parameter list",
                    ));
                }
            }
        }
        Ok(params)
    }

    fn parse_conditional(&mut self) -> Result<Expr> {
        let then_expr = self.parse_or()?;
        // A match expression ends with its arms' layout. An `if` on the
        // next line starts a statement; it does not continue the match.
        let ended_layout = matches!(
            self.tokens
                .get(self.index.saturating_sub(1))
                .map(|token| &token.kind),
            Some(TokenKind::Newline | TokenKind::Dedent)
        );
        if ended_layout && matches!(then_expr.kind, ExprKind::Match { .. }) {
            return Ok(then_expr);
        }
        let Some(if_token) = self.eat_simple(&TokenKind::KwIf) else {
            return Ok(then_expr);
        };

        self.enter_recursion("conditional expression")?;
        let result = (|| {
            let condition = self.parse_or()?;
            if self.eat_simple(&TokenKind::KwElse).is_none() {
                return Err(parse_error(
                    if_token.span,
                    "conditional expression requires `else` and an alternative value",
                ));
            }
            let else_expr = self.parse_non_tuple_expr()?;
            let span = then_expr.span;
            Ok(Expr {
                kind: ExprKind::Conditional {
                    then_expr: Box::new(then_expr),
                    condition: Box::new(condition),
                    else_expr: Box::new(else_expr),
                },
                span,
            })
        })();
        self.exit_recursion();
        result
    }

    fn parse_or(&mut self) -> Result<Expr> {
        let mut expr = self.parse_and()?;
        let mut chain_len = 0usize;

        while self.eat_simple(&TokenKind::KwOr).is_some() {
            chain_len += 1;
            self.check_expression_chain_limit(chain_len)?;
            let right = self.parse_and()?;
            let span = expr.span;
            expr = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::Or,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            };
        }

        Ok(expr)
    }

    fn parse_and(&mut self) -> Result<Expr> {
        let mut expr = self.parse_not()?;
        let mut chain_len = 0usize;

        while self.eat_simple(&TokenKind::KwAnd).is_some() {
            chain_len += 1;
            self.check_expression_chain_limit(chain_len)?;
            let right = self.parse_not()?;
            let span = expr.span;
            expr = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::And,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            };
        }

        Ok(expr)
    }

    fn parse_not(&mut self) -> Result<Expr> {
        let mut operator_spans = Vec::new();
        while let Some(token) = self.eat_simple(&TokenKind::KwNot) {
            operator_spans.push(token.span);
            self.check_expression_chain_limit(operator_spans.len())?;
        }

        let mut value = self.parse_comparison_chain()?;
        while let Some(span) = operator_spans.pop() {
            value = Expr {
                kind: ExprKind::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(value),
                },
                span,
            };
        }

        Ok(value)
    }

    /// Parses the Python-shaped comparison level. Equality, ordering, and
    /// membership share one precedence and chain left to right, so
    /// `a < b <= c` is one chain rather than a comparison of a comparison.
    fn parse_comparison_chain(&mut self) -> Result<Expr> {
        let first = self.parse_binary_precedence(0)?;
        let mut links: Vec<CompareLink> = Vec::new();

        loop {
            if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "is") {
                let token = self.bump();
                if !links.is_empty() {
                    return Err(parse_error(
                        token.span,
                        "`is None` tests cannot be chained with comparisons",
                    ));
                }
                let negated = self.eat_simple(&TokenKind::KwNot).is_some();
                if !matches!(self.current_kind(), TokenKind::Identifier(name) if name == "None") {
                    return Err(parse_error(
                        token.span,
                        "expected None after 'is' or 'is not'",
                    ));
                }
                self.bump();
                let next_span = self.current_span();
                if self.eat_comparison_operator().is_some()
                    || matches!(self.current_kind(), TokenKind::Identifier(name) if name == "is")
                {
                    return Err(parse_error(
                        next_span,
                        "`is None` tests cannot be chained with comparisons",
                    ));
                }
                let span = first.span;
                return Ok(Expr {
                    kind: ExprKind::IsNone {
                        value: Box::new(first),
                        negated,
                        operator_span: token.span,
                    },
                    span,
                });
            }
            let Some((op, op_span)) = self.eat_comparison_operator() else {
                break;
            };
            self.check_expression_chain_limit(links.len().saturating_add(1))?;
            let operand = self.parse_binary_precedence(0)?;
            links.push(CompareLink {
                op,
                op_span,
                operand,
            });
        }

        if links.is_empty() {
            return Ok(first);
        }
        let span = first.span;
        if links.len() == 1 {
            let CompareLink {
                op,
                op_span,
                operand,
            } = links.remove(0);
            let kind = match op.as_binary_op() {
                Some(op) => ExprKind::Binary {
                    op,
                    left: Box::new(first),
                    right: Box::new(operand),
                },
                None => ExprKind::Membership {
                    value: Box::new(first),
                    container: Box::new(operand),
                    negated: op == CompareOp::NotIn,
                    operator_span: op_span,
                },
            };
            return Ok(Expr { kind, span });
        }

        Ok(Expr {
            kind: ExprKind::CompareChain {
                first: Box::new(first),
                links,
            },
            span,
        })
    }

    /// Parses the complete left-associative arithmetic and bitwise ladder in
    /// one precedence-climbing frame. Keeping the ladder iterative avoids
    /// multiplying parser stack use by every precedence level inside nested
    /// grouping expressions.
    fn parse_binary_precedence(&mut self, minimum_precedence: u8) -> Result<Expr> {
        let mut expr = self.parse_prefix()?;
        let mut chain_len = 0usize;
        while let Some((op, precedence)) = self.current_binary_precedence() {
            if precedence < minimum_precedence {
                break;
            }
            self.bump();
            chain_len += 1;
            self.check_expression_chain_limit(chain_len)?;
            let right = self.parse_binary_precedence(precedence.saturating_add(1))?;
            let span = expr.span;
            expr = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(expr)
    }

    fn current_binary_precedence(&self) -> Option<(BinaryOp, u8)> {
        Some(match self.current_kind() {
            TokenKind::Pipe => (BinaryOp::BitOr, 0),
            TokenKind::Caret => (BinaryOp::BitXor, 1),
            TokenKind::Ampersand => (BinaryOp::BitAnd, 2),
            TokenKind::ShiftLeft => (BinaryOp::Shl, 3),
            TokenKind::ShiftRight => (BinaryOp::Shr, 3),
            TokenKind::Plus => (BinaryOp::Add, 4),
            TokenKind::Minus => (BinaryOp::Sub, 4),
            TokenKind::Star => (BinaryOp::Mul, 5),
            TokenKind::Slash => (BinaryOp::Div, 5),
            TokenKind::DoubleSlash => (BinaryOp::FloorDiv, 5),
            TokenKind::Percent => (BinaryOp::Mod, 5),
            _ => return None,
        })
    }

    /// Consumes one comparison operator, including the two-token `not in`.
    fn eat_comparison_operator(&mut self) -> Option<(CompareOp, Span)> {
        if self.at_simple(&TokenKind::KwNot) && matches!(self.peek_kind(1), Some(TokenKind::KwIn)) {
            let span = self.current_span();
            self.bump();
            self.bump();
            return Some((CompareOp::NotIn, span));
        }
        for (kind, op) in [
            (TokenKind::EqEq, CompareOp::Eq),
            (TokenKind::NotEq, CompareOp::NotEq),
            (TokenKind::LessEq, CompareOp::LessEq),
            (TokenKind::GreaterEq, CompareOp::GreaterEq),
            (TokenKind::Less, CompareOp::Less),
            (TokenKind::Greater, CompareOp::Greater),
            (TokenKind::KwIn, CompareOp::In),
        ] {
            if let Some(token) = self.eat_simple(&kind) {
                return Some((op, token.span));
            }
        }
        None
    }

    fn parse_prefix(&mut self) -> Result<Expr> {
        self.enter_recursion("expression")?;
        let result = self.parse_prefix_inner();
        self.exit_recursion();
        result
    }

    fn parse_prefix_inner(&mut self) -> Result<Expr> {
        if let Some(token) = self.eat_simple(&TokenKind::KwMatch) {
            let capability = self.parse_match_capability()?;
            let scrutinee = self.parse_expr()?;
            self.expect_simple(TokenKind::Colon)?;
            self.expect_newline()?;
            self.expect_simple(TokenKind::Indent)?;
            let mut arms = Vec::new();
            while !self.at_match_expr_end() && !self.at_eof() {
                if self.at_simple(&TokenKind::Newline) {
                    self.bump();
                    continue;
                }
                arms.push(self.parse_match_expr_arm()?);
            }
            if !self.at_simple(&TokenKind::Dedent) {
                return Err(self.error_here("expected end of match expression"));
            }
            self.expect_simple(TokenKind::Dedent)?;
            return Ok(Expr {
                kind: ExprKind::Match {
                    scrutinee: Box::new(scrutinee),
                    capability,
                    arms,
                },
                span: token.span,
            });
        }

        if let Some(token) = self.eat_simple(&TokenKind::KwTry) {
            let value = self.parse_prefix()?;
            return Ok(Expr {
                kind: ExprKind::Try(Box::new(value)),
                span: token.span,
            });
        }

        if let Some(token) = self.eat_simple(&TokenKind::Minus) {
            let value = self.parse_prefix()?;
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(value),
                },
                span: token.span,
            });
        }

        if let Some(token) = self.eat_simple(&TokenKind::Tilde) {
            let value = self.parse_prefix()?;
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op: UnaryOp::BitNot,
                    expr: Box::new(value),
                },
                span: token.span,
            });
        }

        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<Expr> {
        let left = self.parse_postfix()?;
        if self.eat_simple(&TokenKind::DoubleStar).is_none() {
            return Ok(left);
        }
        let right = self.parse_prefix()?;
        let span = left.span;
        Ok(Expr {
            kind: ExprKind::Binary {
                op: BinaryOp::Pow,
                left: Box::new(left),
                right: Box::new(right),
            },
            span,
        })
    }

    fn parse_postfix(&mut self) -> Result<Expr> {
        let mut expr = self.parse_primary()?;
        let mut chain_len = 0usize;

        loop {
            if self.at_simple(&TokenKind::LBracket) && self.starts_specialization_suffix(&expr) {
                chain_len += 1;
                self.check_expression_chain_limit(chain_len)?;
                self.bump();
                let mut type_args = Vec::new();
                loop {
                    type_args.push(self.parse_type()?);
                    if !self.eat_list_comma(&TokenKind::RBracket) {
                        break;
                    }
                }
                self.expect_simple(TokenKind::RBracket)?;
                let span = expr.span;
                expr = Expr {
                    kind: ExprKind::Specialize {
                        expr: Box::new(expr),
                        type_args,
                    },
                    span,
                };
                continue;
            }

            if self.eat_simple(&TokenKind::LBracket).is_some() {
                chain_len += 1;
                self.check_expression_chain_limit(chain_len)?;
                let first = self.parse_index_component()?;
                if !self.at_simple(&TokenKind::Comma) {
                    if let Some(slice) = array_axis_slice_parts(&first) {
                        // One slice alone keeps the forms a list or `str`
                        // slice has always had.
                        self.expect_simple(TokenKind::RBracket)?;
                        expr = single_axis_slice(expr, slice);
                        continue;
                    }
                }
                let index = if self.eat_simple(&TokenKind::Comma).is_some() {
                    let mut elements = vec![first];
                    loop {
                        elements.push(self.parse_index_component()?);
                        if !self.eat_list_comma(&TokenKind::RBracket) {
                            break;
                        }
                    }
                    Expr {
                        span: expr.span,
                        kind: ExprKind::Tuple(elements),
                    }
                } else {
                    first
                };
                self.expect_simple(TokenKind::RBracket)?;
                let span = expr.span;
                expr = Expr {
                    kind: ExprKind::Index {
                        object: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
                continue;
            }

            if self.eat_simple(&TokenKind::Dot).is_some() {
                chain_len += 1;
                self.check_expression_chain_limit(chain_len)?;
                let field_span = self.current_span();
                let field = self.expect_member_name()?;
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        field,
                    },
                    span: field_span,
                };
                continue;
            }

            if self.eat_simple(&TokenKind::LParen).is_some() {
                chain_len += 1;
                self.check_expression_chain_limit(chain_len)?;
                let args = self.parse_args()?;
                self.expect_simple(TokenKind::RParen)?;
                let span = expr.span;
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        args,
                    },
                    span,
                };
                continue;
            }

            if self.at_simple(&TokenKind::KwAs) && self.next_starts_numeric_cast_type() {
                chain_len += 1;
                self.check_expression_chain_limit(chain_len)?;
                self.bump();
                let ty = self.parse_type()?;
                let span = expr.span;
                expr = Expr {
                    kind: ExprKind::Cast {
                        expr: Box::new(expr),
                        ty,
                    },
                    span,
                };
                continue;
            }

            break;
        }

        Ok(expr)
    }

    fn next_starts_numeric_cast_type(&self) -> bool {
        // `value as dyn Trait` converts to a trait object. `dyn` alone is
        // an ordinary name, as in `with open() as dyn:`.
        let starts_trait_object = matches!(
            self.peek_kind(1),
            Some(TokenKind::Identifier(name)) if name == crate::sema::TRAIT_OBJECT_TYPE_NAME
        ) && matches!(self.peek_kind(2), Some(TokenKind::Identifier(_)));
        // `array as Array[T]` converts an Array's elements. `Array` alone
        // is an ordinary name.
        let starts_array = matches!(
            self.peek_kind(1),
            Some(TokenKind::Identifier(name)) if matches!(name.as_str(), "Array" | "ptr")
        ) && matches!(self.peek_kind(2), Some(TokenKind::LBracket));
        starts_trait_object
            || starts_array
            || matches!(self.peek_kind(1), Some(TokenKind::KwMut | TokenKind::KwOwn))
            || matches!(
                self.peek_kind(1),
                Some(TokenKind::Identifier(name))
                    if matches!(
                        name.as_str(),
                        "int"
                            | "int8"
                            | "int16"
                            | "int32"
                            | "int64"
                            | "int128"
                            | "intsize"
                            | "uint8"
                            | "uint16"
                            | "uint32"
                            | "uint64"
                            | "uint128"
                            | "uintsize"
                            | "float32"
                            | "float64"
                    )
            )
    }

    fn parse_primary(&mut self) -> Result<Expr> {
        let token = self.bump();

        match token.kind {
            TokenKind::Identifier(name) => Ok(Expr {
                kind: ExprKind::Name(name),
                span: token.span,
            }),
            TokenKind::KwFrom => Ok(Expr {
                kind: ExprKind::Name("from".to_string()),
                span: token.span,
            }),
            TokenKind::IntLiteral(value) => Ok(Expr {
                kind: ExprKind::Int(value),
                span: token.span,
            }),
            TokenKind::DurationLiteral(value) => Ok(Expr {
                kind: ExprKind::DurationNanos(value),
                span: token.span,
            }),
            TokenKind::FloatLiteral(value) => Ok(Expr {
                kind: ExprKind::Float(value),
                span: token.span,
            }),
            TokenKind::BoolLiteral(value) => Ok(Expr {
                kind: ExprKind::Bool(value),
                span: token.span,
            }),
            TokenKind::StringLiteral(value) | TokenKind::TripleStringLiteral(value) => Ok(Expr {
                kind: ExprKind::String(value),
                span: token.span,
            }),
            TokenKind::FStringLiteral(value) => Ok(Expr {
                kind: ExprKind::FString(self.parse_format_parts(&value, token.span)?),
                span: token.span,
            }),
            TokenKind::BytesLiteral(value) => Ok(bytes_literal_expr(&value, token.span)),
            TokenKind::LParen => {
                if self.at_simple(&TokenKind::RParen) {
                    return Err(parse_error(
                        token.span,
                        "empty tuple literals are not supported; use `None` for unit",
                    ));
                }

                let first = self.parse_non_tuple_expr()?;
                if self.at_simple(&TokenKind::KwFor) {
                    let clauses = self.parse_comprehension_clauses(&TokenKind::RParen)?;
                    self.expect_simple(TokenKind::RParen)?;
                    return Ok(Expr {
                        kind: ExprKind::Comprehension {
                            output: ComprehensionOutput::Generator(Box::new(first)),
                            clauses,
                        },
                        span: token.span,
                    });
                }
                if self.eat_simple(&TokenKind::Comma).is_none() {
                    self.expect_simple(TokenKind::RParen)?;
                    return Ok(Expr {
                        kind: ExprKind::Group(Box::new(first)),
                        span: token.span,
                    });
                }

                let mut elements = vec![first];
                if self.eat_simple(&TokenKind::RParen).is_some() {
                    return Ok(Expr {
                        kind: ExprKind::Tuple(elements),
                        span: token.span,
                    });
                }

                loop {
                    elements.push(self.parse_non_tuple_expr()?);
                    if !self.eat_list_comma(&TokenKind::RParen) {
                        break;
                    }
                }
                self.expect_simple(TokenKind::RParen)?;
                Ok(Expr {
                    kind: ExprKind::Tuple(elements),
                    span: token.span,
                })
            }
            TokenKind::LBracket => {
                if self.at_simple(&TokenKind::RBracket) {
                    self.bump();
                    return Ok(Expr {
                        kind: ExprKind::List(Vec::new()),
                        span: token.span,
                    });
                }

                let first = self.parse_expr()?;
                if self.at_simple(&TokenKind::KwFor) {
                    let clauses = self.parse_comprehension_clauses(&TokenKind::RBracket)?;
                    self.expect_simple(TokenKind::RBracket)?;
                    return Ok(Expr {
                        kind: ExprKind::Comprehension {
                            output: ComprehensionOutput::List(Box::new(first)),
                            clauses,
                        },
                        span: token.span,
                    });
                }

                let mut elements = vec![first];
                while self.eat_list_comma(&TokenKind::RBracket) {
                    elements.push(self.parse_expr()?);
                    if self.at_simple(&TokenKind::KwFor) {
                        return Err(self.mixed_comprehension_literal_error());
                    }
                }
                self.expect_simple(TokenKind::RBracket)?;
                Ok(Expr {
                    kind: ExprKind::List(elements),
                    span: token.span,
                })
            }
            TokenKind::LBrace => {
                if self.at_simple(&TokenKind::RBrace) {
                    self.bump();
                    return Ok(Expr {
                        kind: ExprKind::Map(Vec::new()),
                        span: token.span,
                    });
                }

                let first = self.parse_expr()?;
                if self.eat_simple(&TokenKind::Colon).is_none() {
                    if self.at_simple(&TokenKind::KwFor) {
                        let clauses = self.parse_comprehension_clauses(&TokenKind::RBrace)?;
                        self.expect_simple(TokenKind::RBrace)?;
                        return Ok(Expr {
                            kind: ExprKind::Comprehension {
                                output: ComprehensionOutput::Set(Box::new(first)),
                                clauses,
                            },
                            span: token.span,
                        });
                    }

                    let mut elements = vec![first];
                    while self.eat_list_comma(&TokenKind::RBrace) {
                        elements.push(self.parse_expr()?);
                        if self.at_simple(&TokenKind::KwFor) {
                            return Err(self.mixed_comprehension_literal_error());
                        }
                    }
                    self.expect_simple(TokenKind::RBrace)?;
                    return Ok(Expr {
                        kind: ExprKind::Set(elements),
                        span: token.span,
                    });
                }

                let value = self.parse_expr()?;
                if self.at_simple(&TokenKind::KwFor) {
                    let clauses = self.parse_comprehension_clauses(&TokenKind::RBrace)?;
                    self.expect_simple(TokenKind::RBrace)?;
                    return Ok(Expr {
                        kind: ExprKind::Comprehension {
                            output: ComprehensionOutput::Map {
                                key: Box::new(first),
                                value: Box::new(value),
                            },
                            clauses,
                        },
                        span: token.span,
                    });
                }

                let mut entries = vec![MapEntryExpr { key: first, value }];
                while self.eat_list_comma(&TokenKind::RBrace) {
                    let key = self.parse_expr()?;
                    self.expect_simple(TokenKind::Colon)?;
                    let value = self.parse_expr()?;
                    entries.push(MapEntryExpr { key, value });
                    if self.at_simple(&TokenKind::KwFor) {
                        return Err(self.mixed_comprehension_literal_error());
                    }
                }
                self.expect_simple(TokenKind::RBrace)?;
                Ok(Expr {
                    kind: ExprKind::Map(entries),
                    span: token.span,
                })
            }
            TokenKind::KwMut => Err(parse_error(
                token.span,
                "`mut` cannot prefix a call argument or other expression; pass the value directly because the callee parameter declares shared, mutable, or owned access. Capability modifiers belong only on parameters and receivers or on supported `for` and `match` selectors (`mut` also declares mutable local bindings)",
            )),
            TokenKind::KwOwn => Err(parse_error(
                token.span,
                "`own` cannot prefix a call argument or other expression; pass the value directly because the callee parameter declares shared, mutable, or owned access. Capability modifiers belong only on parameters and receivers or on supported `for` and `match` selectors (`mut` also declares mutable local bindings)",
            )),
            other => Err(parse_error(
                token.span,
                format!("unexpected token in expression: {:?}", other),
            )),
        }
    }

    fn parse_comprehension_clauses(
        &mut self,
        closing: &TokenKind,
    ) -> Result<Vec<ComprehensionClause>> {
        let mut clauses = Vec::new();
        let mut chain_len = 0usize;

        while let Some(for_token) = self.eat_simple(&TokenKind::KwFor) {
            chain_len += 1;
            self.check_expression_chain_limit(chain_len)?;
            if self.at_simple(&TokenKind::KwMut) || self.at_simple(&TokenKind::KwOwn) {
                return Err(self.comprehension_capability_error());
            }
            if self.at_simple(&TokenKind::KwIn) {
                return Err(parse_error(
                    self.current_span(),
                    "expected a binding target after `for` in comprehension",
                ));
            }

            let target = self.parse_binding_target_sequence(false)?;
            self.reject_duplicate_binding_names(&target)?;
            if self.eat_simple(&TokenKind::KwIn).is_none() {
                return Err(parse_error(
                    self.current_span(),
                    "expected `in` after comprehension target",
                ));
            }
            if self.at_simple(&TokenKind::KwMut) || self.at_simple(&TokenKind::KwOwn) {
                return Err(self.comprehension_capability_error());
            }
            if self.at_comprehension_component_boundary(closing) {
                return Err(parse_error(
                    self.current_span(),
                    "expected an iterable expression after `in` in comprehension",
                ));
            }

            let iterable = self.parse_comprehension_component()?;
            let mut filters = Vec::new();
            while self.eat_simple(&TokenKind::KwIf).is_some() {
                chain_len += 1;
                self.check_expression_chain_limit(chain_len)?;
                if self.at_comprehension_component_boundary(closing) {
                    return Err(parse_error(
                        self.current_span(),
                        "expected a filter expression after `if` in comprehension",
                    ));
                }
                filters.push(self.parse_comprehension_component()?);
            }

            clauses.push(ComprehensionClause {
                direct_reduction: false,
                target,
                iterable,
                filters,
                span: for_token.span,
                triggers: Vec::new(),
            });
        }

        if self.at_simple(&TokenKind::Comma) {
            if self.peek_kind(1).is_some_and(|kind| kind == closing) {
                return Err(parse_error(
                    self.current_span(),
                    "comprehensions do not allow trailing commas",
                ));
            }
            return Err(self.mixed_comprehension_literal_error());
        }
        if !self.at_simple(closing) {
            return Err(parse_error(
                self.current_span(),
                "expected `for`, `if`, or the end of the comprehension",
            ));
        }

        Ok(clauses)
    }

    /// Clause iterables and filters stop before a comprehension-level `if`.
    /// A conditional expression remains available when explicitly grouped.
    fn parse_comprehension_component(&mut self) -> Result<Expr> {
        if matches!(self.current_kind(), TokenKind::Identifier(name) if name == "lambda") {
            self.parse_lambda()
        } else {
            self.parse_or()
        }
    }

    fn at_comprehension_component_boundary(&self, closing: &TokenKind) -> bool {
        self.at_simple(closing)
            || self.at_simple(&TokenKind::Comma)
            || self.at_simple(&TokenKind::KwFor)
            || self.at_simple(&TokenKind::KwIf)
            || self.at_eof()
    }

    fn comprehension_capability_error(&self) -> Diagnostic {
        parse_error(
            self.current_span(),
            "comprehensions use bare iteration; remove `mut` or `own` and write `for name in values`",
        )
    }

    fn mixed_comprehension_literal_error(&self) -> Diagnostic {
        parse_error(
            self.current_span(),
            "cannot mix literal entries with a comprehension; remove the comma-separated literal entries or use an explicit loop",
        )
    }

    fn generator_expression_error(&self) -> Diagnostic {
        Diagnostic::coded_at(
            "AU2005",
            self.current_span(),
            "a generator expression must be the only argument of a call; put it in parentheses",
        )
    }

    /// Parses one component of an index: an expression, or a slice
    /// `start:end:step` with any part omitted. A slice is a call of the
    /// hidden stepped-slice builtin with an omitted object, whose callee
    /// carries the first colon's span for diagnostics and runtime failures
    /// (see [`array_axis_slice_parts`]).
    fn parse_index_component(&mut self) -> Result<Expr> {
        let start = if self.at_simple(&TokenKind::Colon) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        let Some(colon) = self.eat_simple(&TokenKind::Colon) else {
            return Ok(start.expect("a component without a colon parsed an expression"));
        };
        let colon_span = colon.span;
        let at_end = |parser: &Self| {
            parser.at_simple(&TokenKind::RBracket)
                || parser.at_simple(&TokenKind::Colon)
                || parser.at_simple(&TokenKind::Comma)
        };
        let end = if at_end(self) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        let step = if self.eat_simple(&TokenKind::Colon).is_some() && !at_end(self) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let span = start.as_ref().map_or(colon_span, |start| start.span);
        let argument = |value: Option<Expr>| {
            let value = value.unwrap_or(Expr {
                kind: ExprKind::BuiltinOmitted,
                span: colon_span,
            });
            Argument {
                span: value.span,
                name: None,
                value,
            }
        };
        Ok(Expr {
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    kind: ExprKind::Name(STEPPED_SLICE_BUILTIN.to_string()),
                    span: colon_span,
                }),
                args: vec![
                    argument(None),
                    argument(start),
                    argument(end),
                    argument(step),
                ],
            },
            span,
        })
    }

    fn parse_args(&mut self) -> Result<Vec<Argument>> {
        let mut args = Vec::new();

        if self.at_simple(&TokenKind::RParen) {
            return Ok(args);
        }

        loop {
            let span = self.current_span();
            let contextual_name = match self.current_kind() {
                TokenKind::Identifier(name) => Some(name.clone()),
                TokenKind::KwFrom => Some("from".to_string()),
                _ => None,
            };
            let argument = if let Some(name) = contextual_name {
                if matches!(self.peek_kind(1), Some(TokenKind::Equal)) {
                    self.bump();
                    self.bump();
                    let value = self.parse_expr()?;
                    Argument {
                        name: Some(name),
                        value,
                        span,
                    }
                } else {
                    let value = self.parse_expr()?;
                    Argument {
                        name: None,
                        value,
                        span,
                    }
                }
            } else {
                let value = self.parse_expr()?;
                Argument {
                    name: None,
                    value,
                    span,
                }
            };

            if self.at_simple(&TokenKind::KwFor) {
                if !args.is_empty() || argument.name.is_some() {
                    return Err(self.generator_expression_error());
                }
                let clauses = match self.parse_comprehension_clauses(&TokenKind::RParen) {
                    Ok(clauses) => clauses,
                    // A comma after the clauses means more arguments follow.
                    Err(_) if self.at_simple(&TokenKind::Comma) => {
                        return Err(self.generator_expression_error());
                    }
                    Err(error) => return Err(error),
                };
                let span = argument.span;
                return Ok(vec![Argument {
                    name: None,
                    value: Expr {
                        kind: ExprKind::Comprehension {
                            output: ComprehensionOutput::Generator(Box::new(argument.value)),
                            clauses,
                        },
                        span,
                    },
                    span,
                }]);
            }
            args.push(argument);
            if !self.eat_list_comma(&TokenKind::RParen) {
                break;
            }
        }

        Ok(args)
    }

    fn is_assignment_stmt(&self) -> bool {
        let mut idx = self.index;
        if matches!(self.peek_kind_at(idx), Some(TokenKind::KwMut)) {
            idx += 1;
        }

        if !self.is_contextual_identifier_at(idx) {
            return false;
        }
        idx += 1;
        let mut saw_suffix = false;

        loop {
            if matches!(self.peek_kind_at(idx), Some(TokenKind::Dot))
                && self.is_contextual_identifier_at(idx + 1)
            {
                saw_suffix = true;
                idx += 2;
                continue;
            }

            if matches!(self.peek_kind_at(idx), Some(TokenKind::LBracket)) {
                let Some(next_idx) = self.skip_bracketed_tokens(idx) else {
                    return false;
                };
                saw_suffix = true;
                idx = next_idx;
                continue;
            }

            break;
        }

        if self.is_assignment_operator_kind(self.peek_kind_at(idx)) {
            return true;
        }

        if !saw_suffix && matches!(self.peek_kind_at(idx), Some(TokenKind::Colon)) {
            idx += 1;
            idx = self.skip_type_tokens(idx);
            return self.is_assignment_operator_kind(self.peek_kind_at(idx));
        }

        false
    }

    fn is_destructure_assignment_stmt(&self) -> bool {
        let mut idx = self.index;
        if matches!(self.peek_kind_at(idx), Some(TokenKind::KwMut)) {
            idx += 1;
        }

        let mut paren_depth = 0usize;
        let mut bracket_depth = 0usize;
        let mut brace_depth = 0usize;
        let mut saw_comma = false;
        loop {
            match self.peek_kind_at(idx) {
                Some(TokenKind::LParen) => paren_depth += 1,
                Some(TokenKind::RParen) => {
                    if paren_depth == 0 {
                        return false;
                    }
                    paren_depth -= 1;
                }
                Some(TokenKind::LBracket) => bracket_depth += 1,
                Some(TokenKind::RBracket) => {
                    if bracket_depth == 0 {
                        return false;
                    }
                    bracket_depth -= 1;
                }
                Some(TokenKind::LBrace) => brace_depth += 1,
                Some(TokenKind::RBrace) => {
                    if brace_depth == 0 {
                        return false;
                    }
                    brace_depth -= 1;
                }
                Some(TokenKind::Colon)
                    if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 && !saw_comma =>
                {
                    return false;
                }
                Some(TokenKind::Comma) if bracket_depth == 0 && brace_depth == 0 => {
                    saw_comma = true;
                }
                kind if paren_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && self.is_assignment_operator_kind(kind) =>
                {
                    return saw_comma;
                }
                Some(TokenKind::Newline | TokenKind::Eof) | None => return false,
                Some(_) => {}
            }
            idx += 1;
        }
    }

    fn parse_binding_target_sequence(
        &mut self,
        allow_unparenthesized_singleton: bool,
    ) -> Result<BindingTarget> {
        let span = self.current_span();
        let first = self.parse_binding_target_atom()?;
        if self.eat_simple(&TokenKind::Comma).is_none() {
            return Ok(first);
        }

        let mut elements = vec![first];
        if self.binding_target_sequence_terminator() {
            if allow_unparenthesized_singleton {
                return Ok(BindingTarget::Tuple { elements, span });
            }
            return Err(parse_error(
                self.current_span(),
                "an unparenthesized destructuring target cannot end with a comma; write `(name,)` for a singleton tuple target",
            ));
        }

        loop {
            elements.push(self.parse_binding_target_atom()?);
            if self.eat_simple(&TokenKind::Comma).is_none() {
                break;
            }
            if allow_unparenthesized_singleton && self.at_simple(&TokenKind::RParen) {
                break;
            }
            if self.binding_target_sequence_terminator() {
                return Err(parse_error(
                    self.current_span(),
                    "an unparenthesized destructuring target cannot end with a comma; wrap the targets in parentheses",
                ));
            }
        }

        Ok(BindingTarget::Tuple { elements, span })
    }

    fn parse_binding_target_atom(&mut self) -> Result<BindingTarget> {
        let span = self.current_span();
        if self.eat_simple(&TokenKind::LParen).is_some() {
            if self.at_simple(&TokenKind::RParen) {
                return Err(parse_error(
                    span,
                    "empty tuple binding targets are not supported",
                ));
            }
            let target = self.parse_binding_target_sequence(true)?;
            self.expect_simple(TokenKind::RParen)?;
            return Ok(target);
        }

        let rest = self.eat_simple(&TokenKind::Star).is_some();
        let name = self.expect_identifier().map_err(|_| {
            parse_error(
                self.current_span(),
                "binding targets must be names, `*name` rest targets, or recursively nested tuple targets",
            )
        })?;
        if rest {
            return Ok(BindingTarget::Rest { name, span });
        }
        Ok(BindingTarget::Name { name, span })
    }

    fn binding_target_sequence_terminator(&self) -> bool {
        self.at_simple(&TokenKind::RParen)
            || self.at_simple(&TokenKind::KwIn)
            || self.is_assignment_operator_kind(Some(self.current_kind()))
    }

    fn reject_duplicate_binding_names(&self, target: &BindingTarget) -> Result<()> {
        fn visit(
            target: &BindingTarget,
            names: &mut std::collections::BTreeSet<String>,
        ) -> Result<()> {
            match target {
                BindingTarget::Name { name, span } => {
                    if !names.insert(name.clone()) {
                        return Err(parse_error(
                            *span,
                            format!("duplicate binding target `{name}`"),
                        ));
                    }
                }
                BindingTarget::Rest { name, .. } if name == "_" => {}
                BindingTarget::Rest { name, span } => {
                    if !names.insert(name.clone()) {
                        return Err(parse_error(
                            *span,
                            format!("duplicate binding target `{name}`"),
                        ));
                    }
                }
                BindingTarget::Tuple { elements, .. } => {
                    for element in elements {
                        visit(element, names)?;
                    }
                }
            }
            Ok(())
        }

        validate_rest_targets(target, false)?;
        visit(target, &mut std::collections::BTreeSet::new())
    }

    fn parse_assign_target(&mut self) -> Result<AssignTarget> {
        let span = self.current_span();
        let name = self.expect_identifier()?;
        let mut target = AssignTarget::Name(name);

        loop {
            if self.eat_simple(&TokenKind::Dot).is_some() {
                let field = self.expect_member_name()?;
                let object = assign_target_to_expr(target, span);
                target = AssignTarget::Member {
                    object: Box::new(object),
                    field,
                };
                continue;
            }

            if self.eat_simple(&TokenKind::LBracket).is_some() {
                // A slice component stays in the index: the checker accepts
                // it for an `Array` target and rejects it for any other.
                let first = self.parse_index_component()?;
                let index = if self.eat_simple(&TokenKind::Comma).is_some() {
                    let mut elements = vec![first];
                    loop {
                        elements.push(self.parse_index_component()?);
                        if !self.eat_list_comma(&TokenKind::RBracket) {
                            break;
                        }
                    }
                    Expr {
                        span,
                        kind: ExprKind::Tuple(elements),
                    }
                } else {
                    first
                };
                self.expect_simple(TokenKind::RBracket)?;
                let object = assign_target_to_expr(target, span);
                target = AssignTarget::Index {
                    object: Box::new(object),
                    index: Box::new(index),
                };
                continue;
            }

            break;
        }

        Ok(target)
    }

    fn parse_assignment_operator(&mut self) -> Result<Option<BinaryOp>> {
        let token = self.bump();
        match token.kind {
            TokenKind::Equal => Ok(None),
            TokenKind::PlusEqual => Ok(Some(BinaryOp::Add)),
            TokenKind::MinusEqual => Ok(Some(BinaryOp::Sub)),
            TokenKind::StarEqual => Ok(Some(BinaryOp::Mul)),
            TokenKind::DoubleStarEqual => Ok(Some(BinaryOp::Pow)),
            TokenKind::SlashEqual => Ok(Some(BinaryOp::Div)),
            TokenKind::DoubleSlashEqual => Ok(Some(BinaryOp::FloorDiv)),
            TokenKind::PercentEqual => Ok(Some(BinaryOp::Mod)),
            TokenKind::AmpersandEqual => Ok(Some(BinaryOp::BitAnd)),
            TokenKind::PipeEqual => Ok(Some(BinaryOp::BitOr)),
            TokenKind::CaretEqual => Ok(Some(BinaryOp::BitXor)),
            TokenKind::ShiftLeftEqual => Ok(Some(BinaryOp::Shl)),
            TokenKind::ShiftRightEqual => Ok(Some(BinaryOp::Shr)),
            other => Err(parse_error(
                token.span,
                format!("expected assignment operator, found {:?}", other),
            )),
        }
    }

    fn is_assignment_operator_kind(&self, kind: Option<&TokenKind>) -> bool {
        matches!(
            kind,
            Some(
                TokenKind::Equal
                    | TokenKind::PlusEqual
                    | TokenKind::MinusEqual
                    | TokenKind::StarEqual
                    | TokenKind::DoubleStarEqual
                    | TokenKind::SlashEqual
                    | TokenKind::DoubleSlashEqual
                    | TokenKind::PercentEqual
                    | TokenKind::AmpersandEqual
                    | TokenKind::PipeEqual
                    | TokenKind::CaretEqual
                    | TokenKind::ShiftLeftEqual
                    | TokenKind::ShiftRightEqual
            )
        )
    }

    fn skip_type_tokens(&self, idx: usize) -> usize {
        let mut end = self.skip_type_atom_tokens(idx);
        while end > idx && matches!(self.peek_kind_at(end), Some(TokenKind::Pipe)) {
            let next = self.skip_type_atom_tokens(end + 1);
            if next == end + 1 {
                return next;
            }
            end = next;
        }
        end
    }

    fn skip_type_atom_tokens(&self, mut idx: usize) -> usize {
        while matches!(
            self.peek_kind_at(idx),
            Some(TokenKind::KwMut | TokenKind::KwOwn)
        ) {
            idx += 1;
        }

        if matches!(self.peek_kind_at(idx), Some(TokenKind::KwIndirect)) {
            idx += 1;
        }

        if matches!(self.peek_kind_at(idx), Some(TokenKind::KwDef)) {
            idx += 1;
            if !matches!(self.peek_kind_at(idx), Some(TokenKind::LParen)) {
                return idx;
            }
            idx += 1;
            if !matches!(self.peek_kind_at(idx), Some(TokenKind::RParen)) {
                loop {
                    if matches!(self.peek_kind_at(idx), Some(TokenKind::Star))
                        && matches!(self.peek_kind_at(idx + 1), Some(TokenKind::Comma))
                    {
                        idx += 2;
                    }
                    let next = self.skip_type_tokens(idx);
                    if next == idx {
                        return idx;
                    }
                    idx = next;
                    if matches!(self.peek_kind_at(idx), Some(TokenKind::Colon)) {
                        let named_type_start = idx + 1;
                        let next = self.skip_type_tokens(named_type_start);
                        if next == named_type_start {
                            return idx;
                        }
                        idx = next;
                    }
                    if matches!(self.peek_kind_at(idx), Some(TokenKind::Equal)) {
                        idx += 1;
                        let mut delimiter_depth = 0usize;
                        loop {
                            match self.peek_kind_at(idx) {
                                Some(
                                    TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace,
                                ) => delimiter_depth += 1,
                                Some(TokenKind::RParen) if delimiter_depth == 0 => break,
                                Some(
                                    TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace,
                                ) => delimiter_depth = delimiter_depth.saturating_sub(1),
                                Some(TokenKind::Comma) if delimiter_depth == 0 => break,
                                Some(TokenKind::Newline | TokenKind::Eof) | None => return idx,
                                Some(_) => {}
                            }
                            idx += 1;
                        }
                    }
                    if matches!(self.peek_kind_at(idx), Some(TokenKind::Comma)) {
                        idx += 1;
                        if matches!(self.peek_kind_at(idx), Some(TokenKind::RParen)) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
            if !matches!(self.peek_kind_at(idx), Some(TokenKind::RParen)) {
                return idx;
            }
            idx += 1;
            if !matches!(self.peek_kind_at(idx), Some(TokenKind::Arrow)) {
                return idx;
            }
            idx += 1;
            // `-> view [mut] T from name` (C9) spans the same annotation.
            let view_result = matches!(
                self.peek_kind_at(idx),
                Some(TokenKind::Identifier(name)) if name == "view"
            ) && matches!(
                self.peek_kind_at(idx + 1),
                Some(
                    TokenKind::KwMut
                        | TokenKind::KwIndirect
                        | TokenKind::KwDef
                        | TokenKind::Identifier(_)
                        | TokenKind::LParen
                )
            );
            if view_result {
                idx += 1;
                if matches!(self.peek_kind_at(idx), Some(TokenKind::KwMut)) {
                    idx += 1;
                }
            }
            let end = self.skip_type_tokens(idx);
            if view_result
                && end > idx
                && matches!(self.peek_kind_at(end), Some(TokenKind::KwFrom))
                && matches!(self.peek_kind_at(end + 1), Some(TokenKind::Identifier(_)))
            {
                return end + 2;
            }
            return end;
        }

        if matches!(self.peek_kind_at(idx), Some(TokenKind::LParen)) {
            let mut depth = 0usize;
            loop {
                match self.peek_kind_at(idx) {
                    Some(TokenKind::LParen) => depth += 1,
                    Some(TokenKind::RParen) => {
                        depth = depth.saturating_sub(1);
                        idx += 1;
                        if depth == 0 {
                            break;
                        }
                        continue;
                    }
                    Some(TokenKind::Newline | TokenKind::Eof) | None => return idx,
                    Some(_) => {}
                }
                idx += 1;
            }
            return idx;
        }

        if !self.is_contextual_identifier_at(idx) {
            return idx;
        }
        // `dyn Trait` spends two names.
        if matches!(
            self.peek_kind_at(idx),
            Some(TokenKind::Identifier(name)) if name == crate::sema::TRAIT_OBJECT_TYPE_NAME
        ) && matches!(self.peek_kind_at(idx + 1), Some(TokenKind::Identifier(_)))
        {
            idx += 1;
        }
        idx += 1;
        while matches!(self.peek_kind_at(idx), Some(TokenKind::Dot))
            && self.is_contextual_identifier_at(idx + 1)
        {
            idx += 2;
        }

        while matches!(self.peek_kind_at(idx), Some(TokenKind::LBracket)) {
            let mut depth = 0usize;
            loop {
                match self.peek_kind_at(idx) {
                    Some(TokenKind::LBracket) => depth += 1,
                    Some(TokenKind::RBracket) => {
                        depth = depth.saturating_sub(1);
                        idx += 1;
                        if depth == 0 {
                            break;
                        }
                        continue;
                    }
                    Some(_) => {}
                    None => return idx,
                }
                idx += 1;
            }
        }

        idx
    }

    fn parse_optional_for_mode(&mut self) -> Result<Option<ReceiverKind>> {
        if self.eat_simple(&TokenKind::KwOwn).is_some() {
            return Ok(Some(ReceiverKind::Value));
        }
        if self.eat_simple(&TokenKind::KwMut).is_some() {
            return Ok(Some(ReceiverKind::BorrowMut));
        }
        Ok(None)
    }

    fn parse_match_capability(&mut self) -> Result<ReceiverKind> {
        if self.eat_simple(&TokenKind::KwOwn).is_some() {
            return Ok(ReceiverKind::Value);
        }
        if self.eat_simple(&TokenKind::KwMut).is_some() {
            return Ok(ReceiverKind::BorrowMut);
        }
        Ok(ReceiverKind::Borrow)
    }

    fn starts_specialization_suffix(&self, expr: &Expr) -> bool {
        let mut idx = self.index + 1;
        loop {
            let next = self.skip_type_tokens(idx);
            if next == idx {
                return false;
            }
            idx = next;
            if matches!(self.peek_kind_at(idx), Some(TokenKind::Comma)) {
                idx += 1;
                if matches!(self.peek_kind_at(idx), Some(TokenKind::RBracket)) {
                    break;
                }
                continue;
            }
            break;
        }

        if !matches!(self.peek_kind_at(idx), Some(TokenKind::RBracket)) {
            return false;
        }

        match self.peek_kind_at(idx + 1) {
            Some(TokenKind::LParen) => {
                matches!(expr.kind, ExprKind::Name(_) | ExprKind::Member { .. })
            }
            Some(TokenKind::Dot) => specialization_target_name(expr)
                .map(is_static_specialization_target_name)
                .unwrap_or(false),
            _ => false,
        }
    }

    fn skip_bracketed_tokens(&self, start_idx: usize) -> Option<usize> {
        let mut idx = start_idx;
        let mut depth = 0usize;
        loop {
            match self.peek_kind_at(idx) {
                Some(TokenKind::LBracket) => depth += 1,
                Some(TokenKind::RBracket) => {
                    depth = depth.saturating_sub(1);
                    idx += 1;
                    if depth == 0 {
                        return Some(idx);
                    }
                    continue;
                }
                Some(_) => {}
                None => return None,
            }
            idx += 1;
        }
    }

    fn at_copy_class_start(&self) -> bool {
        matches!(
            (self.current_kind(), self.peek_kind_at(self.index + 1)),
            (TokenKind::Identifier(name), Some(TokenKind::KwClass)) if name == "copy"
        )
    }

    fn parse_format_parts(&mut self, value: &str, span: Span) -> Result<Vec<FormatPart>> {
        let mut parts = Vec::new();
        let chars = value.char_indices().collect::<Vec<_>>();
        let mut index = 0usize;
        let mut literal = String::new();

        while index < chars.len() {
            let (offset, ch) = chars[index];
            if ch == '{' && matches!(chars.get(index + 1), Some((_, '{'))) {
                literal.push('{');
                index += 2;
                continue;
            }
            if ch == '}' && matches!(chars.get(index + 1), Some((_, '}'))) {
                literal.push('}');
                index += 2;
                continue;
            }
            if ch != '{' {
                literal.push(ch);
                index += 1;
                continue;
            }

            if !literal.is_empty() {
                parts.push(FormatPart::Literal(std::mem::take(&mut literal)));
            }

            let expr_start = offset + ch.len_utf8();
            index += 1;
            let mut expr_end = None;
            let mut brace_depth = 0usize;
            let mut string_quote = None;
            let mut triple_quote = None;
            let mut escaped = false;
            while index < chars.len() {
                let (candidate_offset, candidate) = chars[index];
                if let Some(quote) = triple_quote {
                    if candidate == quote
                        && matches!(chars.get(index + 1), Some((_, next)) if *next == quote)
                        && matches!(chars.get(index + 2), Some((_, next)) if *next == quote)
                    {
                        triple_quote = None;
                        index += 3;
                    } else {
                        index += 1;
                    }
                    continue;
                }
                if let Some(quote) = string_quote {
                    if escaped {
                        escaped = false;
                    } else if candidate == '\\' {
                        escaped = true;
                    } else if candidate == quote {
                        string_quote = None;
                    }
                    index += 1;
                    continue;
                }
                match candidate {
                    '"' | '\''
                        if matches!(chars.get(index + 1), Some((_, next)) if *next == candidate)
                            && matches!(chars.get(index + 2), Some((_, next)) if *next == candidate) =>
                    {
                        triple_quote = Some(candidate);
                        index += 3;
                        continue;
                    }
                    '"' | '\'' => string_quote = Some(candidate),
                    '{' => brace_depth += 1,
                    '}' if brace_depth == 0 => {
                        expr_end = Some(candidate_offset);
                        break;
                    }
                    '}' => brace_depth -= 1,
                    _ => {}
                }
                index += 1;
            }

            let Some(expr_end) = expr_end else {
                return Err(parse_error(span, "unterminated f-string interpolation"));
            };
            let raw_expr_text = &value[expr_start..expr_end];
            let leading_ws = raw_expr_text.len() - raw_expr_text.trim_start().len();
            let expr_text = raw_expr_text.trim();
            if expr_text.is_empty() {
                return Err(parse_error(span, "f-string interpolation cannot be empty"));
            }
            let complete_parse =
                parse_expression_with_recursion_depth(expr_text, self.recursion_depth);
            let (mut expr, format_spec) = match complete_parse {
                Ok(expr) => (expr, None),
                Err(complete_error) => {
                    let mut parsed = None;
                    for colon in top_level_format_colons(expr_text).into_iter().rev() {
                        let expression_source = expr_text[..colon].trim_end();
                        if expression_source.is_empty() {
                            continue;
                        }
                        if let Ok(expr) = parse_expression_with_recursion_depth(
                            expression_source,
                            self.recursion_depth,
                        ) {
                            let spec = &expr_text[colon + 1..];
                            parsed = Some((expr, colon, spec.to_string()));
                            break;
                        }
                    }
                    let Some((expr, colon, spec)) = parsed else {
                        return Err(parse_error(
                            span,
                            format!(
                                "invalid f-string interpolation `{}`: {}",
                                expr_text, complete_error
                            ),
                        ));
                    };
                    (expr, Some((colon, spec)))
                }
            };
            let column_offset = span.column + expr_start + leading_ws + 1;
            offset_expr_span(&mut expr, span.line, column_offset);
            if let Some((colon, spec)) = format_spec
                .as_ref()
                .filter(|(_, spec)| spec.contains(['{', '}']))
            {
                // `{value:>{width}}`: the spec is itself an f-string,
                // rendered when the program runs.
                let spec_column = span.column + expr_start + leading_ws + colon + 2;
                let spec_parts =
                    self.parse_format_parts(spec, Span::new(span.line, spec_column - 2))?;
                if spec_parts
                    .iter()
                    .any(|part| matches!(part, FormatPart::Formatted { .. }))
                {
                    return Err(parse_error(
                        Span::new(span.line, spec_column),
                        "a replacement field inside a format specification cannot have its own specification",
                    ));
                }
                let generated = |column: usize, index: usize| {
                    Span::new(
                        span.line,
                        column + index * crate::diag::GENERATED_COLUMN_STRIDE,
                    )
                };
                let spec_expr = Expr {
                    kind: ExprKind::FString(spec_parts),
                    span: generated(spec_column, 301),
                };
                let value_span = expr.span;
                parts.push(FormatPart::Expr(Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(Expr {
                            kind: ExprKind::Name(crate::call::DYNAMIC_FORMAT_BUILTIN.to_string()),
                            span: generated(value_span.column, 302),
                        }),
                        args: vec![
                            Argument {
                                name: None,
                                span: value_span,
                                value: expr,
                            },
                            Argument {
                                name: None,
                                span: spec_expr.span,
                                value: spec_expr,
                            },
                        ],
                    },
                    span: generated(value_span.column, 303),
                }));
            } else if let Some((colon, spec)) = format_spec {
                parts.push(FormatPart::Formatted {
                    expr,
                    spec,
                    spec_span: Span::new(span.line, span.column + expr_start + colon + 2),
                });
            } else {
                parts.push(FormatPart::Expr(expr));
            }
            index += 1;
        }

        if !literal.is_empty() {
            parts.push(FormatPart::Literal(literal));
        }

        Ok(parts)
    }

    fn skip_newlines(&mut self) {
        while self.at_simple(&TokenKind::Newline) {
            self.bump();
        }
    }

    fn expect_keyword(&mut self, kind: TokenKind) -> Result<Token> {
        let token = self.bump();
        if token.kind == kind {
            Ok(token)
        } else {
            Err(parse_error(
                token.span,
                format!("expected {:?}, found {:?}", kind, token.kind),
            ))
        }
    }

    fn expect_simple(&mut self, kind: TokenKind) -> Result<Token> {
        self.expect_keyword(kind)
    }

    fn expect_newline(&mut self) -> Result<Token> {
        self.expect_simple(TokenKind::Newline)
    }

    fn expect_statement_terminator(&mut self) -> Result<()> {
        if self.eat_simple(&TokenKind::Newline).is_some()
            || self.at_simple(&TokenKind::Dedent)
            || matches!(
                self.tokens
                    .get(self.index.saturating_sub(1))
                    .map(|token| &token.kind),
                Some(TokenKind::Dedent)
            )
            || self.at_eof()
        {
            Ok(())
        } else {
            Err(self.error_here("expected Newline"))
        }
    }

    fn expect_match_expr_arm_terminator(&mut self) -> Result<()> {
        if self.eat_simple(&TokenKind::Newline).is_some()
            || self.at_simple(&TokenKind::Dedent)
            || matches!(
                self.tokens
                    .get(self.index.saturating_sub(1))
                    .map(|token| &token.kind),
                Some(TokenKind::Dedent)
            )
            || self.at_eof()
        {
            Ok(())
        } else {
            Err(self.error_here("expected Newline"))
        }
    }

    fn expect_identifier(&mut self) -> Result<String> {
        self.expect_identifier_with_span().map(|(name, _)| name)
    }

    fn expect_identifier_with_span(&mut self) -> Result<(String, Span)> {
        let token = self.bump();
        let span = token.span;
        match token.kind {
            TokenKind::Identifier(name) => Ok((name, span)),
            TokenKind::KwFrom => Ok(("from".to_string(), span)),
            _ => Err(parse_error(span, "expected identifier")),
        }
    }

    fn expect_member_name(&mut self) -> Result<String> {
        let token = self.bump();
        match token.kind {
            TokenKind::Identifier(name) => Ok(name),
            TokenKind::KwFrom => Ok("from".to_string()),
            other => Err(parse_error(
                token.span,
                format!("expected member name, found {:?}", other),
            )),
        }
    }

    /// Consumes one list separator. Returns `false` when the list ends:
    /// there is no comma, or the comma is a trailing comma before `close`.
    fn eat_list_comma(&mut self, close: &TokenKind) -> bool {
        self.eat_simple(&TokenKind::Comma).is_some() && !self.at_simple(close)
    }

    fn eat_simple(&mut self, kind: &TokenKind) -> Option<Token> {
        if self.at_simple(kind) {
            Some(self.bump())
        } else {
            None
        }
    }

    fn at_simple(&self, kind: &TokenKind) -> bool {
        self.current_kind() == kind
    }

    fn at_keyword_class(&self) -> bool {
        self.at_simple(&TokenKind::KwClass)
    }

    fn at_keyword_enum(&self) -> bool {
        self.at_simple(&TokenKind::KwEnum)
    }

    fn at_keyword_def(&self) -> bool {
        self.at_simple(&TokenKind::KwDef)
    }

    fn at_keyword_extern(&self) -> bool {
        self.at_simple(&TokenKind::KwExtern)
    }

    fn at_keyword_trait(&self) -> bool {
        self.at_simple(&TokenKind::KwTrait)
    }

    fn at_keyword_impl(&self) -> bool {
        self.at_simple(&TokenKind::KwImpl)
    }

    fn at_keyword_import(&self) -> bool {
        self.at_simple(&TokenKind::KwImport)
    }

    fn at_keyword_from(&self) -> bool {
        self.at_simple(&TokenKind::KwFrom)
    }

    fn at_from_import_start(&self) -> bool {
        if !self.at_keyword_from() {
            return false;
        }

        let mut index = self.index + 1;
        if !self.is_contextual_identifier_at(index) {
            return false;
        }
        index += 1;
        while matches!(self.peek_kind_at(index), Some(TokenKind::Dot))
            && self.is_contextual_identifier_at(index + 1)
        {
            index += 2;
        }
        matches!(self.peek_kind_at(index), Some(TokenKind::KwImport))
    }

    fn is_contextual_identifier_at(&self, index: usize) -> bool {
        matches!(
            self.peek_kind_at(index),
            Some(TokenKind::Identifier(_) | TokenKind::KwFrom)
        )
    }

    fn at_eof(&self) -> bool {
        self.at_simple(&TokenKind::Eof)
    }

    fn current_kind(&self) -> &TokenKind {
        &self.tokens[self.index].kind
    }

    fn current_span(&self) -> Span {
        self.tokens[self.index].span
    }

    fn peek_kind(&self, offset: usize) -> Option<&TokenKind> {
        self.tokens
            .get(self.index + offset)
            .map(|token| &token.kind)
    }

    fn peek_kind_at(&self, index: usize) -> Option<&TokenKind> {
        self.tokens.get(index).map(|token| &token.kind)
    }

    fn bump(&mut self) -> Token {
        let token = self.tokens[self.index].clone();
        self.index += 1;
        token
    }

    fn at_match_expr_end(&self) -> bool {
        self.at_simple(&TokenKind::Dedent)
    }

    fn error_here(&self, message: impl Into<String>) -> Diagnostic {
        parse_error(self.current_span(), message)
    }
}

/// Finds colons that are outside every nested expression delimiter. Parsing
/// the complete interpolation is attempted first, so slice and dictionary
/// colons remain expression syntax whenever the complete text is valid Aura.
fn top_level_format_colons(source: &str) -> Vec<usize> {
    let mut colons = Vec::new();
    let mut delimiters = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for (offset, ch) in source.char_indices() {
        if let Some(active_quote) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => delimiters.push(ch),
            ')' | ']' | '}' => {
                delimiters.pop();
            }
            ':' if delimiters.is_empty() => colons.push(offset),
            _ => {}
        }
    }
    colons
}

fn specialization_target_name(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.as_str()),
        ExprKind::Member { field, .. } => Some(field.as_str()),
        _ => None,
    }
}

fn is_static_specialization_target_name(name: &str) -> bool {
    matches!(name, "list" | "dict" | "set")
        || name
            .chars()
            .next()
            .map(|ch| ch.is_ascii_uppercase())
            .unwrap_or(false)
}

fn assign_target_to_expr(target: AssignTarget, span: Span) -> Expr {
    match target {
        AssignTarget::Name(name) => Expr {
            kind: ExprKind::Name(name),
            span,
        },
        AssignTarget::Member { object, field } => Expr {
            kind: ExprKind::Member { object, field },
            span,
        },
        AssignTarget::Index { object, index } => Expr {
            kind: ExprKind::Index { object, index },
            span,
        },
    }
}

fn offset_expr_span(expr: &mut Expr, line: usize, column_offset: usize) {
    expr.span.line = line;
    expr.span.column += column_offset;

    match &mut expr.kind {
        ExprKind::IsNone {
            value,
            operator_span,
            ..
        } => {
            operator_span.line = line;
            operator_span.column += column_offset;
            offset_expr_span(value, line, column_offset);
        }
        ExprKind::Unary { expr: inner, .. } | ExprKind::Try(inner) | ExprKind::Group(inner) => {
            offset_expr_span(inner, line, column_offset)
        }
        ExprKind::Cast { expr: inner, .. } => offset_expr_span(inner, line, column_offset),
        ExprKind::Binary { left, right, .. } => {
            offset_expr_span(left, line, column_offset);
            offset_expr_span(right, line, column_offset);
        }
        ExprKind::Conditional {
            then_expr,
            condition,
            else_expr,
        } => {
            offset_expr_span(then_expr, line, column_offset);
            offset_expr_span(condition, line, column_offset);
            offset_expr_span(else_expr, line, column_offset);
        }
        ExprKind::Lambda { params, body, .. } => {
            for param in params {
                param.span.line = line;
                param.span.column += column_offset;
            }
            if let crate::ast::ClosureBody::Expression(value) = body {
                offset_expr_span(value, line, column_offset);
            }
        }
        ExprKind::Membership {
            value,
            container,
            operator_span,
            ..
        } => {
            operator_span.line = line;
            operator_span.column += column_offset;
            offset_expr_span(value, line, column_offset);
            offset_expr_span(container, line, column_offset);
        }
        ExprKind::CompareChain { first, links } => {
            offset_expr_span(first, line, column_offset);
            for link in links {
                link.op_span.line = line;
                link.op_span.column += column_offset;
                offset_expr_span(&mut link.operand, line, column_offset);
            }
        }
        ExprKind::Tuple(elements) | ExprKind::List(elements) => {
            for element in elements {
                offset_expr_span(element, line, column_offset);
            }
        }
        ExprKind::Set(elements) => {
            for element in elements {
                offset_expr_span(element, line, column_offset);
            }
        }
        ExprKind::Map(entries) => {
            for entry in entries {
                offset_expr_span(&mut entry.key, line, column_offset);
                offset_expr_span(&mut entry.value, line, column_offset);
            }
        }
        ExprKind::Comprehension { output, clauses } => {
            match output {
                ComprehensionOutput::List(element)
                | ComprehensionOutput::Set(element)
                | ComprehensionOutput::Generator(element) => {
                    offset_expr_span(element, line, column_offset);
                }
                ComprehensionOutput::Map { key, value } => {
                    offset_expr_span(key, line, column_offset);
                    offset_expr_span(value, line, column_offset);
                }
            }
            for clause in clauses {
                clause.span.line = line;
                clause.span.column += column_offset;
                offset_binding_target_span(&mut clause.target, line, column_offset);
                offset_expr_span(&mut clause.iterable, line, column_offset);
                for filter in &mut clause.filters {
                    offset_expr_span(filter, line, column_offset);
                }
            }
        }
        ExprKind::Call { callee, args } => {
            offset_expr_span(callee, line, column_offset);
            for argument in args {
                argument.span.line = line;
                argument.span.column += column_offset;
                offset_expr_span(&mut argument.value, line, column_offset);
            }
        }
        ExprKind::Specialize {
            expr: inner,
            type_args,
        } => {
            offset_expr_span(inner, line, column_offset);
            for type_arg in type_args {
                offset_type_ref_span(type_arg, line, column_offset);
            }
        }
        ExprKind::Member { object, .. } => offset_expr_span(object, line, column_offset),
        ExprKind::Index { object, index } => {
            offset_expr_span(object, line, column_offset);
            offset_expr_span(index, line, column_offset);
        }
        ExprKind::Slice {
            object,
            start,
            end,
            colon_span,
        } => {
            offset_expr_span(object, line, column_offset);
            if let Some(start) = start {
                offset_expr_span(start, line, column_offset);
            }
            if let Some(end) = end {
                offset_expr_span(end, line, column_offset);
            }
            colon_span.line = line;
            colon_span.column += column_offset;
        }
        ExprKind::Match {
            scrutinee, arms, ..
        } => {
            offset_expr_span(scrutinee, line, column_offset);
            for arm in arms {
                arm.span.line = line;
                arm.span.column += column_offset;
                offset_expr_span(&mut arm.value, line, column_offset);
            }
        }
        ExprKind::Name(_)
        | ExprKind::Int(_)
        | ExprKind::DurationNanos(_)
        | ExprKind::BuiltinOmitted
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_) => {}
        ExprKind::FString(parts) => {
            for part in parts {
                match part {
                    FormatPart::Expr(inner) | FormatPart::Formatted { expr: inner, .. } => {
                        offset_expr_span(inner, line, column_offset);
                    }
                    FormatPart::Literal(_) => {}
                }
            }
        }
    }
}

fn offset_binding_target_span(target: &mut BindingTarget, line: usize, column_offset: usize) {
    match target {
        BindingTarget::Name { span, .. } | BindingTarget::Rest { span, .. } => {
            span.line = line;
            span.column += column_offset;
        }
        BindingTarget::Tuple { elements, span } => {
            span.line = line;
            span.column += column_offset;
            for element in elements {
                offset_binding_target_span(element, line, column_offset);
            }
        }
    }
}

fn looks_like_lambda_type_annotation(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(name) => {
            name.chars().next().is_some_and(char::is_uppercase)
                || matches!(
                    name.as_str(),
                    "bool"
                        | "int"
                        | "int8"
                        | "int16"
                        | "int32"
                        | "int64"
                        | "int128"
                        | "intsize"
                        | "uint8"
                        | "uint16"
                        | "uint32"
                        | "uint64"
                        | "uint128"
                        | "uintsize"
                        | "float32"
                        | "float64"
                )
        }
        ExprKind::Specialize { expr, .. } | ExprKind::Group(expr) => {
            looks_like_lambda_type_annotation(expr)
        }
        ExprKind::Index { object, index } => {
            matches!(
                &object.kind,
                ExprKind::Name(name) if name.chars().next().is_some_and(char::is_uppercase)
            ) && looks_like_lambda_type_annotation(index)
        }
        ExprKind::Slice { .. } => false,
        ExprKind::Tuple(elements) => elements.iter().all(looks_like_lambda_type_annotation),
        _ => false,
    }
}

fn offset_type_ref_span(type_ref: &mut TypeRef, line: usize, column_offset: usize) {
    type_ref.span.line = line;
    type_ref.span.column += column_offset;
    match &mut type_ref.kind {
        TypeRefKind::Callable { signature, .. } => {
            offset_type_ref_span(signature, line, column_offset)
        }
        TypeRefKind::Named { args, .. } | TypeRefKind::Tuple(args) | TypeRefKind::Union(args) => {
            for arg in args {
                offset_type_ref_span(arg, line, column_offset);
            }
        }
        TypeRefKind::Function {
            params,
            return_type,
            view_return,
        } => {
            for param in params {
                param.span.line = line;
                param.span.column += column_offset;
                offset_type_ref_span(&mut param.ty, line, column_offset);
            }
            offset_type_ref_span(return_type, line, column_offset);
            if let Some(view_return) = view_return {
                view_return.span.line = line;
                view_return.span.column += column_offset;
            }
        }
    }
}

/// The parts of a slice component of an index, `start:end:step`, each
/// `None` when omitted. `colon_span` is the first colon.
pub(crate) struct ArrayAxisSlice<'a> {
    pub start: Option<&'a Expr>,
    pub end: Option<&'a Expr>,
    pub step: Option<&'a Expr>,
    pub colon_span: Span,
}

/// Reads `component` as a slice inside an index: a call of the hidden
/// stepped-slice builtin whose object is omitted. `None` for an ordinary
/// index expression.
pub(crate) fn array_axis_slice_parts(component: &Expr) -> Option<ArrayAxisSlice<'_>> {
    let ExprKind::Call { callee, args } = &component.kind else {
        return None;
    };
    if !matches!(&callee.kind, ExprKind::Name(name) if name == STEPPED_SLICE_BUILTIN) {
        return None;
    }
    let [object, start, end, step] = args.as_slice() else {
        return None;
    };
    if !matches!(object.value.kind, ExprKind::BuiltinOmitted) {
        return None;
    }
    fn written(argument: &Argument) -> Option<&Expr> {
        (!matches!(argument.value.kind, ExprKind::BuiltinOmitted)).then_some(&argument.value)
    }
    Some(ArrayAxisSlice {
        start: written(start),
        end: written(end),
        step: written(step),
        colon_span: callee.span,
    })
}

/// Whether any component of `index` is a slice.
pub(crate) fn index_has_slice(index: &Expr) -> bool {
    match &index.kind {
        ExprKind::Tuple(elements) => elements
            .iter()
            .any(|element| array_axis_slice_parts(element).is_some()),
        _ => array_axis_slice_parts(index).is_some(),
    }
}

/// `object[start:end]` or `object[start:end:step]` for a slice that is the
/// whole index. A slice without a step is an [`ExprKind::Slice`], and one
/// with a step is a call of the stepped-slice builtin on `object`.
fn single_axis_slice(object: Expr, slice: ArrayAxisSlice<'_>) -> Expr {
    let span = object.span;
    let colon_span = slice.colon_span;
    let boxed = |part: Option<&Expr>| part.cloned().map(Box::new);
    let Some(step) = slice.step else {
        return Expr {
            kind: ExprKind::Slice {
                object: Box::new(object),
                start: boxed(slice.start),
                end: boxed(slice.end),
                colon_span,
            },
            span,
        };
    };
    let argument = |value: Expr| Argument {
        span: value.span,
        name: None,
        value,
    };
    let omitted = |endpoint: Option<&Expr>| {
        endpoint.cloned().unwrap_or(Expr {
            kind: ExprKind::BuiltinOmitted,
            span: colon_span,
        })
    };
    Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr {
                kind: ExprKind::Name(STEPPED_SLICE_BUILTIN.to_string()),
                span: colon_span,
            }),
            args: vec![
                argument(object),
                argument(omitted(slice.start)),
                argument(omitted(slice.end)),
                argument(step.clone()),
            ],
        },
        span,
    }
}

/// The expression a byte-string literal stands for, a fresh `list[uint8]`.
/// ASCII bytes are the UTF-8 bytes of the same text, so the literal is
/// `"...".to_bytes()`, one copy. Any other literal is the list of its bytes,
/// each written as `N as uint8`.
fn bytes_literal_expr(bytes: &[u8], span: Span) -> Expr {
    if let Some(text) = std::str::from_utf8(bytes).ok().filter(|_| bytes.is_ascii()) {
        return Expr {
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    kind: ExprKind::Member {
                        object: Box::new(Expr {
                            kind: ExprKind::String(text.to_string()),
                            span,
                        }),
                        field: "to_bytes".to_string(),
                    },
                    span,
                }),
                args: Vec::new(),
            },
            span,
        };
    }
    let elements = bytes
        .iter()
        .map(|byte| Expr {
            kind: ExprKind::Cast {
                expr: Box::new(Expr {
                    kind: ExprKind::Int(u128::from(*byte)),
                    span,
                }),
                ty: TypeRef::named("uint8", Vec::new(), false, span),
            },
            span,
        })
        .collect();
    Expr {
        kind: ExprKind::List(elements),
        span,
    }
}

#[cfg(test)]
#[path = "parser_tests.rs"]
mod tests;

/// The local a `ghost name` declares.
pub(crate) fn ghost_name(name: &str) -> String {
    format!("ghost {name}")
}

/// Whether `name` is a local a `ghost` statement declares.
pub(crate) fn is_ghost_name(name: &str) -> bool {
    name.starts_with("ghost ")
}

fn rename_ghost_reads(ghosts: &std::collections::BTreeSet<String>, expr: &mut Expr) {
    if let ExprKind::Name(name) = &mut expr.kind {
        if ghosts.contains(name.as_str()) {
            *name = ghost_name(name);
        }
        return;
    }
    expr.for_each_child_mut(&mut |child| rename_ghost_reads(ghosts, child));
}

/// Whether `expr` reads a `ghost` local. Such a condition is erased when the
/// program runs, as the local is.
pub(crate) fn mentions_ghost(expr: &Expr) -> bool {
    fn visit(expr: &mut Expr, found: &mut bool) {
        if *found {
            return;
        }
        if let ExprKind::Name(name) = &expr.kind {
            *found = is_ghost_name(name);
            return;
        }
        expr.for_each_child_mut(&mut |child| visit(child, found));
    }
    let mut found = false;
    visit(&mut expr.clone(), &mut found);
    found
}

/// The name that spells a C array in a field of an `extern "C"` class.
const C_ARRAY_TYPE_NAME: &str = "array";

/// Rewrites `array[T, N]` to `list[T]` in the type of a field of an
/// `extern "C"` class, and appends `N` to `lengths`. An array of arrays
/// gives the outer length first. `array` is how a `list[T]` of exactly `N`
/// elements is laid out in C and names no type of its own.
fn take_c_array(ty: &mut TypeRef, lengths: &mut Vec<usize>) -> Result<()> {
    let span = ty.span;
    let TypeRefKind::Named { name, args } = &mut ty.kind else {
        return Ok(());
    };
    if name != C_ARRAY_TYPE_NAME {
        return Ok(());
    }
    let length = match args.as_slice() {
        [_, TypeRef {
            kind: TypeRefKind::Named { name, args },
            ..
        }] if args.is_empty() => name.parse::<usize>().ok(),
        _ => None,
    };
    let Some(length) = length.filter(|length| (1..=C_ARRAY_MAX_LENGTH).contains(length)) else {
        return Err(parse_error(
            span,
            format!(
                "a C array field is written `array[T, N]`, where `N` is a whole number from 1 to {C_ARRAY_MAX_LENGTH}"
            ),
        ));
    };
    args.pop();
    *name = "list".to_string();
    lengths.push(length);
    take_c_array(&mut args[0], lengths)
}

/// The most elements one C array field holds.
/// The scalar types a member of an `extern "C" union` can have.
const C_SCALAR_TYPE_NAMES: [&str; 11] = [
    "bool", "int8", "int16", "int32", "int64", "uint8", "uint16", "uint32", "uint64", "float32",
    "float64",
];
const C_ARRAY_MAX_LENGTH: usize = 1 << 20;

/// Rewrites `ptr[T]` to `list[T]` in the type of an extern parameter, and
/// reports whether it was there. `ptr[T]` is how a `list[T]` crosses as a
/// pointer to its first element and names no type of its own.
fn take_pointer(ty: &mut TypeRef) -> bool {
    match &mut ty.kind {
        TypeRefKind::Named { name, args } if name == "ptr" && args.len() == 1 => {
            *name = "list".to_string();
            true
        }
        _ => false,
    }
}

/// Rewrites `cstr` to `str` in the parameters of a callback type, the
/// `def(...) -> T` type of an extern parameter. A callback takes text only
/// as C text, so a `str` written there is refused.
fn take_callback_c_strings(ty: &mut TypeRef) -> Result<()> {
    let TypeRefKind::Function {
        params,
        return_type,
        ..
    } = &mut ty.kind
    else {
        return Ok(());
    };
    if matches!(&return_type.kind, TypeRefKind::Named { name, args } if name == "cstr" && args.is_empty())
    {
        return Err(parse_error(
            return_type.span,
            "a callback cannot return `cstr`: nothing would own the text once the function returns",
        ));
    }
    for param in params {
        match &mut param.ty.kind {
            TypeRefKind::Named { name, args } if name == "cstr" && args.is_empty() => {
                *name = "str".to_string();
            }
            TypeRefKind::Named { name, args } if name == "str" && args.is_empty() => {
                return Err(parse_error(
                    param.ty.span,
                    "a callback takes text as `cstr`: C passes a pointer to NUL-terminated bytes, with no length",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Rewrites `cstr`, alone or as a member of a union, to `str` in the type
/// of an extern parameter or result, and reports whether it was there.
/// `cstr` is the C spelling of an Aura `str` and names no type of its own.
fn take_c_string(ty: &mut TypeRef) -> bool {
    match &mut ty.kind {
        TypeRefKind::Named { name, args } if name == "cstr" && args.is_empty() => {
            *name = "str".to_string();
            true
        }
        TypeRefKind::Union(members) => {
            // Every member is rewritten, so the walk does not stop early.
            let mut found = false;
            for member in members {
                found |= take_c_string(member);
            }
            found
        }
        _ => false,
    }
}
