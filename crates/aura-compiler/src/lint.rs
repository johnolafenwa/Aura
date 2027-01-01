//! `aura lint` (ADR-0303): warnings about code that checks but is probably
//! wrong, dead, or harder to read than it needs to be.
//!
//! A lint never changes what a program means. It reads a file that already
//! checks: the syntax tree, the identifier tokens and the editor analysis.
//! Each rule has a stable `AU` code, a kebab-case name and a default level.
//! A package changes levels in the `[lint]` section of `Aura.toml`, a
//! command line changes them again, and `@allow("name")` above a function or
//! `# aura: allow(name)` on or above a line turns a rule off locally.
//!
//! Findings are ordinary [`Diagnostic`]s with severity `warning` (or
//! `error` for a rule set to `deny`), so every renderer and the JSON schema
//! the compiler already uses carry them unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::ast::BinaryOp;
use crate::ast::{
    AssignTarget, BindingTarget, ClosureBody, Expr, ExprKind, FunctionDecl, ImportKind, ImportName,
    Item, Module, Stmt,
};
use crate::diag::{Diagnostic, DiagnosticSeverity, Result, Span};
use crate::lexer::TokenKind;

/// What a rule does with a finding.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum LintLevel {
    /// Not reported.
    Allow,
    /// Reported as a warning; the command still succeeds.
    Warn,
    /// Reported as an error; the command fails.
    Deny,
}

impl LintLevel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Warn => "warn",
            Self::Deny => "deny",
        }
    }
}

/// One lint rule.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct LintRule {
    pub code: &'static str,
    pub name: &'static str,
    pub default: LintLevel,
    pub summary: &'static str,
}

macro_rules! rule {
    ($code:expr, $name:expr, $default:expr, $summary:expr $(,)?) => {
        LintRule {
            code: $code,
            name: $name,
            default: $default,
            summary: $summary,
        }
    };
}

pub const UNUSED_VARIABLE: &str = "AU5001";
pub const UNUSED_IMPORT: &str = "AU2200";
pub const UNUSED_PRIVATE_FUNCTION: &str = "AU2271";
pub const UNUSED_PARAMETER: &str = "AU2272";
pub const UNREACHABLE_CODE: &str = "AU2201";
pub const BOOL_COMPARISON: &str = "AU2274";
pub const CONSTANT_CONDITION: &str = "AU2275";
pub const SELF_ASSIGNMENT: &str = "AU2276";
pub const PLAIN_FSTRING: &str = "AU2277";
pub const REDUNDANT_PASS: &str = "AU2278";
pub const NAMING_CONVENTION: &str = "AU2279";
pub const TODO_STUB: &str = "AU2280";

/// Lint settings that cannot be read: a bad `[lint]` section, or a rule
/// name no rule has.
pub const INVALID_LINT_SETTINGS: &str = "AU1230";

/// Every lint rule. The first three are the compiler warnings that
/// `aura check`, `aura run`, `aura build` and the editor also report, under
/// the same codes; `aura lint` takes those findings from the compiler rather
/// than finding them again, so a finding never appears under two codes.
pub const LINT_RULES: &[LintRule] = &[
    rule!(
        UNUSED_VARIABLE,
        "unused-variable",
        LintLevel::Warn,
        "a local or loop variable that nothing reads",
    ),
    rule!(
        UNUSED_IMPORT,
        "unused-import",
        LintLevel::Warn,
        "an import whose name the module never uses",
    ),
    rule!(
        UNREACHABLE_CODE,
        "unreachable-code",
        LintLevel::Warn,
        "a statement after `return`, `break` or `continue` in the same block",
    ),
    rule!(
        UNUSED_PRIVATE_FUNCTION,
        "unused-private-function",
        LintLevel::Warn,
        "a module function that is not public and that nothing calls",
    ),
    rule!(
        UNUSED_PARAMETER,
        "unused-parameter",
        LintLevel::Allow,
        "a function parameter the body never reads",
    ),
    rule!(
        BOOL_COMPARISON,
        "bool-comparison",
        LintLevel::Warn,
        "a comparison with `true` or `false`",
    ),
    rule!(
        CONSTANT_CONDITION,
        "constant-condition",
        LintLevel::Warn,
        "an `if`, `elif` or `while` whose condition is a literal",
    ),
    rule!(
        SELF_ASSIGNMENT,
        "self-assignment",
        LintLevel::Warn,
        "an assignment of a name to itself",
    ),
    rule!(
        PLAIN_FSTRING,
        "plain-fstring",
        LintLevel::Warn,
        "an f-string with nothing to interpolate",
    ),
    rule!(
        REDUNDANT_PASS,
        "redundant-pass",
        LintLevel::Warn,
        "a `pass` in a block that has other statements",
    ),
    rule!(
        NAMING_CONVENTION,
        "naming-convention",
        LintLevel::Warn,
        "a name that does not follow Aura's naming style",
    ),
    rule!(
        TODO_STUB,
        "todo-stub",
        LintLevel::Warn,
        "a `todo` stub left in the code",
    ),
];

/// The rule a name or code stands for.
pub fn lint_rule(name_or_code: &str) -> Option<&'static LintRule> {
    LINT_RULES
        .iter()
        .find(|rule| rule.name == name_or_code || rule.code == name_or_code)
}

/// Whether `name` is a lint rule name `@allow` accepts.
pub fn is_lint_name(name: &str) -> bool {
    LINT_RULES.iter().any(|rule| rule.name == name)
}

