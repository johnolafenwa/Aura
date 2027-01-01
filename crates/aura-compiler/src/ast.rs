use crate::diag::Span;
use crate::integer::IntegerValue;
pub use aura_core::ops::{BinaryOp, ReceiverKind, UnaryOp};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

/// Declaration documentation recorded from a first-slot triple-quoted string.
///
/// `text` is the literal's exact decoded content. Presentation layers derive a
/// readable form with [`normalize_docstring`]; the stored text is never
/// rewritten. Documentation produces no executable statement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DocString {
    pub text: String,
    pub span: Span,
}

/// The shared presentation normalization for docstrings.
///
/// Leading and trailing blank lines are removed, the first line keeps its own
/// text after its leading spaces, the smallest space indentation of the
/// remaining non-blank lines is removed from each of them, and trailing
/// spaces are removed from every line. Tabs are content.
pub fn normalize_docstring(text: &str) -> String {
    let mut lines = text.split('\n').collect::<Vec<_>>();
    while lines
        .first()
        .is_some_and(|line| line.trim_matches(' ').is_empty())
    {
        lines.remove(0);
    }
    while lines
        .last()
        .is_some_and(|line| line.trim_matches(' ').is_empty())
    {
        lines.pop();
    }
    let Some((first, rest)) = lines.split_first() else {
        return String::new();
    };
    let margin = rest
        .iter()
        .filter(|line| !line.trim_matches(' ').is_empty())
        .map(|line| line.len() - line.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);
    let mut normalized = vec![first.trim_start_matches(' ').trim_end_matches(' ')];
    for line in rest {
        let line = if line.trim_matches(' ').is_empty() {
            ""
        } else {
            &line[margin..]
        };
        normalized.push(line.trim_end_matches(' '));
    }
    normalized.join("\n")
}

/// The entries of a docstring's `Args:` section, as `(name, description)`.
///
/// The section starts at a line that reads `Args:` after normalization. Each
/// entry is `name: description`, indented under the heading. Lines indented
/// further than the entry continue its description. The section ends at the
/// first non-blank line indented no deeper than the heading. The compiler does
/// not validate the section; it is presentation data.
pub fn docstring_args(text: &str) -> Vec<(String, String)> {
    let normalized = normalize_docstring(text);
    let lines = normalized.split('\n').collect::<Vec<_>>();
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let Some(heading) = lines.iter().position(|line| line.trim() == "Args:") else {
        return Vec::new();
    };
    let heading_indent = indent(lines[heading]);
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut entry_indent = None;
    for line in &lines[heading + 1..] {
        if line.trim().is_empty() {
            continue;
        }
        let line_indent = indent(line);
        if line_indent <= heading_indent {
            break;
        }
        let entry_level = *entry_indent.get_or_insert(line_indent);
        let text = line.trim();
        let entry = (line_indent <= entry_level)
            .then(|| text.split_once(':'))
            .flatten()
            .filter(|(name, _)| {
                !name.is_empty() && name.chars().all(|ch| ch == '_' || ch.is_alphanumeric())
            });
        match (entry, entries.last_mut()) {
            (Some((name, description)), _) => {
                entries.push((name.to_string(), description.trim().to_string()));
            }
            (None, Some((_, description))) => {
                if !description.is_empty() {
                    description.push('\n');
                }
                description.push_str(text);
            }
            (None, None) => {}
        }
    }
    entries
}

/// A normalized docstring without its `Args:` section, for pages that list
/// the parameters separately.
pub fn docstring_without_args(normalized: &str) -> String {
    let lines = normalized.split('\n').collect::<Vec<_>>();
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let Some(heading) = lines.iter().position(|line| line.trim() == "Args:") else {
        return normalized.to_string();
    };
    let heading_indent = indent(lines[heading]);
    let end = lines[heading + 1..]
        .iter()
        .position(|line| !line.trim().is_empty() && indent(line) <= heading_indent)
        .map_or(lines.len(), |offset| heading + 1 + offset);
    let mut kept = lines[..heading].to_vec();
    kept.extend_from_slice(&lines[end..]);
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept.pop();
    }
    kept.join("\n")
}