/// The level of every rule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LintSettings {
    levels: BTreeMap<&'static str, LintLevel>,
    /// The manifest whose `[lint]` section was read, if any.
    pub manifest: Option<PathBuf>,
}

impl Default for LintSettings {
    fn default() -> Self {
        Self {
            levels: LINT_RULES
                .iter()
                .map(|rule| (rule.code, rule.default))
                .collect(),
            manifest: None,
        }
    }
}

/// The `[lint]` section of `Aura.toml`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Section {
    allow: Vec<String>,
    warn: Vec<String>,
    deny: Vec<String>,
}

impl LintSettings {
    /// The level `code` is set to.
    pub fn level(&self, code: &str) -> LintLevel {
        self.levels.get(code).copied().unwrap_or(LintLevel::Allow)
    }

    /// Sets the rules `name` selects: a rule name or code, `all` for every
    /// rule, or `warnings` for every rule now at `warn`.
    pub fn set(&mut self, name: &str, level: LintLevel) -> Result<()> {
        match name {
            "all" => self
                .levels
                .values_mut()
                .for_each(|current| *current = level),
            "warnings" => self
                .levels
                .values_mut()
                .filter(|current| **current == LintLevel::Warn)
                .for_each(|current| *current = level),
            _ => {
                let rule = lint_rule(name).ok_or_else(|| unknown_rule(name))?;
                self.levels.insert(rule.code, level);
            }
        }
        Ok(())
    }

    /// The settings of the package that holds `path`: the `[lint]` section
    /// of the nearest `Aura.toml` above it, over the defaults.
    pub fn for_path(path: &Path) -> Result<Self> {
        let directory = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let directory = std::path::absolute(directory)
            .map_err(|error| settings_error(directory, &error.to_string()))?;
        for ancestor in directory.ancestors() {
            let manifest = ancestor.join("Aura.toml");
            match fs::read_to_string(&manifest) {
                Ok(source) => return Self::from_manifest(&manifest, &source),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(settings_error(
                        &manifest,
                        &format!("could not read the manifest: {error}"),
                    ))
                }
            }
        }
        Ok(Self::default())
    }

    /// The settings `source`, the text of the manifest at `manifest`, sets.
    pub fn from_manifest(manifest: &Path, source: &str) -> Result<Self> {
        let mut table: toml::Table =
            toml::from_str(source.strip_prefix('\u{feff}').unwrap_or(source))
                .map_err(|error| settings_error(manifest, error.message()))?;
        let section = match table.remove("lint") {
            Some(section) => section
                .try_into::<Section>()
                .map_err(|error| settings_error(manifest, error.message()))?,
            None => Section::default(),
        };
        let mut settings = Self {
            manifest: Some(manifest.to_path_buf()),
            ..Self::default()
        };
        for (names, level) in [
            (&section.allow, LintLevel::Allow),
            (&section.warn, LintLevel::Warn),
            (&section.deny, LintLevel::Deny),
        ] {
            for name in names {
                settings
                    .set(name, level)
                    .map_err(|error| settings_error(manifest, &error.message))?;
            }
        }
        Ok(settings)
    }
}

fn unknown_rule(name: &str) -> Diagnostic {
    let names = LINT_RULES
        .iter()
        .map(|rule| rule.name)
        .collect::<Vec<_>>()
        .join("`, `");
    Diagnostic::coded(
        INVALID_LINT_SETTINGS,
        format!("there is no lint rule `{name}`"),
    )
    .with_help(format!(
        "the rules are `{names}`; `all` and `warnings` select several"
    ))
}

fn settings_error(path: &Path, message: &str) -> Diagnostic {
    Diagnostic::coded(
        INVALID_LINT_SETTINGS,
        format!(
            "invalid `[lint]` section in `{}`: {message}",
            path.display()
        ),
    )
    .with_note("`[lint]` takes `allow`, `warn` and `deny`, each a list of rule names")
}

/// Lints one file. A file that does not check gives its check error alone,
/// since the rules read only programs that check.
pub fn lint_path_source(path: &Path, source: &str, settings: &LintSettings) -> Vec<Diagnostic> {
    if let Err(error) = crate::check_path_with_source(path, source) {
        return vec![error];
    }
    let module = match crate::parse_path_with_source(path, source) {
        Ok(module) => module,
        Err(error) => return vec![error],
    };
    let analysis = crate::analyze_path_source(path, source);
    let mut linter = Linter::new(source);
    linter.confirm = Some(Box::new(move |changed: &str| {
        crate::check_path_with_source(path, changed).is_ok()
    }));
    linter.module_rules(&module);
    linter.analysis_rules(&analysis, &module);
    linter.finish(&module, settings)
}

/// Lints `source` as a file with no package around it.
pub fn lint_source(source: &str, settings: &LintSettings) -> Vec<Diagnostic> {
    lint_path_source(Path::new("__aura_lint_input__.au"), source, settings)
}

/// `source` with each machine-applicable edit of `diagnostics` applied,
/// skipping an edit that overlaps one already taken. `None` when no edit
/// applies.
pub fn apply_fixes(source: &str, diagnostics: &[Diagnostic]) -> Option<String> {
    let line_starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect::<Vec<_>>();
    let offset = |span: Span| -> Option<usize> {
        let start = *line_starts.get(span.line.checked_sub(1)?)?;
        let offset = start + span.column.checked_sub(1)?;
        (offset <= source.len() && source.is_char_boundary(offset)).then_some(offset)
    };
    let mut edits = diagnostics
        .iter()
        .flat_map(|diagnostic| diagnostic.edits.iter())
        .filter(|edit| edit.applicability == "machine-applicable")
        .filter_map(|edit| Some((offset(edit.start)?, offset(edit.end)?, &edit.replacement)))
        .filter(|(start, end, _)| start <= end)
        .collect::<Vec<_>>();
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut taken: Vec<(usize, usize, &String)> = Vec::new();
    for edit in edits {
        if taken
            .last()
            .is_some_and(|last| edit.0 < last.1 || (edit.0 == last.0))
        {
            continue;
        }
        taken.push(edit);
    }
    if taken.is_empty() {
        return None;
    }
    let mut fixed = source.to_string();
    for (start, end, replacement) in taken.into_iter().rev() {
        fixed.replace_range(start..end, replacement);
    }
    Some(fixed)
}

/// Checks a changed copy of the file.
type Confirm<'a> = Box<dyn Fn(&str) -> bool + 'a>;

struct Linter<'a> {
    source: &'a str,
    /// Whether a changed copy of the source still checks; `None` skips
    /// the confirmation.
    confirm: Option<Confirm<'a>>,
    lines: Vec<&'a str>,
    findings: Vec<Diagnostic>,
}

/// A function's lines and the lints `@allow` turns off in it.
struct FunctionScope {
    start: usize,
    allowed: Vec<String>,
}