/// The first non-empty line of a normalized docstring, truncated to
/// `limit` Unicode scalar values with a trailing ellipsis.
pub fn docstring_summary(text: &str, limit: usize) -> Option<String> {
    let normalized = normalize_docstring(text);
    let line = normalized.lines().find(|line| !line.trim().is_empty())?;
    let line = line.trim();
    if line.chars().count() > limit {
        let mut summary = line.chars().take(limit).collect::<String>();
        summary.push('\u{2026}');
        Some(summary)
    } else {
        Some(line.to_string())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Module {
    /// Zero-based, half-open line ranges of discarded conditional suites.
    #[serde(skip)]
    pub inactive_lines: Vec<std::ops::Range<usize>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub module_asm: Vec<String>,
    #[serde(skip)]
    pub asm_span: Option<Span>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocString>,
    pub imports: Vec<ImportDecl>,
    pub constants: Vec<ConstantDecl>,
    pub items: Vec<Item>,
    pub top_level_stmts: Vec<Stmt>,
}

impl Module {
    /// Whether the module steps outside Aura's memory safety, which only a
    /// package with `allow_ffi = true` may do: it holds an FFI declaration
    /// or imports the `mem` module.
    pub fn uses_ffi(&self) -> bool {
        self.asm_span.is_some()
            || self.items.iter().any(Item::declares_ffi)
            || self.imports.iter().any(|import| match &import.kind {
                ImportKind::Module { path, .. } => path == &["mem"],
                ImportKind::From { module_path, .. } => module_path == &["mem"],
            })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ConstantDecl {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Box<crate::machine_data::DataPlacement>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mutable: bool,
    pub public: bool,
    pub name: String,
    pub annotation: Option<TypeRef>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum Item {
    TypeAlias(TypeAliasDecl),
    Class(ClassDecl),
    Enum(EnumDecl),
    ExternFunction(ExternFunctionDecl),
    ExternOpaqueClass(ExternOpaqueClassDecl),
    Function(FunctionDecl),
    Trait(TraitDecl),
    Impl(ImplDecl),
}

impl Item {
    pub fn name(&self) -> &str {
        match self {
            Item::TypeAlias(alias) => &alias.name,
            Item::Class(class_decl) => &class_decl.name,
            Item::Enum(enum_decl) => &enum_decl.name,
            Item::ExternFunction(function_decl) => &function_decl.name,
            Item::ExternOpaqueClass(class_decl) => &class_decl.name,
            Item::Function(function_decl) => &function_decl.name,
            Item::Trait(trait_decl) => &trait_decl.name,
            Item::Impl(impl_decl) => &impl_decl.trait_name,
        }
    }

    /// Whether the item is an FFI declaration, which only a package that
    /// opts in may hold: an extern function, an opaque handle, or an
    /// `extern "C" class`.
    pub fn declares_ffi(&self) -> bool {
        match self {
            Item::ExternFunction(_) | Item::ExternOpaqueClass(_) => true,
            Item::Class(class_decl) => class_decl.c_layout,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TypeAliasDecl {
    pub public: bool,
    pub name: String,
    pub type_params: Vec<String>,
    pub type_param_bounds: BTreeMap<String, Vec<TypeRef>>,
    pub target: TypeRef,
    pub span: Span,
    /// The `requires` and `ensures` of a callable alias's indented block:
    /// what every function value of the alias's type accepts and promises,
    /// which `aura verify` proves where a function becomes one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<ContractClause>,
    /// `type Name = T where condition`: the condition about `self` that
    /// every parameter, result and field of this type is refined with.
    #[serde(skip)]
    pub refinement: Option<crate::parser::Refinement>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportDecl {
    pub kind: ImportKind,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum ImportKind {
    Module {
        path: Vec<String>,
        alias: Option<String>,
    },
    From {
        module_path: Vec<String>,
        names: Vec<ImportName>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportName {
    pub name: String,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClassDecl {
    pub public: bool,
    pub copy: bool,
    pub name: String,
    pub type_params: Vec<String>,
    pub type_param_bounds: BTreeMap<String, Vec<TypeRef>>,
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<FunctionDecl>,
    pub span: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocString>,
    /// Whether the class was declared `extern "C" class`: a `copy` class of
    /// fields only, which crosses the C boundary laid out as a C struct of
    /// those fields in order.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub c_layout: bool,
    #[serde(skip_serializing_if = "crate::c_layout::LayoutControls::is_default")]
    pub layout_controls: crate::c_layout::LayoutControls,
    /// The fields of an `extern "C"` class that are C arrays, each with
    /// its lengths, the outer array first. The type of such a field is a
    /// `list` nested once per length.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub c_arrays: BTreeMap<String, Vec<usize>>,
    /// For the class of an `extern "C" union`, the name of the class in
    /// the same module whose fields are the union's members. The union's
    /// own class holds its bytes, and crosses the C boundary laid out as a
    /// C union of those members.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c_union: Option<String>,
}

/// The name of the class the parser declares to hold the members of the
/// `extern "C" union` `name`.
pub fn c_union_members_class(name: &str) -> String {
    format!("__{name}_members")
}

/// The union whose members the class `name` holds, when the parser
/// declared the class for an `extern "C" union`.
pub fn c_union_of_members_class(name: &str) -> Option<&str> {
    name.strip_prefix("__")?.strip_suffix("_members")
}

#[derive(Clone, Debug, Serialize)]
pub struct FieldDecl {
    pub public: bool,
    pub name: String,
    pub ty: TypeRef,
    pub default: Option<Expr>,
    pub span: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocString>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EnumDecl {
    pub public: bool,
    pub name: String,
    pub type_params: Vec<String>,
    pub type_param_bounds: BTreeMap<String, Vec<TypeRef>>,
    pub variants: Vec<EnumVariantDecl>,
    pub span: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocString>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EnumVariantDecl {
    pub name: String,
    pub payloads: Vec<EnumPayloadFieldDecl>,
    pub named_payloads: bool,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct EnumPayloadFieldDecl {
    pub name: Option<String>,
    pub ty: TypeRef,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct FunctionDecl {
    pub public: bool,
    pub name: String,
    pub type_params: Vec<String>,
    pub type_param_bounds: BTreeMap<String, Vec<TypeRef>>,
    pub receiver: Option<ReceiverKind>,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    pub view_return: Option<ViewReturn>,
    pub body: Vec<Stmt>,
    pub span: Span,
    /// The span of the `@property` marker when this method declares a
    /// read-only computed property.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property: Option<Span>,
    /// The decorator expressions written above a function or method, top
    /// to bottom.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decorators: Vec<Decorator>,
    /// `@verified` or `@trusted("reason")`: what the function promises
    /// about its proof status (ADR-0221). The marker is not a decorator
    /// call and is kept out of [`FunctionDecl::decorators`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof: Option<ProofMarker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<Box<crate::machine_attributes::MachineAttributes>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocString>,
    /// The `requires` and `ensures` clauses at the top of the body, in
    /// source order. They are part of the signature, not body statements.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<ContractClause>,
    /// `spec def`: a pure helper that only contract clauses and other
    /// `spec def` bodies may call.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spec: bool,
    /// `lemma def`: a proof the verifier checks once and then relies on at
    /// each call. A call written as a statement is erased at run time.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lemma: bool,
    /// `opaque spec def`: contracts see only the name, not the body, until
    /// a `reveal` statement shows it (ADR-0242).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub opaque: bool,
    /// `export "C" def`: the ABI string. A freestanding build defines the
    /// function under its own name as a symbol with that calling
    /// convention. Every other build compiles it as an ordinary function.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export: Option<String>,
    /// The spec-quality lints `@allow("...")` turns off for this function
    /// (ADR-0231), by name: see [`SPEC_LINT_NAMES`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_lints: Vec<String>,
}

/// The spec-quality lints a function can turn off with `@allow("name")`
/// (ADR-0231), in the order of their codes AU5170 to AU5173.
pub const SPEC_LINT_NAMES: [&str; 4] = [
    "missing-contract",
    "ensures-ignores-result",
    "vacuous-ensures",
    "unused-requires",
];

/// The contextual keyword of an `example` clause (ADR-0232).
pub const EXAMPLE_KEYWORD: &str = "example";

/// Prefix of the hidden module-level function an `example` clause becomes:
/// `__aura_example_<n>_<function>`, which asserts the example. `aura test`
/// runs it and `aura verify` checks it against the contract.
pub const EXAMPLE_FUNCTION_PREFIX: &str = "__aura_example_";

/// Prefix of the message of the `assert` an example function makes. The
/// verifier reads it to check the example against the contract.
pub const EXAMPLE_MESSAGE_PREFIX: &str = "`example`: ";

/// The function an example function's name `name` belongs to, and the
/// example's number within it, counted from 1.
pub fn example_owner(name: &str) -> Option<(&str, usize)> {
    let rest = name.strip_prefix(EXAMPLE_FUNCTION_PREFIX)?;
    let (number, owner) = rest.split_once('_')?;
    Some((owner, number.parse().ok()?))
}

/// Suffix on the unspellable method name of a computed property's setter.
pub const PROPERTY_SETTER_SUFFIX: &str = "$setter";

/// The contextual keyword of a yield statement.
pub const YIELD_KEYWORD: &str = "yield";

/// The callee name a parsed `yield value` statement carries until the
/// generator pass rewrites it. The trailing space keeps source from naming it.
pub const YIELD_MARKER: &str = "yield ";

/// The hidden method that checks a class's `invariant` clauses. The parser
/// adds it to every class that declares one; it borrows `self` and checks
/// each clause on entry.
pub const CLASS_INVARIANT_METHOD: &str = "__invariant__";

/// Which promise a contract clause states.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ContractKind {
    /// `requires condition`: the caller promises it on entry.
    Requires,
    /// `ensures condition`: the function promises it on return.
    Ensures,
    /// `invariant condition`: holds on every pass of a loop, or whenever a
    /// class's object is visible to code outside its methods.
    Invariant,
    /// `decreases measure`: a `while` loop's non-negative integer measure
    /// that every iteration makes smaller.
    Decreases,
}

impl ContractKind {
    pub const fn keyword(self) -> &'static str {
        match self {
            ContractKind::Requires => "requires",
            ContractKind::Ensures => "ensures",
            ContractKind::Invariant => "invariant",
            ContractKind::Decreases => "decreases",
        }
    }

    pub fn from_keyword(word: &str) -> Option<Self> {
        match word {
            "requires" => Some(ContractKind::Requires),
            "ensures" => Some(ContractKind::Ensures),
            "invariant" => Some(ContractKind::Invariant),
            "decreases" => Some(ContractKind::Decreases),
            _ => None,
        }
    }
}

/// One `requires`, `ensures`, `invariant`, or `decreases` line.
#[derive(Clone, Debug, Serialize)]
pub struct ContractClause {
    pub kind: ContractKind,
    pub condition: Expr,
    /// The span of the clause keyword.
    pub span: Span,
    /// The condition as written, for runtime messages.
    #[serde(skip)]
    pub text: String,
    /// The line the condition ends on.
    #[serde(skip)]
    pub end_line: usize,
    /// Each `old(expr)` in an `ensures` condition, in source order. The
    /// parser replaces the call with a hidden name that holds the value
    /// `expr` had on entry.
    #[serde(skip)]
    pub olds: Vec<OldValue>,
}

/// One `old(expr)` of an `ensures` clause.
#[derive(Clone, Debug)]
pub struct OldValue {
    /// The hidden name that replaced the call. It cannot be written in
    /// source.
    pub name: String,
    pub expr: Expr,
}

impl Expr {
    /// A bracket followed by a call is parsed as type arguments when its
    /// contents could name types. For a collection value the same spelling
    /// selects an element, so reconstruct its ordinary index expression.
    pub(crate) fn indexed_collection_callee(
        &self,
        is_collection: impl FnOnce(&Expr) -> bool,
    ) -> Option<Expr> {
        let ExprKind::Specialize { expr, type_args } = &self.kind else {
            return None;
        };
        let [index] = type_args.as_slice() else {
            return None;
        };
        if !is_collection(expr) {
            return None;
        }
        fn index_expression(reference: &TypeRef) -> Option<Expr> {
            let (path, arguments) = reference.named_parts()?;
            if reference.indirect {
                return None;
            }
            let mut parts = path.split('.');
            let name = parts.next()?.to_owned();
            let span = reference.span;
            let mut value = Expr {
                kind: ExprKind::Name(name),
                span,
            };
            for field in parts {
                value = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(value),
                        field: field.to_owned(),
                    },
                    span,
                };
            }
            if let [index] = arguments {
                value = Expr {
                    kind: ExprKind::Index {
                        object: Box::new(value),
                        index: Box::new(index_expression(index)?),
                    },
                    span,
                };
            } else if !arguments.is_empty() {
                return None;
            }
            Some(value)
        }
        Some(Expr {
            kind: ExprKind::Index {
                object: expr.clone(),
                index: Box::new(index_expression(index)?),
            },
            span: self.span,
        })
    }

    /// The member call used by a read-only subscript on a library type.
    pub(crate) fn indexed_member(object: &Expr, index: &Expr, method: &str, span: Span) -> Self {
        Self {
            kind: ExprKind::Call {
                callee: Box::new(Self {
                    kind: ExprKind::Member {
                        object: Box::new(object.clone()),
                        field: method.to_string(),
                    },
                    span,
                }),
                args: vec![Argument {
                    name: None,
                    value: index.clone(),
                    span: index.span,
                }],
            },
            span,
        }
    }

    /// Calls `visit` on each direct child expression, in source order.
    pub fn for_each_child_mut(&mut self, visit: &mut dyn FnMut(&mut Expr)) {
        match &mut self.kind {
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
                        FormatPart::Literal(_) => {}
                        FormatPart::Expr(expr) | FormatPart::Formatted { expr, .. } => visit(expr),
                    }
                }
            }
            ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
                items.iter_mut().for_each(visit)
            }
            ExprKind::Map(entries) => {
                for entry in entries {
                    visit(&mut entry.key);
                    visit(&mut entry.value);
                }
            }
            ExprKind::Comprehension { output, clauses } => {
                match output {
                    ComprehensionOutput::List(value)
                    | ComprehensionOutput::Set(value)
                    | ComprehensionOutput::Generator(value) => visit(value),
                    ComprehensionOutput::Map { key, value } => {
                        visit(key);
                        visit(value);
                    }
                }
                for clause in clauses {
                    visit(&mut clause.iterable);
                    clause.filters.iter_mut().for_each(&mut *visit);
                    clause.triggers.iter_mut().for_each(&mut *visit);
                }
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Cast { expr, .. }
            | ExprKind::Specialize { expr, .. }
            | ExprKind::Try(expr)
            | ExprKind::Group(expr) => visit(expr),
            ExprKind::Binary { left, right, .. } => {
                visit(left);
                visit(right);
            }
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                visit(then_expr);
                visit(condition);
                visit(else_expr);
            }
            ExprKind::Lambda { body, .. } => {
                // Statement suites have a separate lexical scope. Passes that
                // rewrite statements enter them through their block walkers.
                if let crate::ast::ClosureBody::Expression(value) = body {
                    visit(value);
                }
            }
            ExprKind::Call { callee, args } => {
                visit(callee);
                for arg in args {
                    visit(&mut arg.value);
                }
            }
            ExprKind::Member { object, .. } => visit(object),
            ExprKind::Index { object, index } => {
                visit(object);
                visit(index);
            }
            ExprKind::Slice {
                object, start, end, ..
            } => {
                visit(object);
                if let Some(start) = start {
                    visit(start);
                }
                if let Some(end) = end {
                    visit(end);
                }
            }
            ExprKind::Match {
                scrutinee, arms, ..
            } => {
                visit(scrutinee);
                for arm in arms {
                    if let Some(guard) = &mut arm.guard {
                        visit(guard);
                    }
                    visit(&mut arm.value);
                }
            }
            ExprKind::Membership {
                value, container, ..
            } => {
                visit(value);
                visit(container);
            }
            ExprKind::CompareChain { first, links } => {
                visit(first);
                for link in links {
                    visit(&mut link.operand);
                }
            }
            ExprKind::IsNone { value, .. } => visit(value),
        }
    }
}

/// A proof status marker written above a function or method (ADR-0221).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ProofMarker {
    /// `@verified`: every check of the function must be proved.
    Verified { span: Span },
    /// `@trusted("reason")`: the body is not proved, and callers rely on
    /// its contract, which is checked at run time.
    Trusted { reason: String, span: Span },
}

impl ProofMarker {
    pub fn span(&self) -> Span {
        match self {
            ProofMarker::Verified { span } | ProofMarker::Trusted { span, .. } => *span,
        }
    }

    pub fn is_trusted(&self) -> bool {
        matches!(self, ProofMarker::Trusted { .. })
    }
}

/// The text of the statement a `todo` stub body lowers to. A run that
/// reaches it stops with this message, and the verifier reports the
/// function as runtime-checked rather than proving anything past it.
pub const TODO_MESSAGE: &str = "`todo`: this body is not written yet";

/// One `@expression` line above a module-level function.
#[derive(Clone, Debug, Serialize)]
pub struct Decorator {
    pub expr: Expr,
    /// The span of the `@`.
    pub span: Span,
    /// The decorator as written, from `@` to the end of its expression, for
    /// hover and generated documentation.
    #[serde(skip)]
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ViewReturn {
    pub mutable: bool,
    pub origin: String,
    pub span: Span,
}

/// A bodyless foreign function declaration.
///
/// The parser currently admits only the v0 `"C"` ABI, but the ABI is kept in
/// the AST so compiler analysis and serialized tooling output preserve the
/// declaration's source contract.
#[derive(Clone, Debug, Serialize)]
pub struct ExternFunctionDecl {
    /// A blocking declaration permits C to run on a pool thread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocking: bool,
    pub public: bool,
    pub abi: String,
    pub name: String,
    pub name_span: Span,
    /// The C symbol a trailing `symbol "..."` clause names, when the
    /// declaration has one. Without it the symbol is `name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    /// One entry for each parameter: whether it was written `cstr` or
    /// `cstr | None`. Such a parameter has the type `str` or `str | None`
    /// in `params` and crosses the boundary as NUL-terminated text.
    #[serde(skip_serializing_if = "no_c_strings")]
    pub c_string_params: Vec<bool>,
    /// One entry for each parameter: whether it was written `ptr[T]`. Such
    /// a parameter has the type `list[T]` in `params` and crosses the
    /// boundary as a pointer to the first element, with no length.
    #[serde(skip_serializing_if = "no_c_strings")]
    pub pointer_params: Vec<bool>,
    /// Whether the result was written `cstr` or `cstr | None`.
    /// `return_type` then holds `str` or `str | None`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub c_string_result: bool,
    pub span: Span,
    /// The `requires` and `ensures` clauses of an indented block after the
    /// signature: `aura verify` proves the `requires` at each call and
    /// assumes the `ensures`, and calls check both at run time.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<ContractClause>,
}

impl ExternFunctionDecl {
    pub fn blocking_suffix(&self) -> &'static str {
        if self.blocking {
            " blocking"
        } else {
            ""
        }
    }

    /// The C symbol a call of this function resolves.
    pub fn link_name(&self) -> &str {
        self.symbol.as_deref().unwrap_or(&self.name)
    }

    /// Whether parameter `index` crosses the boundary as NUL-terminated
    /// text.
    pub fn c_string_param(&self, index: usize) -> bool {
        self.c_string_params.get(index).copied().unwrap_or(false)
    }

    /// Whether parameter `index` crosses the boundary as a pointer to the
    /// first element of a list.
    pub fn pointer_param(&self, index: usize) -> bool {
        self.pointer_params.get(index).copied().unwrap_or(false)
    }
}

fn no_c_strings(marks: &[bool]) -> bool {
    !marks.contains(&true)
}

/// A bodyless, layout-opaque foreign handle type declaration.
#[derive(Clone, Debug, Serialize)]
pub struct ExternOpaqueClassDecl {
    pub public: bool,
    pub abi: String,
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    /// The extern function of the `drop` clause, which releases a handle
    /// the program still owns when its last use ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop: Option<(String, Span)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TraitDecl {
    pub public: bool,
    pub name: String,
    pub type_params: Vec<String>,
    pub supertraits: Vec<TypeRef>,
    pub methods: Vec<FunctionDecl>,
    pub span: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocString>,
    /// `type Name: Bound` lines. Each is also a trailing entry of
    /// `type_params`, spelled `Self.Name`, which every implementation fixes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assoc_types: Vec<AssocTypeDecl>,
}

/// An associated type a trait declares: `type Name: Bound, ...`.
#[derive(Clone, Debug, Serialize)]
pub struct AssocTypeDecl {
    pub name: String,
    pub bounds: Vec<TypeRef>,
    pub span: Span,
}

/// An implementation's choice for an associated type: `type Name = T`.
#[derive(Clone, Debug, Serialize)]
pub struct AssocTypeBinding {
    pub name: String,
    pub target: TypeRef,
    pub span: Span,
}

/// The hidden trait type parameter that stands for an associated type.
pub fn assoc_type_param_name(name: &str) -> String {
    format!("Self.{name}")
}

#[derive(Clone, Debug, Serialize)]
pub struct ImplDecl {
    /// The field named by a `by field` clause, at the identifier's position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegation: Option<(String, Span)>,
    pub type_params: Vec<String>,
    pub type_param_bounds: BTreeMap<String, Vec<TypeRef>>,
    pub trait_name: String,
    pub trait_args: Vec<TypeRef>,
    pub for_type: TypeRef,
    pub methods: Vec<FunctionDecl>,
    pub span: Span,
    /// Written without a body, as in `impl json.Codec for Point`, so the
    /// compiler derives the methods.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub derived: bool,
    /// `type Name = T` lines fixing the trait's associated types.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assoc_types: Vec<AssocTypeBinding>,
}

/// Source-level ownership spelling for an ordinary parameter.
///
/// `Default` always means shared access, including for copy types. Keeping
/// this source intent separate from the eventual ABI representation prevents
/// generic specialization from changing a function's source-level contract.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize)]
pub enum ParamMode {
    /// Bare `name: T`, or bare `name` in a contextual lambda. ADR-0022 makes
    /// this shared access everywhere, including declaration-known copy types.
    Default,
    /// `name: own T`, or `own name` in a contextual lambda.
    Own,
    /// `name: mut T`, or `mut name` in a contextual lambda.
    BorrowMut,
}

#[derive(Clone, Debug, Serialize)]
pub struct Param {
    pub name: String,
    pub mode: ParamMode,
    pub ty: TypeRef,
    pub default: Option<Expr>,
    pub keyword_only: bool,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum Stmt {
    Assign(AssignStmt),
    View(ViewStmt),
    Destructure(DestructureStmt),
    Pass(PassStmt),
    Assert(AssertStmt),
    Return(ReturnStmt),
    If(IfStmt),
    Match(MatchStmt),
    For(ForStmt),
    With(WithStmt),
    While(WhileStmt),
    Break(BreakStmt),
    Continue(ContinueStmt),
    Expr(ExprStmt),
}

impl Stmt {
    /// Calls `visit` on each expression this statement holds directly, not
    /// on the expressions of nested statement blocks.
    pub fn for_each_own_expr_mut(&mut self, visit: &mut dyn FnMut(&mut Expr)) {
        match self {
            Stmt::Assign(assign) => {
                visit(&mut assign.value);
                match &mut assign.target {
                    AssignTarget::Name(_) => {}
                    AssignTarget::Member { object, .. } => visit(object),
                    AssignTarget::Index { object, index } => {
                        visit(object);
                        visit(index);
                    }
                }
            }
            Stmt::View(view) => visit(&mut view.source),
            Stmt::Destructure(destructure) => visit(&mut destructure.value),
            Stmt::Assert(assert) => {
                visit(&mut assert.condition);
                if let Some(message) = &mut assert.message {
                    visit(message);
                }
            }
            Stmt::Return(ret) => {
                if let Some(value) = &mut ret.value {
                    visit(value);
                }
            }
            Stmt::If(if_stmt) => {
                for branch in &mut if_stmt.branches {
                    visit(&mut branch.condition);
                }
            }
            Stmt::Match(match_stmt) => {
                visit(&mut match_stmt.scrutinee);
                for arm in &mut match_stmt.arms {
                    if let Some(guard) = &mut arm.guard {
                        visit(guard);
                    }
                }
            }
            Stmt::For(for_stmt) => visit(&mut for_stmt.iterable),
            Stmt::With(with) => visit(&mut with.value),
            Stmt::While(while_stmt) => visit(&mut while_stmt.condition),
            Stmt::Expr(expr_stmt) => visit(&mut expr_stmt.expr),
            Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ViewStmt {
    pub name: String,
    pub mutable: bool,
    pub source: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct PassStmt {
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct AssertStmt {
    pub condition: Expr,
    pub message: Option<Expr>,
    pub span: Span,
    /// The loop `invariant` clause this check stands for, when a rewrite
    /// moved the clause out of its loop header. The check then reports and
    /// is checked as that clause.
    #[serde(skip)]
    pub clause: Option<Box<ContractClause>>,
    /// Whether this check is a `todo` stub: `assert False` with
    /// [`TODO_MESSAGE`], which ends every path through it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub todo: bool,
    /// The hints after `by` (ADR-0241): statements only the verifier
    /// reads. What they show serves this check alone; after it, only the
    /// condition is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Vec<Stmt>>,
    /// Whether only the verifier performs this check, as for a `calc`
    /// chain and each of its steps (ADR-0241). No run evaluates it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub proof_only: bool,
    /// The `opaque spec def` functions a `reveal` statement shows, with
    /// where each is named (ADR-0242). A `reveal` is a check of `True`
    /// that only the verifier reads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reveals: Vec<(String, Span)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AssignStmt {
    /// Source position of the final identifier of a written member target.
    #[serde(skip)]
    pub member_span: Option<Span>,
    pub mutable: bool,
    pub target: AssignTarget,
    pub annotation: Option<TypeRef>,
    pub op: Option<BinaryOp>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct DestructureStmt {
    pub target: BindingTarget,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum AssignTarget {
    Name(String),
    Member { object: Box<Expr>, field: String },
    Index { object: Box<Expr>, index: Box<Expr> },
}

#[derive(Clone, Debug, Serialize)]
pub enum BindingTarget {
    Name {
        name: String,
        span: Span,
    },
    Tuple {
        elements: Vec<BindingTarget>,
        span: Span,
    },
    /// `*name` or `*_` inside a tuple target: binds a tuple of the positions
    /// it covers, or discards them when `name` is `_`.
    Rest {
        name: String,
        span: Span,
    },
}

impl BindingTarget {
    pub fn span(&self) -> Span {
        match self {
            Self::Name { span, .. } | Self::Tuple { span, .. } | Self::Rest { span, .. } => *span,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Name { name, .. } => Some(name),
            Self::Tuple { .. } | Self::Rest { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ReturnStmt {
    pub value: Option<Expr>,
    pub view: Option<ViewKind>,
    pub span: Span,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ViewKind {
    Shared,
    Mutable,
}

#[derive(Clone, Debug, Serialize)]
pub struct IfStmt {
    pub branches: Vec<IfBranch>,
    pub else_body: Option<Vec<Stmt>>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct IfBranch {
    pub condition: Expr,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct MatchStmt {
    pub scrutinee: Expr,
    /// The written capability. Bare `match` is `Borrow`, `match mut` is
    /// `BorrowMut`, and `match own` is `Value`. There is no absent case:
    /// ADR-0022 makes bare mean shared access in every position.
    pub capability: ReceiverKind,
    pub arms: Vec<MatchArm>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct MatchExprArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum Pattern {
    Type(TypePattern),
    Or(OrPattern),
    Variant(VariantPattern),
    Tuple(TuplePattern),
    Binding(BindingPattern),
    Literal(LiteralPattern),
    Wildcard(Span),
    /// `*name` or `*_` inside a tuple or sequence pattern.
    Rest(RestPattern),
    /// `[p1, *rest, pn]` over a `list[T]` scrutinee.
    Sequence(SequencePattern),
    /// `Point(x=pattern, y=pattern)` with keyword field subpatterns.
    Class(ClassPattern),
}

impl Pattern {
    /// Whether the pattern gives the value or a part of it a name.
    pub(crate) fn binds(&self) -> bool {
        match self {
            Pattern::Type(_) | Pattern::Binding(_) => true,
            Pattern::Or(pattern) => pattern.alternatives.iter().any(Pattern::binds),
            Pattern::Variant(pattern) => pattern.subpatterns.iter().any(Pattern::binds),
            Pattern::Tuple(pattern) => pattern.elements.iter().any(Pattern::binds),
            Pattern::Sequence(pattern) => pattern.elements.iter().any(Pattern::binds),
            Pattern::Class(pattern) => pattern.fields.iter().any(|field| field.pattern.binds()),
            Pattern::Rest(pattern) => pattern.name.is_some(),
            Pattern::Wildcard(_) | Pattern::Literal(_) => false,
        }
    }
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Type(pattern) => pattern.span,
            Pattern::Or(pattern) => pattern.span,
            Pattern::Variant(pattern) => pattern.span,
            Pattern::Tuple(pattern) => pattern.span,
            Pattern::Binding(pattern) => pattern.span,
            Pattern::Literal(pattern) => pattern.span,
            Pattern::Wildcard(span) => *span,
            Pattern::Rest(pattern) => pattern.span,
            Pattern::Sequence(pattern) => pattern.span,
            Pattern::Class(pattern) => pattern.span,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct RestPattern {
    /// `None` for `*_`.
    pub name: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct SequencePattern {
    pub elements: Vec<Pattern>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClassPattern {
    /// The class name as written, possibly module-qualified (`geo.Point`).
    pub class_name: String,
    pub fields: Vec<ClassPatternField>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClassPatternField {
    pub name: String,
    pub name_span: Span,
    pub pattern: Pattern,
}

#[derive(Clone, Debug, Serialize)]
pub struct TypePattern {
    pub ty: TypeRef,
    pub binding: BindingPattern,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct OrPattern {
    pub alternatives: Vec<Pattern>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct TuplePattern {
    pub elements: Vec<Pattern>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct VariantPattern {
    pub enum_name: Option<String>,
    pub variant_name: String,
    pub subpatterns: Vec<Pattern>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct BindingPattern {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiteralPattern {
    pub kind: LiteralPatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum LiteralPatternKind {
    Int(IntegerValue),
    Float(f64),
    Bool(bool),
    String(String),
}

#[derive(Clone, Debug)]
pub struct ForStmt {
    pub target: BindingTarget,
    pub iterable: Expr,
    pub borrow_mode: Option<ReceiverKind>,
    /// The `invariant` clauses at the top of the body.
    pub contracts: Vec<ContractClause>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

impl Serialize for ForStmt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("ForStmt", 5)?;
        match &self.target {
            BindingTarget::Name { name, .. } => state.serialize_field("binding", name)?,
            BindingTarget::Tuple { .. } | BindingTarget::Rest { .. } => {
                state.serialize_field("target", &self.target)?
            }
        }
        state.serialize_field("iterable", &self.iterable)?;
        state.serialize_field("borrow_mode", &self.borrow_mode)?;
        if !self.contracts.is_empty() {
            state.serialize_field("contracts", &self.contracts)?;
        }
        state.serialize_field("body", &self.body)?;
        state.serialize_field("span", &self.span)?;
        state.end()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct WithStmt {
    pub binding: String,
    pub value: Expr,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct WhileStmt {
    pub condition: Expr,
    /// The `invariant` and `decreases` clauses at the top of the body.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<ContractClause>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct BreakStmt {
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContinueStmt {
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub struct ExprStmt {
    pub expr: Expr,
    pub span: Span,
    /// Written `_ = expr`: the value is dropped on purpose, which an unused
    /// `Result` requires.
    pub discarded: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

/// One untyped parameter in a `lambda ...: expression`.
///
/// Lambda parameter types are supplied by the contextual function type. The
/// source still records each capability so closure calls obey the same
/// parameter contract as named functions.
#[derive(Clone, Debug, Serialize)]
pub struct LambdaParam {
    pub name: String,
    pub mode: ParamMode,
    pub keyword_only: bool,
    /// The type written in a parenthesized parameter list,
    /// `lambda (value: int64): ...`. An unparenthesized parameter has none
    /// and takes its type from context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ty: Option<TypeRef>,
    pub span: Span,
}

/// The expression of a lambda or the statement suite of a named local function.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum ClosureBody {
    Expression(Box<Expr>),
    Function {
        name: String,
        statements: Vec<Stmt>,
        /// The `requires` and `ensures` clauses at the top of its body.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        contracts: Vec<ContractClause>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct LambdaCapture {
    pub name: String,
    pub mode: ParamMode,
    pub span: Span,
}

/// The value produced for each successful pass through a comprehension.
///
/// Keeping the collection shape on the output makes list, set, and map
/// comprehensions one expression family while preserving the two expressions
/// evaluated for every map entry.
#[derive(Clone, Debug, Serialize)]
pub enum ComprehensionOutput {
    List(Box<Expr>),
    Set(Box<Expr>),
    Map {
        key: Box<Expr>,
        value: Box<Expr>,
    },
    /// `(element for target in source if condition)`: a lazy iterator. The
    /// checker rewrites it into iterator adapter calls before any later
    /// phase sees it.
    Generator(Box<Expr>),
}

/// One left-to-right `for target in iterable` clause and its following
/// filters. Comprehensions deliberately carry no capability selector: Phase 7
/// gives them the same selector-free semantics as a bare `for`.
#[derive(Clone, Debug, Serialize)]
pub struct ComprehensionClause {
    /// The checker rewrote a generator consumed directly by a scalar
    /// reduction. An ordinary list comprehension always finishes first.
    #[serde(skip)]
    pub(crate) direct_reduction: bool,
    pub target: BindingTarget,
    pub iterable: Expr,
    pub filters: Vec<Expr>,
    pub span: Span,
    /// The terms of `trigger=` on a `forall` or `exists` (ADR-0243): the
    /// solver uses the quantified fact where it sees all of them. Only the
    /// verifier reads them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<Expr>,
}

#[derive(Clone, Debug, Serialize)]
pub enum ExprKind {
    Name(String),
    Int(u128),
    DurationNanos(i128),
    /// Compiler-generated marker for an omitted builtin default. Source syntax
    /// never constructs this expression.
    BuiltinOmitted,
    Float(f64),
    Bool(bool),
    String(String),
    FString(Vec<FormatPart>),
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Set(Vec<Expr>),
    Map(Vec<MapEntryExpr>),
    Comprehension {
        output: ComprehensionOutput,
        clauses: Vec<ComprehensionClause>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: TypeRef,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        then_expr: Box<Expr>,
        condition: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Lambda {
        captures: Option<Vec<LambdaCapture>>,
        params: Vec<LambdaParam>,
        /// The result type written after `->` in a lambda with a
        /// parenthesized parameter list.
        #[serde(skip_serializing_if = "Option::is_none")]
        return_type: Option<Box<TypeRef>>,
        body: ClosureBody,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Argument>,
    },
    Specialize {
        expr: Box<Expr>,
        type_args: Vec<TypeRef>,
    },
    Member {
        object: Box<Expr>,
        field: String,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    /// An eager owned slice copy. Omitted endpoints remain distinct in the AST
    /// so lowering can apply the language's `0`/`len` defaults exactly once.
    Slice {
        object: Box<Expr>,
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        colon_span: Span,
    },
    Try(Box<Expr>),
    Group(Box<Expr>),
    Match {
        scrutinee: Box<Expr>,
        capability: ReceiverKind,
        arms: Vec<MatchExprArm>,
    },
    /// `value in container` or `value not in container`.
    Membership {
        value: Box<Expr>,
        container: Box<Expr>,
        negated: bool,
        operator_span: Span,
    },
    /// Two or more comparison operators applied in one chain, as in
    /// `a < b <= c`. A single comparison keeps its `Binary` or `Membership`
    /// form.
    CompareChain {
        first: Box<Expr>,
        links: Vec<CompareLink>,
    },
    /// A contextual absence test. This does not perform identity equality.
    IsNone {
        value: Box<Expr>,
        negated: bool,
        operator_span: Span,
    },
}

/// One `operator operand` step of a comparison chain.
#[derive(Clone, Debug, Serialize)]
pub struct CompareLink {
    pub op: CompareOp,
    pub op_span: Span,
    pub operand: Expr,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize)]
pub enum CompareOp {
    Eq,
    NotEq,
    Less,
    LessEq,
    Greater,
    GreaterEq,
    In,
    NotIn,
}

impl CompareOp {
    /// The equivalent binary operator, for every comparison except membership.
    pub fn as_binary_op(self) -> Option<BinaryOp> {
        match self {
            Self::Eq => Some(BinaryOp::Eq),
            Self::NotEq => Some(BinaryOp::NotEq),
            Self::Less => Some(BinaryOp::Less),
            Self::LessEq => Some(BinaryOp::LessEq),
            Self::Greater => Some(BinaryOp::Greater),
            Self::GreaterEq => Some(BinaryOp::GreaterEq),
            Self::In | Self::NotIn => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct MapEntryExpr {
    pub key: Expr,
    pub value: Expr,
}

#[derive(Clone, Debug, Serialize)]
pub struct Argument {
    pub name: Option<String>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, Serialize)]
pub enum FormatPart {
    Literal(String),
    Expr(Expr),
    Formatted {
        expr: Expr,
        spec: String,
        spec_span: Span,
    },
}

/// One parameter contract inside a structural `def(...) -> ...` type.
///
/// Complete source slot syntax. A callable type promises default availability
/// without embedding a target's default expression.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FunctionTypeParam {
    pub name: Option<String>,
    pub mode: ParamMode,
    pub ty: TypeRef,
    pub keyword_only: bool,
    pub has_default: bool,
    pub span: Span,
}

impl FunctionTypeParam {
    pub fn new(mode: ParamMode, ty: TypeRef, span: Span) -> Self {
        Self {
            name: None,
            mode,
            ty,
            keyword_only: false,
            has_default: false,
            span,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub enum TypeRefKind {
    Union(Vec<TypeRef>),
    Callable {
        task: bool,
        call_kind: ReceiverKind,
        signature: Box<TypeRef>,
    },
    Named {
        name: String,
        args: Vec<TypeRef>,
    },
    Tuple(Vec<TypeRef>),
    Function {
        params: Vec<FunctionTypeParam>,
        return_type: Box<TypeRef>,
        /// `-> view [mut] T from name`: the call returns a view of one named
        /// parameter of this contract (C9, Q22 A).
        view_return: Option<ViewReturn>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TypeRef {
    pub kind: TypeRefKind,
    pub indirect: bool,
    pub span: Span,
}

impl Serialize for TypeRef {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match &self.kind {
            TypeRefKind::Union(members) => {
                let mut state = serializer.serialize_struct("UnionTypeRef", 2)?;
                state.serialize_field("members", members)?;
                state.serialize_field("span", &self.span)?;
                state.end()
            }
            TypeRefKind::Callable {
                task,
                call_kind,
                signature,
            } => {
                let mut state = serializer.serialize_struct("CallableTypeRef", 4)?;
                state.serialize_field("task", task)?;
                state.serialize_field("call_kind", call_kind)?;
                state.serialize_field("signature", signature)?;
                state.serialize_field("span", &self.span)?;
                state.end()
            }
            TypeRefKind::Named { name, args } => {
                let mut state = serializer.serialize_struct("TypeRef", 4)?;
                state.serialize_field("name", name)?;
                state.serialize_field("args", args)?;
                state.serialize_field("indirect", &self.indirect)?;
                state.serialize_field("span", &self.span)?;
                state.end()
            }
            TypeRefKind::Tuple(elements) => {
                let mut state = serializer.serialize_struct("TupleTypeRef", 3)?;
                state.serialize_field("elements", elements)?;
                state.serialize_field("indirect", &self.indirect)?;
                state.serialize_field("span", &self.span)?;
                state.end()
            }
            TypeRefKind::Function {
                params,
                return_type,
                view_return,
            } => {
                let mut state = serializer.serialize_struct("FunctionTypeRef", 5)?;
                state.serialize_field("params", params)?;
                state.serialize_field("return_type", return_type)?;
                state.serialize_field("view_return", view_return)?;
                state.serialize_field("indirect", &self.indirect)?;
                state.serialize_field("span", &self.span)?;
                state.end()
            }
        }
    }
}

impl TypeRef {
    /// A union type reference. A member written with `indirect` (the
    /// recursive-field marker, as in `next: indirect Node | None`) marks the
    /// whole union: the field's recursion is behind indirection exactly as the
    /// former `indirect Node?` field was.
    pub fn union(members: Vec<TypeRef>, span: Span) -> Self {
        let indirect = members.iter().any(|member| member.indirect);
        Self {
            kind: TypeRefKind::Union(members),
            indirect,
            span,
        }
    }

    pub fn callable(task: bool, call_kind: ReceiverKind, signature: TypeRef, span: Span) -> Self {
        Self {
            kind: TypeRefKind::Callable {
                task,
                call_kind,
                signature: Box::new(signature),
            },
            indirect: false,
            span,
        }
    }
    pub fn named(name: impl Into<String>, args: Vec<TypeRef>, indirect: bool, span: Span) -> Self {
        Self {
            kind: TypeRefKind::Named {
                name: name.into(),
                args,
            },
            indirect,
            span,
        }
    }

    /// The trait object type `dyn Trait[args]`: the reserved name `dyn`
    /// applied to the trait reference.
    pub fn trait_object(trait_ref: TypeRef, span: Span) -> Self {
        Self::named(
            crate::sema::TRAIT_OBJECT_TYPE_NAME,
            vec![trait_ref],
            false,
            span,
        )
    }

    /// The trait reference of a trait object type.
    pub fn as_trait_object(&self) -> Option<&TypeRef> {
        match &self.kind {
            TypeRefKind::Named { name, args } if name == crate::sema::TRAIT_OBJECT_TYPE_NAME => {
                match args.as_slice() {
                    [trait_ref] => Some(trait_ref),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn tuple(elements: Vec<TypeRef>, indirect: bool, span: Span) -> Self {
        Self {
            kind: TypeRefKind::Tuple(elements),
            indirect,
            span,
        }
    }

    pub fn function(params: Vec<TypeRef>, return_type: TypeRef, span: Span) -> Self {
        let params = params
            .into_iter()
            .map(|ty| {
                let span = ty.span;
                FunctionTypeParam::new(ParamMode::Default, ty, span)
            })
            .collect();
        Self::function_with_params(params, return_type, span)
    }

    pub fn function_with_params(
        params: Vec<FunctionTypeParam>,
        return_type: TypeRef,
        span: Span,
    ) -> Self {
        Self::function_with_view_return(params, return_type, None, span)
    }

    pub fn function_with_view_return(
        params: Vec<FunctionTypeParam>,
        return_type: TypeRef,
        view_return: Option<ViewReturn>,
        span: Span,
    ) -> Self {
        Self {
            kind: TypeRefKind::Function {
                params,
                return_type: Box::new(return_type),
                view_return,
            },
            indirect: false,
            span,
        }
    }

    pub fn named_parts(&self) -> Option<(&str, &[TypeRef])> {
        match &self.kind {
            TypeRefKind::Named { name, args } => Some((name, args)),
            TypeRefKind::Tuple(_)
            | TypeRefKind::Function { .. }
            | TypeRefKind::Union(_)
            | TypeRefKind::Callable { .. } => None,
        }
    }

    pub fn elements(&self) -> Option<&[TypeRef]> {
        match &self.kind {
            TypeRefKind::Tuple(elements) => Some(elements),
            TypeRefKind::Named { .. }
            | TypeRefKind::Function { .. }
            | TypeRefKind::Union(_)
            | TypeRefKind::Callable { .. } => None,
        }
    }

    pub fn function_parts(&self) -> Option<(&[FunctionTypeParam], &TypeRef)> {
        match &self.kind {
            TypeRefKind::Function {
                params,
                return_type,
                ..
            } => Some((params, return_type)),
            TypeRefKind::Named { .. }
            | TypeRefKind::Tuple(_)
            | TypeRefKind::Union(_)
            | TypeRefKind::Callable { .. } => None,
        }
    }
}

#[cfg(test)]
#[path = "ast_tests.rs"]
mod tests;

/// The positions each element of a tuple target or tuple/sequence pattern
/// covers when the value has `arity` positions. At most one element is a
/// rest element; it covers every position the fixed elements leave, which
/// may be none. Returns `None` when the fixed elements do not fit: more
/// fixed elements than positions, or a count mismatch without a rest.
pub fn rest_element_ranges(is_rest: &[bool], arity: usize) -> Option<Vec<std::ops::Range<usize>>> {
    let fixed = is_rest.iter().filter(|rest| !**rest).count();
    let has_rest = is_rest.iter().any(|rest| *rest);
    if fixed > arity || (!has_rest && fixed != arity) {
        return None;
    }
    let rest_width = arity - fixed;
    let mut start = 0;
    Some(
        is_rest
            .iter()
            .map(|rest| {
                let width = if *rest { rest_width } else { 1 };
                let range = start..start + width;
                start += width;
                range
            })
            .collect(),
    )
}

impl BindingTarget {
    pub fn is_rest(&self) -> bool {
        matches!(self, Self::Rest { .. })
    }
}

impl Pattern {
    pub fn is_rest(&self) -> bool {
        matches!(self, Self::Rest(_))
    }
}

impl Module {
    /// Selects ELF record layout for a freestanding target, including on a
    /// Windows host. Every C union uses an inline byte array in this profile.
    pub fn use_freestanding_c_layout(&mut self) {
        for item in &mut self.items {
            if let Item::Class(class) = item {
                class.layout_controls.microsoft_bit_fields = false;
                class.layout_controls.inline_union = class.c_union.is_some();
                if class.c_union.is_some() {
                    class.copy = true;
                }
            }
        }
    }
}