impl<'a> Linter<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            confirm: None,
            lines: source.lines().collect(),
            findings: Vec::new(),
        }
    }

    fn line(&self, line: usize) -> &'a str {
        line.checked_sub(1)
            .and_then(|index| self.lines.get(index))
            .copied()
            .unwrap_or("")
    }

    /// The position of `name` written at or after `span` on its line.
    fn name_span(&self, span: Span, name: &str) -> Span {
        let text = self.line(span.line);
        let from = span.column.saturating_sub(1).min(text.len());
        let bytes = text.as_bytes();
        let mut search = from;
        while let Some(found) = text.get(search..).and_then(|rest| rest.find(name)) {
            let start = search + found;
            let end = start + name.len();
            let boundary = |index: usize| {
                bytes
                    .get(index)
                    .is_none_or(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
            };
            if (start == 0 || boundary(start - 1)) && boundary(end) {
                return Span::new(span.line, start + 1);
            }
            search = end;
        }
        span
    }

    fn push(&mut self, diagnostic: Diagnostic) {
        self.findings.push(diagnostic);
    }

    /// An edit that deletes the whole of line `line`, when the statement at
    /// `span` is the only thing on it.
    fn delete_line_edit(&self, span: Span) -> Option<(Span, Span)> {
        let text = self.line(span.line);
        let indent = text.len() - text.trim_start().len();
        (span.column == indent + 1 && span.line < self.lines.len() + 1)
            .then(|| (Span::new(span.line, 1), Span::new(span.line + 1, 1)))
    }

    fn module_rules(&mut self, module: &Module) {
        self.unused_private_functions(module);
        self.plain_fstrings();
        for item in &module.items {
            self.item_rules(item);
        }
        self.block(&module.top_level_stmts, false);
    }

    fn item_rules(&mut self, item: &Item) {
        match item {
            Item::Function(function) => self.function(function, false),
            Item::Class(class) => {
                if !class.c_layout && class.c_union.is_none() && !class.name.starts_with("__") {
                    self.type_name(class.span, &class.name, "class");
                }
                for method in &class.methods {
                    self.function(method, false);
                }
            }
            Item::Enum(enum_decl) => {
                self.type_name(enum_decl.span, &enum_decl.name, "enum");
                for variant in &enum_decl.variants {
                    if !is_pascal_case(&variant.name) {
                        let span = self.name_span(variant.span, &variant.name);
                        self.push(naming(span, "enum variant", &variant.name, "PascalCase"));
                    }
                }
            }
            Item::Trait(trait_decl) => {
                self.type_name(trait_decl.span, &trait_decl.name, "trait");
                for method in &trait_decl.methods {
                    self.function(method, true);
                }
            }
            Item::Impl(impl_decl) => {
                for method in &impl_decl.methods {
                    self.function(method, true);
                }
            }
            Item::TypeAlias(alias) => self.type_name(alias.span, &alias.name, "type alias"),
            Item::ExternFunction(_) | Item::ExternOpaqueClass(_) => {}
        }
    }

    fn type_name(&mut self, span: Span, name: &str, kind: &str) {
        if !is_pascal_case(name) {
            let span = self.name_span(span, name);
            self.push(naming(span, kind, name, "PascalCase"));
        }
    }

    fn function(&mut self, function: &FunctionDecl, trait_bound: bool) {
        let generated = function.name.starts_with("__") || function.name.contains('$');
        if !generated && !trait_bound && function.export.is_none() && !is_snake_case(&function.name)
        {
            let span = self.name_span(function.span, &function.name);
            self.push(naming(span, "function", &function.name, "snake_case"));
        }
        if !generated && !trait_bound {
            for param in &function.params {
                if param.name != "self" && !is_snake_case(&param.name) {
                    self.push(naming(param.span, "parameter", &param.name, "snake_case"));
                }
            }
        }
        self.block(&function.body, true);
    }

    /// The rules for one block of statements, then for the blocks inside it.
    fn block(&mut self, stmts: &[Stmt], in_function: bool) {
        if stmts.len() > 1 {
            for stmt in stmts {
                if let Stmt::Pass(pass) = stmt {
                    let mut finding = Diagnostic::coded_at(
                        REDUNDANT_PASS,
                        pass.span,
                        "this `pass` does nothing: the block has other statements",
                    )
                    .with_help("remove it");
                    if let Some((start, end)) = self.delete_line_edit(pass.span) {
                        finding = finding.with_edit(start, end, "");
                    }
                    self.push(finding);
                }
            }
        }
        for stmt in stmts {
            self.stmt(stmt, in_function);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, in_function: bool) {
        match stmt {
            Stmt::Assign(assign) => {
                if let AssignTarget::Name(name) = &assign.target {
                    if assign.op.is_none()
                        && !assign.mutable
                        && assign.annotation.is_none()
                        && matches!(&assign.value.kind, ExprKind::Name(value) if value == name)
                    {
                        let mut finding = Diagnostic::coded_at(
                            SELF_ASSIGNMENT,
                            assign.span,
                            format!("`{name} = {name}` assigns `{name}` to itself"),
                        )
                        .with_help("remove it, or assign the value you meant");
                        if let Some((start, end)) = self.delete_line_edit(assign.span) {
                            finding = finding.with_edit(start, end, "");
                        }
                        self.push(finding);
                    }
                    if in_function
                        && assign.op.is_none()
                        && !is_snake_case(name)
                        && !is_upper_snake_case(name)
                    {
                        let span = self.name_span(assign.span, name);
                        self.push(naming(span, "local", name, "snake_case"));
                    }
                }
            }
            Stmt::Assert(assert) if assert.todo => {
                self.push(
                    Diagnostic::coded_at(TODO_STUB, assert.span, "a `todo` stub is left here")
                        .with_help("write the code, or keep the stub and allow `todo-stub`"),
                );
            }
            Stmt::If(if_stmt) => {
                for branch in &if_stmt.branches {
                    self.constant_condition(&branch.condition, "if");
                }
            }
            Stmt::While(while_stmt) => {
                if let Some(false) = literal_bool(&while_stmt.condition) {
                    self.constant_condition(&while_stmt.condition, "while");
                }
            }
            Stmt::For(for_stmt) => self.binding_names(&for_stmt.target),
            _ => {}
        }
        for_each_own_expr(stmt, &mut |expr| self.expr(expr, in_function));
        for body in nested_blocks(stmt) {
            self.block(body, in_function);
        }
    }

    fn binding_names(&mut self, target: &BindingTarget) {
        match target {
            BindingTarget::Name { name, span } | BindingTarget::Rest { name, span } => {
                if name != "_" && !is_snake_case(name) {
                    self.push(naming(*span, "loop variable", name, "snake_case"));
                }
            }
            BindingTarget::Tuple { elements, .. } => {
                for element in elements {
                    self.binding_names(element);
                }
            }
        }
    }

    fn constant_condition(&mut self, condition: &Expr, keyword: &str) {
        let Some(value) = literal_bool(condition) else {
            return;
        };
        let effect = if value {
            "its body always runs"
        } else {
            "its body never runs"
        };
        self.push(
            Diagnostic::coded_at(
                CONSTANT_CONDITION,
                condition.span,
                format!(
                    "this `{keyword}` condition is always `{}`",
                    bool_word(value)
                ),
            )
            .with_note(effect.to_string())
            .with_help("remove the condition, or test what you meant"),
        );
    }

    fn expr(&mut self, root: &Expr, in_function: bool) {
        let mut nested = Vec::new();
        crate::sema::visit_expr(root, &mut |expr| match &expr.kind {
            ExprKind::Binary { op, left, right }
                if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) =>
            {
                if let Some(finding) = self.bool_comparison(*op == BinaryOp::Eq, left, right) {
                    nested.push(Pending::Finding(finding));
                }
            }
            ExprKind::Lambda {
                body: ClosureBody::Function { statements, .. },
                ..
            } => nested.push(Pending::Block(statements)),
            _ => {}
        });
        for pending in nested {
            match pending {
                Pending::Finding(finding) => self.push(finding),
                Pending::Block(statements) => self.block(statements, in_function),
            }
        }
    }

    /// `left == true` and the like, with an edit to the plain test.
    fn bool_comparison(&self, equal: bool, left: &Expr, right: &Expr) -> Option<Diagnostic> {
        let (value, literal_left) = match (literal_bool(left), literal_bool(right)) {
            (None, Some(value)) => (value, false),
            (Some(value), None) => (value, true),
            _ => return None,
        };
        let keep_as_is = value == equal;
        let between = self.text_between(left.span, right.span)?;
        let (operand, start, end) = if literal_left {
            // `true == x`: the operand is everything after the operator.
            let operand_start = right.span;
            let operand = self.operand_text(right)?;
            (operand, left.span, operand_start)
        } else {
            let operator = between.rfind(if equal { "==" } else { "!=" })?;
            let operand = between[..operator].trim_end().to_string();
            let literal_end = Span::new(
                right.span.line,
                right.span.column + if value { 4 } else { 5 },
            );
            (operand, left.span, literal_end)
        };
        let replacement = if keep_as_is {
            if literal_left {
                String::new()
            } else {
                operand.clone()
            }
        } else if literal_left {
            "not ".to_string()
        } else if operand.contains(' ') {
            format!("not ({operand})")
        } else {
            format!("not {operand}")
        };
        let suggestion = if keep_as_is {
            format!("`{operand}`")
        } else if operand.contains(' ') {
            format!("`not ({operand})`")
        } else {
            format!("`not {operand}`")
        };
        let whole_end = if literal_left {
            Span::new(right.span.line, right.span.column + operand.len())
        } else {
            end
        };
        if !self.is_plain_bool(&operand, left.span, whole_end) {
            return None;
        }
        let mut finding = Diagnostic::coded_at(
            BOOL_COMPARISON,
            left.span,
            format!("comparing with `{}` is redundant", bool_word(value)),
        )
        .with_help(format!("write {suggestion}"));
        if start.line == end.line && !operand.contains('\n') {
            finding = finding.with_edit(start, end, replacement);
        }
        Some(finding)
    }

    /// Whether `operand`, whose comparison stands from `start` to `end`, is
    /// a `bool` and not, for example, a `bool | None`, which has to be
    /// compared. Only a `bool` checks under `not`, which gives a `bool` as
    /// the comparison does.
    fn is_plain_bool(&self, operand: &str, start: Span, end: Span) -> bool {
        let Some(confirm) = &self.confirm else {
            return true;
        };
        let compared = Diagnostic::coded_at(BOOL_COMPARISON, start, "").with_edit(
            start,
            end,
            format!("(not ({operand}))"),
        );
        apply_fixes(self.source, &[compared]).is_none_or(|changed| confirm(&changed))
    }

    fn text_between(&self, start: Span, end: Span) -> Option<String> {
        (start.line == end.line).then_some(())?;
        let text = self.line(start.line);
        text.get(start.column.checked_sub(1)?..end.column.checked_sub(1)?)
            .map(str::to_string)
    }

    /// The rest of the line from an operand's start, for `true == operand`
    /// when the operand is a plain name or member chain.
    fn operand_text(&self, expr: &Expr) -> Option<String> {
        let text = self.line(expr.span.line);
        let rest = text.get(expr.span.column.checked_sub(1)?..)?;
        let length = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
            .unwrap_or(rest.len());
        let operand = &rest[..length];
        let plain = matches!(&expr.kind, ExprKind::Name(_) | ExprKind::Member { .. });
        (plain && !operand.is_empty()).then(|| operand.to_string())
    }

    /// The identifiers the module names outside its import lines, plus
    /// every word inside an f-string, where the lexer keeps code as text.
    fn used_names(&self, module: &Module) -> BTreeMap<String, usize> {
        let import_lines = module
            .imports
            .iter()
            .flat_map(|import| import.span.line..=self.import_last_line(import))
            .collect::<BTreeSet<_>>();
        let mut names = BTreeMap::new();
        let Ok(tokens) = crate::lexer::lex(self.source) else {
            return names;
        };
        for token in tokens {
            match token.kind {
                TokenKind::Identifier(name) if !import_lines.contains(&token.span.line) => {
                    *names.entry(name).or_insert(0) += 1;
                }
                TokenKind::FStringLiteral(text) => {
                    for word in text
                        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                        .filter(|word| !word.is_empty())
                    {
                        *names.entry(word.to_string()).or_insert(0) += 1;
                    }
                }
                _ => {}
            }
        }
        names
    }

    /// `f"text"` with no `{` placeholder, with an edit that drops the `f`.
    fn plain_fstrings(&mut self) {
        let Ok(tokens) = crate::lexer::lex(self.source) else {
            return;
        };
        for token in tokens {
            let TokenKind::FStringLiteral(text) = &token.kind else {
                continue;
            };
            if text.replace("{{", "").contains('{') {
                continue;
            }
            let span = token.span;
            let prefix = self
                .line(span.line)
                .get(span.column.saturating_sub(1)..)
                .and_then(|rest| rest.chars().next());
            let mut finding = Diagnostic::coded_at(
                PLAIN_FSTRING,
                span,
                "this f-string has nothing to interpolate",
            )
            .with_help("drop the `f` prefix");
            if matches!(prefix, Some('f' | 'F')) && !text.contains("{{") && !text.contains("}}") {
                finding = finding.with_edit(span, Span::new(span.line, span.column + 1), "");
            }
            self.push(finding);
        }
    }

    /// The last line of an import, through the `)` of a wrapped list.
    fn import_last_line(&self, import: &crate::ast::ImportDecl) -> usize {
        let mut last = match &import.kind {
            ImportKind::From { names, .. } => names
                .iter()
                .map(|name| name.span.line)
                .max()
                .unwrap_or(import.span.line)
                .max(import.span.line),
            ImportKind::Module { .. } => import.span.line,
        };
        if self.line(import.span.line).contains('(') {
            while last <= self.lines.len() && !self.line(last).contains(')') {
                last += 1;
            }
        }
        last
    }

    /// The compiler's `AU2200` findings, confirmed by checking the file
    /// without the import, with an edit that removes it.
    fn unused_imports(&mut self, analysis: &crate::AnalysisOutput, module: &Module) {
        let flagged = analysis
            .diagnostics
            .iter()
            .filter(|warning| warning.code == UNUSED_IMPORT)
            .map(|warning| (warning.line + 1, warning.start_character + 1))
            .collect::<BTreeSet<_>>();
        let unused = |span: Span| flagged.contains(&(span.line, span.column));
        for import in &module.imports {
            match &import.kind {
                ImportKind::Module { path, .. } => {
                    if unused(import.span) && self.still_checks(import, None) {
                        let mut finding = Diagnostic::coded_at(
                            UNUSED_IMPORT,
                            import.span,
                            format!("`import {}` is never used", path.join(".")),
                        )
                        .with_help("remove the import");
                        if let Some((start, end)) = self.delete_line_edit(import.span) {
                            finding = finding.with_edit(start, end, "");
                        }
                        self.push(finding);
                    }
                }
                ImportKind::From { module_path, names } => {
                    let unused = names
                        .iter()
                        .filter(|name| unused(name.span) && self.still_checks(import, Some(name)))
                        .collect::<Vec<_>>();
                    let whole = unused.len() == names.len()
                        && names.iter().all(|name| name.span.line == import.span.line);
                    for name in &unused {
                        let mut finding = Diagnostic::coded_at(
                            UNUSED_IMPORT,
                            name.span,
                            format!(
                                "`{}` imported from `{}` is never used",
                                name.alias.as_deref().unwrap_or(&name.name),
                                module_path.join(".")
                            ),
                        )
                        .with_help(if whole {
                            "remove the import"
                        } else {
                            "remove the name from the import"
                        });
                        if whole && std::ptr::eq(*name, unused[0]) {
                            if let Some((start, end)) = self.delete_line_edit(import.span) {
                                finding = finding.with_edit(start, end, "");
                            }
                        }
                        self.push(finding);
                    }
                }
            }
        }
    }

    /// Whether the file still checks without `import`, or without `name`
    /// alone from it. A trait import brings methods into scope and an
    /// import can matter in other ways the tokens do not show.
    fn still_checks(&self, import: &crate::ast::ImportDecl, name: Option<&ImportName>) -> bool {
        let Some(confirm) = &self.confirm else {
            return true;
        };
        let last = self.import_last_line(import);
        let replacement = match (&import.kind, name) {
            (ImportKind::From { module_path, names }, Some(skip)) => {
                let kept = names
                    .iter()
                    .filter(|other| !std::ptr::eq(*other, skip))
                    .map(|other| match &other.alias {
                        Some(alias) => format!("{} as {alias}", other.name),
                        None => other.name.clone(),
                    })
                    .collect::<Vec<_>>();
                if kept.is_empty() {
                    String::new()
                } else {
                    format!("from {} import {}", module_path.join("."), kept.join(", "))
                }
            }
            _ => String::new(),
        };
        let mut changed = String::with_capacity(self.source.len());
        for (index, line) in self.source.lines().enumerate() {
            let number = index + 1;
            if number == import.span.line {
                changed.push_str(&replacement);
            } else if !(import.span.line..=last).contains(&number) {
                changed.push_str(line);
            }
            changed.push('\n');
        }
        confirm(&changed)
    }

    fn unused_private_functions(&mut self, module: &Module) {
        let used = self.used_names(module);
        for item in &module.items {
            let Item::Function(function) = item else {
                continue;
            };
            let name = function.name.as_str();
            let exempt = function.public
                || name == "main"
                || name.starts_with("test_")
                || name.starts_with("bench_")
                || name.starts_with("__")
                || name.contains('$')
                || matches!(name, "setup" | "teardown")
                || function.export.is_some()
                || !function.decorators.is_empty()
                || function.lemma;
            // The declaration names the function once.
            if exempt || used.get(name).copied().unwrap_or(0) > 1 {
                continue;
            }
            let span = self.name_span(function.span, name);
            self.push(
                Diagnostic::coded_at(
                    UNUSED_PRIVATE_FUNCTION,
                    span,
                    format!("function `{name}` is never used"),
                )
                .with_help("remove it, or mark it `public` if other modules should call it"),
            );
        }
    }

    /// The rules that read the editor analysis: the compiler's warnings,
    /// and unused parameters.
    fn analysis_rules(&mut self, analysis: &crate::AnalysisOutput, module: &Module) {
        self.unused_imports(analysis, module);
        for warning in &analysis.diagnostics {
            if warning.code == UNREACHABLE_CODE {
                let span = Span::new(warning.line + 1, warning.start_character + 1);
                let mut finding =
                    Diagnostic::coded_at(UNREACHABLE_CODE, span, warning.message.clone());
                for help in &warning.help {
                    finding = finding.with_help(help.clone());
                }
                self.push(finding);
            }
        }
        for warning in &analysis.diagnostics {
            if warning.code != UNUSED_VARIABLE {
                continue;
            }
            let span = Span::new(warning.line + 1, warning.start_character + 1);
            let mut finding = Diagnostic::coded_at(UNUSED_VARIABLE, span, warning.message.clone());
            for help in &warning.help {
                finding = finding.with_help(help.clone());
            }
            let name = self
                .line(span.line)
                .get(warning.start_character..warning.end_character)
                .unwrap_or("");
            if !name.is_empty() {
                finding = finding.with_edit(span, span, "_");
                finding.edits[0].applicability = "maybe-incorrect".to_string();
            }
            self.push(finding);
        }
        // The analysis records each read of a parameter with the
        // parameter's place as its definition.
        let read_places = analysis
            .occurrences
            .iter()
            .filter_map(|occurrence| occurrence.definition.as_ref())
            .map(|definition| (definition.line + 1, definition.start_character + 1))
            .collect::<BTreeSet<_>>();
        for function in plain_functions(module) {
            let stub = function.body.iter().all(|stmt| {
                matches!(stmt, Stmt::Pass(_)) || matches!(stmt, Stmt::Assert(assert) if assert.todo)
            });
            if stub || function.name.starts_with("__") || function.export.is_some() {
                continue;
            }
            for param in &function.params {
                let name = param.name.as_str();
                if name == "self" || name.starts_with('_') {
                    continue;
                }
                let span = self.name_span(param.span, name);
                if read_places.contains(&(span.line, span.column)) {
                    continue;
                }
                self.push(
                    Diagnostic::coded_at(
                        UNUSED_PARAMETER,
                        span,
                        format!("parameter `{name}` is never read"),
                    )
                    .with_help(format!(
                        "remove it, or rename it to `_{name}` if callers must pass it"
                    )),
                );
            }
        }
    }

    /// Applies suppressions and levels, and orders the findings by place.
    fn finish(self, module: &Module, settings: &LintSettings) -> Vec<Diagnostic> {
        let suppressions = Suppressions::new(&self.lines, module);
        let mut findings = self
            .findings
            .into_iter()
            .filter_map(|mut finding| {
                let rule = lint_rule(&finding.code)?;
                let level = settings.level(rule.code);
                if level == LintLevel::Allow {
                    return None;
                }
                let line = finding.span.map_or(0, |span| span.line);
                if suppressions.allows(rule, line) {
                    return None;
                }
                finding.severity = match level {
                    LintLevel::Deny => DiagnosticSeverity::Error,
                    _ => DiagnosticSeverity::Warning,
                };
                finding
                    .notes
                    .push(format!("`{}` is set to `{}`", rule.name, level.name()));
                Some(finding)
            })
            .collect::<Vec<_>>();
        findings.sort_by_key(|finding| {
            let span = finding.span.unwrap_or(Span::new(0, 0));
            (span.line, span.column, finding.code.clone())
        });
        findings.dedup_by(|a, b| a.code == b.code && a.span == b.span);
        findings
    }
}

/// The places a file turns a rule off: `@allow(name)` on a function, and a
/// `# aura: allow(name)` comment on the line or alone on the line above.
/// A comment may name the rule, its code, or `all`. The compiler's own
/// `# allow(CODE)` at the end of the line counts too, so one comment
/// silences a finding in `aura check` and `aura lint` alike.
pub(crate) struct Suppressions<'a> {
    lines: &'a [&'a str],
    scopes: Vec<FunctionScope>,
}

impl<'a> Suppressions<'a> {
    pub(crate) fn new(lines: &'a [&'a str], module: &Module) -> Self {
        Self {
            lines,
            scopes: function_scopes(module),
        }
    }

    pub(crate) fn allows(&self, rule: &LintRule, line: usize) -> bool {
        let scope_allows = self
            .scopes
            .iter()
            .rev()
            .find(|scope| scope.start <= line)
            .is_some_and(|scope| scope.allowed.iter().any(|name| name == rule.name));
        if scope_allows {
            return true;
        }
        let text_of = |number: usize| {
            number
                .checked_sub(1)
                .and_then(|index| self.lines.get(index))
        };
        if text_of(line).is_some_and(|text| {
            text.trim_end()
                .ends_with(&format!("# allow({})", rule.code))
        }) {
            return true;
        }
        [line, line.saturating_sub(1)]
            .into_iter()
            .filter_map(|candidate| Some((candidate, text_of(candidate)?)))
            // The line above counts only when it is a comment by itself.
            .filter(|(candidate, text)| *candidate == line || text.trim_start().starts_with('#'))
            .flat_map(|(_, text)| allow_comment_names(text))
            .any(|name| name == rule.name || name == rule.code || name == "all")
    }
}

enum Pending<'e> {
    Finding(Diagnostic),
    Block(&'e [Stmt]),
}

/// The rule names a `# aura: allow(name, ...)` comment on `text` lists.
fn allow_comment_names(text: &str) -> Vec<String> {
    let Some(hash) = text.find('#') else {
        return Vec::new();
    };
    let comment = text[hash + 1..].trim_start();
    let Some(rest) = comment.strip_prefix("aura:") else {
        return Vec::new();
    };
    let Some(rest) = rest.trim_start().strip_prefix("allow(") else {
        return Vec::new();
    };
    let Some(close) = rest.find(')') else {
        return Vec::new();
    };
    rest[..close]
        .split(',')
        .map(|name| name.trim().trim_matches('"').to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// Each function's first line and its `@allow` names, sorted by line. A
/// function's lines run to the next declaration's first line.
fn function_scopes(module: &Module) -> Vec<FunctionScope> {
    let mut scopes = Vec::new();
    let mut push = |function: &FunctionDecl| {
        let start = function
            .decorators
            .iter()
            .map(|decorator| decorator.span.line)
            .chain(std::iter::once(function.span.line))
            .min()
            .unwrap_or(function.span.line);
        scopes.push(FunctionScope {
            start,
            allowed: function.allowed_lints.clone(),
        });
    };
    for item in &module.items {
        match item {
            Item::Function(function) => push(function),
            Item::Class(class) => class.methods.iter().for_each(&mut push),
            Item::Trait(trait_decl) => trait_decl.methods.iter().for_each(&mut push),
            Item::Impl(impl_decl) => impl_decl.methods.iter().for_each(&mut push),
            _ => {}
        }
    }
    // Other declarations and top-level statements end the function above.
    for item in &module.items {
        let span = match item {
            Item::Class(class) => Some(class.span),
            Item::Enum(enum_decl) => Some(enum_decl.span),
            Item::Trait(trait_decl) => Some(trait_decl.span),
            Item::Impl(impl_decl) => Some(impl_decl.span),
            Item::TypeAlias(alias) => Some(alias.span),
            _ => None,
        };
        if let Some(span) = span {
            scopes.push(FunctionScope {
                start: span.line,
                allowed: Vec::new(),
            });
        }
    }
    for stmt in &module.top_level_stmts {
        scopes.push(FunctionScope {
            start: stmt_span(stmt).line,
            allowed: Vec::new(),
        });
    }
    scopes.sort_by_key(|scope| scope.start);
    scopes
}

/// Module functions and class methods: the functions whose parameters no
/// trait fixes.
fn plain_functions(module: &Module) -> Vec<&FunctionDecl> {
    let mut functions = Vec::new();
    for item in &module.items {
        match item {
            Item::Function(function) => functions.push(function),
            Item::Class(class) => functions.extend(class.methods.iter()),
            _ => {}
        }
    }
    functions
}

fn naming(span: Span, kind: &str, name: &str, style: &str) -> Diagnostic {
    Diagnostic::coded_at(
        NAMING_CONVENTION,
        span,
        format!("{kind} `{name}` is not written in {style}"),
    )
    .with_help(format!("rename it to `{}`", restyle(name, style)))
}

fn restyle(name: &str, style: &str) -> String {
    let words = split_words(name);
    if style == "PascalCase" {
        words
            .iter()
            .map(|word| {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                    .unwrap_or_default()
            })
            .collect()
    } else {
        let prefix = name.len() - name.trim_start_matches('_').len();
        "_".repeat(prefix) + &words.join("_")
    }
}

fn split_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for ch in name.chars() {
        if ch == '_' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && previous_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        previous_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        current.push(ch.to_ascii_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// `snake_case`, allowing leading underscores and digits after the first
/// letter. `_` alone is a name too.
pub fn is_snake_case(name: &str) -> bool {
    let trimmed = name.trim_start_matches('_');
    trimmed.is_empty()
        || trimmed.starts_with(|ch: char| ch.is_ascii_lowercase())
            && trimmed
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn is_upper_snake_case(name: &str) -> bool {
    let trimmed = name.trim_start_matches('_');
    trimmed.starts_with(|ch: char| ch.is_ascii_uppercase())
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// `PascalCase`: a capital letter first and no underscores after it.
pub fn is_pascal_case(name: &str) -> bool {
    let trimmed = name.trim_start_matches('_');
    trimmed.starts_with(|ch: char| ch.is_ascii_uppercase())
        && trimmed.chars().all(|ch| ch.is_ascii_alphanumeric())
}

fn bool_word(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn literal_bool(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::Bool(value) => Some(*value),
        ExprKind::Group(inner) => literal_bool(inner),
        _ => None,
    }
}

fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Assign(stmt) => stmt.span,
        Stmt::View(stmt) => stmt.span,
        Stmt::Destructure(stmt) => stmt.span,
        Stmt::Pass(stmt) => stmt.span,
        Stmt::Assert(stmt) => stmt.span,
        Stmt::Return(stmt) => stmt.span,
        Stmt::If(stmt) => stmt.span,
        Stmt::Match(stmt) => stmt.span,
        Stmt::For(stmt) => stmt.span,
        Stmt::With(stmt) => stmt.span,
        Stmt::While(stmt) => stmt.span,
        Stmt::Break(stmt) => stmt.span,
        Stmt::Continue(stmt) => stmt.span,
        Stmt::Expr(stmt) => stmt.span,
    }
}

/// Each expression `stmt` holds directly, not those of nested blocks.
fn for_each_own_expr<'s>(stmt: &'s Stmt, visit: &mut dyn FnMut(&'s Expr)) {
    match stmt {
        Stmt::Assign(assign) => {
            visit(&assign.value);
            match &assign.target {
                AssignTarget::Name(_) => {}
                AssignTarget::Member { object, .. } => visit(object),
                AssignTarget::Index { object, index } => {
                    visit(object);
                    visit(index);
                }
            }
        }
        Stmt::View(view) => visit(&view.source),
        Stmt::Destructure(destructure) => visit(&destructure.value),
        Stmt::Assert(assert) => {
            if !assert.proof_only {
                visit(&assert.condition);
            }
            if let Some(message) = &assert.message {
                visit(message);
            }
        }
        Stmt::Return(ret) => {
            if let Some(value) = &ret.value {
                visit(value);
            }
        }
        Stmt::If(if_stmt) => {
            for branch in &if_stmt.branches {
                visit(&branch.condition);
            }
        }
        Stmt::Match(match_stmt) => {
            visit(&match_stmt.scrutinee);
            for arm in &match_stmt.arms {
                if let Some(guard) = &arm.guard {
                    visit(guard);
                }
            }
        }
        Stmt::For(for_stmt) => visit(&for_stmt.iterable),
        Stmt::With(with) => visit(&with.value),
        Stmt::While(while_stmt) => visit(&while_stmt.condition),
        Stmt::Expr(expr_stmt) => visit(&expr_stmt.expr),
        Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
    }
}

fn nested_blocks(stmt: &Stmt) -> Vec<&[Stmt]> {
    match stmt {
        Stmt::If(if_stmt) => if_stmt
            .branches
            .iter()
            .map(|branch| branch.body.as_slice())
            .chain(if_stmt.else_body.as_deref())
            .collect(),
        Stmt::Match(match_stmt) => match_stmt
            .arms
            .iter()
            .map(|arm| arm.body.as_slice())
            .collect(),
        Stmt::For(for_stmt) => vec![&for_stmt.body],
        Stmt::With(with) => vec![&with.body],
        Stmt::While(while_stmt) => vec![&while_stmt.body],
        _ => Vec::new(),
    }
}

/// Lints `source` text for the fixed rules only (no checking, analysis or
/// package), with the default settings. Tests and the REPL use it.
#[doc(hidden)]
pub fn lint_parsed_module(source: &str, module: &Module) -> Vec<Diagnostic> {
    let mut linter = Linter::new(source);
    linter.module_rules(module);
    linter.finish(module, &LintSettings::default())
}

#[cfg(test)]
#[path = "lint_tests.rs"]
mod tests;
