mod api_docs;
mod class_items;
mod profile;
use class_items::method_source_name;
mod requests;
mod systems_data;
use crate::sema::{recover, sandbox};
pub use api_docs::{
    api_module_from_program, render_api_markdown, ApiDeclaration, ApiMember, ApiModule,
    API_DOCS_SCHEMA_VERSION,
};
pub use profile::with_freestanding_analysis;
pub use requests::{
    prepare_rename_path_source, references_path_source, rename_path_source,
    signature_help_path_source, AnalysisRename, AnalysisSignatureHelp,
};

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use crate::ast::{
    AssignStmt, AssignTarget, BinaryOp, ComprehensionOutput, DocString, Expr, ExprKind,
    FunctionDecl, ImportKind, Item, LambdaParam, MatchArm, Module, Param, ParamMode, Pattern,
    ReceiverKind, Stmt, TypeRef, VariantPattern, ViewStmt, WithStmt,
};
use crate::call::{
    bind_call_arguments, callable_params_from_decl, sequence_builtin_element_type,
    BuiltinAssociatedFunction, BuiltinClassConstructor, BuiltinFunction, BuiltinMember,
    CallConvention, ALL_BUILTIN_ASSOCIATED_FUNCTIONS, ALL_BUILTIN_FUNCTIONS,
};
use crate::diag::{Diagnostic, Result, RuntimeSourceSpan, Span};
use crate::parser;
use crate::sema::{
    builtin_duration_binary_result, resolve_param_passing, substitute_trait_bound, AliasInfo,
    ClassInfo, ClosureInfo, ComprehensionInfo, EnumInfo, ExternFunctionInfo, FunctionInfo,
    FunctionParamContract, FunctionSignature, MethodInfo, OpaqueHandleInfo, Program, TraitBound,
    Type,
};
use crate::sema::{lookup_type, optional_type, poll_type};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisOutput {
    pub diagnostics: Vec<AnalysisDiagnostic>,
    /// Half-open ranges of zero-based source lines discarded by build-time selection.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inactive_lines: Vec<std::ops::Range<usize>>,
    pub symbols: Vec<AnalysisSymbol>,
    pub occurrences: Vec<AnalysisOccurrence>,
    /// Source files read for the modules the analyzed file imports, directly
    /// or transitively, including when the file does not check.
    pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisDiagnostic {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    pub code: String,
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
    pub message: String,
    pub severity: u8,
    pub secondary_spans: Vec<AnalysisDiagnosticSpan>,
    pub notes: Vec<String>,
    pub help: Vec<String>,
    pub edits: Vec<AnalysisDiagnosticEdit>,
    pub call_frames: Vec<AnalysisRuntimeCallFrame>,
    pub task_ancestry: Vec<AnalysisRuntimeTaskFrame>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisDiagnosticSpan {
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisDiagnosticEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
    pub replacement: String,
    pub applicability: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisFrameSpan {
    pub file_path: Option<String>,
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisRuntimeCallFrame {
    pub function: String,
    pub span: AnalysisFrameSpan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisRuntimeTaskFrame {
    pub task_function: String,
    pub task_entry_span: AnalysisFrameSpan,
    pub parent_function: String,
    pub spawn_span: AnalysisFrameSpan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisSymbol {
    pub name: String,
    pub kind: String,
    pub detail: String,
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
    pub children: Vec<AnalysisSymbol>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisOccurrence {
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
    pub hover: String,
    pub definition: Option<AnalysisRange>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisRange {
    pub file_path: Option<String>,
    pub line: usize,
    pub start_character: usize,
    pub end_character: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisCompletion {
    pub name: String,
    pub kind: String,
    pub detail: String,
    /// The first non-empty line of the declaration's docstring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
}

#[derive(Clone)]
struct BindingInfo {
    ty: Type,
    trait_bounds: Vec<TraitBound>,
    definition: AnalysisRange,
    hover: String,
}

#[derive(Clone)]
struct ResolvedSymbol {
    hover: String,
    definition: Option<AnalysisRange>,
}

#[derive(Clone)]
struct ResolvedMember {
    hover: String,
    definition: Option<AnalysisRange>,
    ty: Option<Type>,
}

pub fn analyze_source(source: &str) -> AnalysisOutput {
    analyze_with_checker(
        None,
        source,
        |error| error.render_path.is_none(),
        crate::check_source,
    )
}

pub fn analyze_path_source(path: &Path, source: &str) -> AnalysisOutput {
    let analyzed = crate::absolutize(path);
    let is_local = |error: &Diagnostic| {
        error
            .render_path
            .as_deref()
            .is_none_or(|rendered| crate::absolutize(Path::new(rendered)) == analyzed)
    };
    let (mut output, reads) = crate::with_source_reads(|| {
        let mut output = analyze_with_checker(Some(path), source, is_local, |candidate| {
            profile::check(path, candidate)
        });
        // Recovery for completions can replace statements. Report only
        // diagnostics from the original editor buffer and its package.
        let diagnostics = crate::source_diagnostics(path, source, 50, false);
        if !diagnostics.is_empty() {
            let mut reports = diagnostics
                .iter()
                .map(analysis_diagnostic)
                .collect::<Vec<_>>();
            for report in &mut reports {
                if report.code == "AU5001" {
                    if let Some(local) = output.diagnostics.iter().find(|d| {
                        d.code == report.code
                            && d.line == report.line
                            && d.start_character == report.start_character
                    }) {
                        report.end_character = local.end_character;
                    }
                }
            }
            output.diagnostics = reports;
        }
        output
    });
    output.dependencies = reads
        .into_iter()
        .filter(|read| *read != analyzed)
        .map(|read| read.display().to_string())
        .collect();
    output
}

pub fn complete_path_source(
    path: &Path,
    source: &str,
    line: usize,
    character: usize,
    trigger_character: Option<char>,
) -> Result<Vec<AnalysisCompletion>> {
    let analyzed = crate::absolutize(path);
    let is_local = |error: &Diagnostic| {
        error
            .render_path
            .as_deref()
            .is_none_or(|rendered| crate::absolutize(Path::new(rendered)) == analyzed)
    };
    if let Some(completions) = import_completions(Some(path), source, line, character) {
        return Ok(completions);
    }
    complete_with_checker(
        source,
        line,
        character,
        trigger_character,
        is_local,
        |candidate| profile::check(path, candidate),
    )
}

pub fn analyze_program(source: &str, program: &Program) -> AnalysisOutput {
    let symbols = symbols_from_module(&program.module, source);
    AnalysisBuilder::new(source, program, symbols).build()
}

pub fn complete_source(
    source: &str,
    line: usize,
    character: usize,
    trigger_character: Option<char>,
) -> Result<Vec<AnalysisCompletion>> {
    if let Some(completions) = import_completions(None, source, line, character) {
        return Ok(completions);
    }
    complete_with_checker(
        source,
        line,
        character,
        trigger_character,
        |error: &Diagnostic| error.render_path.is_none(),
        crate::check_source,
    )
}

fn analyze_with_checker<L, F>(
    path: Option<&Path>,
    source: &str,
    is_local: L,
    mut check_program: F,
) -> AnalysisOutput
where
    L: Fn(&Diagnostic) -> bool,
    F: FnMut(&str) -> Result<Program>,
{
    match profile::parse(source) {
        Err(error) => {
            if let Some(program) =
                recover_checked_program_after_parse_error_with(source, &error, &mut check_program)
            {
                let mut output = analyze_program(source, &program);
                output.diagnostics.insert(0, analysis_diagnostic(&error));
                output
            } else if let Some((program, later)) =
                recover_program_for_analysis(source, &error, &is_local, &mut check_program)
            {
                let mut output = analyze_program(source, &program);
                output.diagnostics = std::iter::once(&error)
                    .chain(&later)
                    .map(analysis_diagnostic)
                    .collect();
                output
            } else {
                AnalysisOutput {
                    diagnostics: vec![analysis_diagnostic(&error)],
                    inactive_lines: Vec::new(),
                    symbols: Vec::new(),
                    occurrences: Vec::new(),
                    dependencies: Vec::new(),
                }
            }
        }
        Ok(syntax) => {
            match check_program(source) {
                Err(error) => {
                    // A bad active declaration can prevent checking, but the selected
                    // outline and inactive suites still belong to this configuration.
                    let module = match path {
                        Some(path) => crate::parse_path_with_source(path, source),
                        None => parser::parse(source),
                    }
                    .unwrap_or(syntax);
                    let symbols = symbols_from_module(&module, source);
                    // Keep hover, definitions, and references alive in the
                    // rest of the file while one statement is wrong.
                    if let Some((program, later)) =
                        recover_program_for_analysis(source, &error, &is_local, &mut check_program)
                    {
                        let mut output = AnalysisBuilder::new(source, &program, symbols).build();
                        output.diagnostics = std::iter::once(&error)
                            .chain(&later)
                            .map(analysis_diagnostic)
                            .collect();
                        return output;
                    }
                    AnalysisOutput {
                        diagnostics: vec![analysis_diagnostic(&error)],
                        inactive_lines: module.inactive_lines,
                        symbols,
                        occurrences: Vec::new(),
                        dependencies: Vec::new(),
                    }
                }
                Ok(program) => {
                    // The checked module contains generated declarations for decorators.
                    // Show the user's source declarations that survived branch selection.
                    let mut symbols = symbols_from_module(&syntax, source);
                    if !program.module.inactive_lines.is_empty() {
                        let active = |symbol: &AnalysisSymbol| {
                            !program
                                .module
                                .inactive_lines
                                .iter()
                                .any(|lines| lines.contains(&symbol.line))
                        };
                        symbols.retain(&active);
                        for symbol in &mut symbols {
                            symbol.children.retain(&active);
                        }
                    }
                    let mut output = AnalysisBuilder::new(source, &program, symbols).build();
                    output.diagnostics.extend(
                        profile::diagnostics(&program)
                            .iter()
                            .filter(|error| is_local(error))
                            .map(analysis_diagnostic),
                    );
                    output.diagnostics.extend(
                        crate::warnings::checked_warnings(source, &program, &output.occurrences)
                            .iter()
                            .map(|warning| {
                                let mut diagnostic = analysis_diagnostic(warning);
                                if warning.code == "AU5001" {
                                    if let Some(binding) =
                                        output.occurrences.iter().find(|occurrence| {
                                            occurrence.line == diagnostic.line
                                                && occurrence.start_character
                                                    == diagnostic.start_character
                                        })
                                    {
                                        diagnostic.end_character = binding.end_character;
                                    }
                                }
                                diagnostic
                            }),
                    );
                    output
                }
            }
        }
    }
}

fn complete_with_checker<L, F>(
    source: &str,
    line: usize,
    character: usize,
    trigger_character: Option<char>,
    is_local: L,
    mut check_program: F,
) -> Result<Vec<AnalysisCompletion>>
where
    L: Fn(&Diagnostic) -> bool,
    F: FnMut(&str) -> Result<Program>,
{
    // `s.up` or `Array[int32].from_` asked for without the `.` trigger, such
    // as by Ctrl+Space or after a deletion, still completes members.
    let (trigger_character, character) = match trigger_character {
        None => match member_dot_before(source.lines().nth(line).unwrap_or(""), character) {
            Some(dot) => (Some('.'), dot + 1),
            None => (None, character),
        },
        trigger => (trigger, character),
    };
    let capture_opener = lambda_capture_opener_before_position(source, line, character);
    let program = match check_program(source) {
        Ok(program) => program,
        Err(error) => {
            let recovered = if trigger_character == Some('.') {
                recover_checked_program_after_position(source, line, character, &mut check_program)
            } else if let Some(opener) = capture_opener {
                let recovered = replace_lambda_capture_statement_with_recovery_stmt(source, opener);
                recover_checked_program_after_member_errors(&recovered, &mut check_program)
            } else if !cursor_statement_is_block_header(source, line) {
                // A name still being typed (`li` on its way to `limits`, or
                // an empty f-string `{}`) leaves the program unchecked.
                // Replace the statement under the cursor so the surrounding
                // scope still checks.
                let recovered = replace_dangling_member_stmt_with_recovery_stmt(source, line);
                recover_checked_program_after_member_errors(&recovered, &mut check_program)
            } else {
                None
            };
            // Errors elsewhere in the file are replaced one statement at a
            // time, as analysis does. A broken declaration header keeps its
            // error.
            match recovered {
                Some(program) => program,
                None => recover_around_cursor(source, line, &is_local, &mut check_program)
                    .ok_or(error)?,
            }
        }
    };
    let builder = AnalysisBuilder::new(source, &program, Vec::new());
    builder.complete(line, character, trigger_character)
}

struct AnalysisBuilder<'a> {
    source_lines: Vec<&'a str>,
    program: &'a Program,
    output: AnalysisOutput,
    type_parameters: BTreeSet<String>,
    /// Module docstrings read from imported source files, by source path.
    module_docs: std::cell::RefCell<BTreeMap<String, Option<DocString>>>,
    /// Imported module source lines, by source path.
    module_sources: std::cell::RefCell<BTreeMap<String, Vec<String>>>,
}

impl<'a> AnalysisBuilder<'a> {
    fn new(source: &'a str, program: &'a Program, symbols: Vec<AnalysisSymbol>) -> Self {
        Self {
            source_lines: source.lines().collect(),
            program,
            type_parameters: BTreeSet::new(),
            module_docs: Default::default(),
            module_sources: Default::default(),
            output: AnalysisOutput {
                diagnostics: Vec::new(),
                inactive_lines: program.module.inactive_lines.clone(),
                symbols,
                occurrences: Vec::new(),
                dependencies: Vec::new(),
            },
        }
    }

    fn build(mut self) -> AnalysisOutput {
        self.visit_import_aliases();
        self.visit_declaration_types();
        let mut top_level_scope = BTreeMap::new();
        for constant in &self.program.module.constants {
            self.visit_expr(&constant.value, &top_level_scope);
            if let Some(info) = self.program.constants.get(&constant.name) {
                let binding = self.constant_binding_info(&constant.name, info);
                if constant.mutable {
                    self.push_occurrence(
                        binding.definition.clone(),
                        binding.hover.clone(),
                        Some(binding.definition.clone()),
                    );
                    if let Some(annotation) = &constant.annotation {
                        self.visit_type_reference(annotation);
                    }
                }
                top_level_scope.insert(constant.name.clone(), binding);
            }
        }
        self.visit_stmts(&self.program.top_level_stmts, &mut top_level_scope);

        for item in &self.program.module.items {
            match item {
                Item::Function(function_decl) => {
                    self.type_parameters = function_decl.type_params.iter().cloned().collect();
                    let function_info = self.program.functions.get(&function_decl.name).unwrap();
                    let mut scope = self.function_scope(function_decl, function_info);
                    self.visit_stmts(&function_decl.body, &mut scope);
                }
                Item::Class(class_decl) => {
                    // Union methods come from the parser and have no user-written bodies.
                    if class_decl.c_union.is_some() {
                        continue;
                    }
                    let class_info = self.program.classes.get(&class_decl.name).unwrap();
                    for method in &class_decl.methods {
                        self.type_parameters = class_decl
                            .type_params
                            .iter()
                            .chain(&method.type_params)
                            .cloned()
                            .collect();
                        self.visit_class_item_declaration(class_info, method);
                        let method_info = class_info.methods.get(&method.name).unwrap();
                        let mut scope =
                            self.method_scope(class_decl.name.as_str(), method, method_info);
                        self.visit_stmts(&method.body, &mut scope);
                    }
                }
                Item::TypeAlias(_)
                | Item::Enum(_)
                | Item::ExternFunction(_)
                | Item::ExternOpaqueClass(_)
                | Item::Trait(_)
                | Item::Impl(_) => {}
            }
        }

        for implementation in self
            .program
            .trait_impls
            .iter()
            .filter(|implementation| implementation.module_name == self.program.module_name)
        {
            for method in implementation.methods.values() {
                self.type_parameters = implementation
                    .type_params
                    .iter()
                    .chain(&method.decl.type_params)
                    .cloned()
                    .collect();
                let mut scope = self.implementation_scope(implementation, method);
                self.visit_stmts(&method.decl.body, &mut scope);
            }
        }
        self.output
    }

    fn visit_function_types(&mut self, declaration: &FunctionDecl) {
        let previous = self.type_parameters.clone();
        self.type_parameters
            .extend(declaration.type_params.iter().cloned());
        for parameter in &declaration.params {
            self.visit_type_reference(&parameter.ty);
        }
        self.visit_type_reference(&declaration.return_type);
        for bound in declaration.type_param_bounds.values().flatten() {
            self.visit_type_reference(bound);
        }
        self.type_parameters = previous;
    }

    fn visit_declaration_types(&mut self) {
        for item in &self.program.module.items {
            self.type_parameters.clear();
            match item {
                Item::TypeAlias(alias) => {
                    self.type_parameters
                        .extend(alias.type_params.iter().cloned());
                    self.visit_type_reference(&alias.target);
                }
                Item::Function(function) => self.visit_function_types(function),
                Item::Class(class) => {
                    self.type_parameters
                        .extend(class.type_params.iter().cloned());
                    for field in &class.fields {
                        self.visit_type_reference(&field.ty);
                    }
                    for method in &class.methods {
                        self.visit_function_types(method);
                    }
                }
                Item::Enum(enumeration) => {
                    self.type_parameters
                        .extend(enumeration.type_params.iter().cloned());
                    for variant in &enumeration.variants {
                        for payload in &variant.payloads {
                            self.visit_type_reference(&payload.ty);
                        }
                    }
                }
                Item::Trait(declaration) => {
                    self.type_parameters
                        .extend(declaration.type_params.iter().cloned());
                    for bound in &declaration.supertraits {
                        self.visit_type_reference(bound);
                    }
                    for method in &declaration.methods {
                        self.visit_function_types(method);
                    }
                }
                Item::Impl(declaration) => {
                    self.type_parameters
                        .extend(declaration.type_params.iter().cloned());
                    self.visit_type_reference(&declaration.for_type);
                    self.visit_delegation_field(declaration);
                    for argument in &declaration.trait_args {
                        self.visit_type_reference(argument);
                    }
                    for method in &declaration.methods {
                        self.visit_function_types(method);
                    }
                }
                Item::ExternFunction(function) => {
                    for parameter in &function.params {
                        self.visit_type_reference(&parameter.ty);
                    }
                    self.visit_type_reference(&function.return_type);
                }
                Item::ExternOpaqueClass(_) => {}
            }
        }
        self.type_parameters.clear();
    }

    fn visit_type_reference(&mut self, ty: &TypeRef) {
        use crate::ast::TypeRefKind;
        match &ty.kind {
            TypeRefKind::Named { name, args } => {
                if !self.type_parameters.contains(name) {
                    let scope = BTreeMap::new();
                    let resolved = if let Ok(expression) = parser::parse_expression(name) {
                        match &expression.kind {
                            ExprKind::Name(name) => self.resolve_name(name, &scope),
                            ExprKind::Member { object, field } => self
                                .resolve_member_expr(object, field, &scope)
                                .map(|member| ResolvedSymbol {
                                    hover: member.hover,
                                    definition: member.definition,
                                }),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(symbol) = resolved {
                        let prefix = name.rfind('.').map_or(0, |offset| offset + 1);
                        let span = Span::new(ty.span.line, ty.span.column + prefix);
                        self.push_occurrence(
                            range_from_span(span, name.len() - prefix),
                            symbol.hover,
                            symbol.definition,
                        );
                    }
                }
                for argument in args {
                    self.visit_type_reference(argument);
                }
            }
            TypeRefKind::Tuple(elements) | TypeRefKind::Union(elements) => {
                for element in elements {
                    self.visit_type_reference(element);
                }
            }
            TypeRefKind::Function {
                params,
                return_type,
                ..
            } => {
                for parameter in params {
                    self.visit_type_reference(&parameter.ty);
                }
                self.visit_type_reference(return_type);
            }
            TypeRefKind::Callable { signature, .. } => self.visit_type_reference(signature),
        }
    }

    fn visit_import_aliases(&mut self) {
        let empty_scope = BTreeMap::new();
        let imports = self.program.module.imports.clone();
        for import in &imports {
            match &import.kind {
                ImportKind::Module {
                    path,
                    alias: Some(alias),
                } => {
                    let Some(range) = self.find_module_alias_range(import.span.line, alias) else {
                        continue;
                    };
                    let target = path.join(".");
                    let definition = self.find_imported_module_range(&target);
                    let hover = self
                        .module_hover(format!("```aura\nmodule {alias} = {target}\n```"), &target);
                    self.push_occurrence(range, hover, definition);
                }
                ImportKind::From { names, .. } => {
                    for imported_name in names {
                        let Some(alias) = imported_name.alias.as_deref() else {
                            continue;
                        };
                        let Some(range) = self.find_from_import_alias_range(
                            imported_name.span.line,
                            imported_name.span.column,
                            alias,
                        ) else {
                            continue;
                        };
                        let Some(resolved) = self.resolve_name(alias, &empty_scope) else {
                            continue;
                        };
                        self.push_occurrence(range, resolved.hover, resolved.definition);
                    }
                }
                ImportKind::Module { alias: None, .. } => {}
            }
        }
    }

    fn find_module_alias_range(&self, line_number: usize, alias: &str) -> Option<AnalysisRange> {
        let line_index = line_number.checked_sub(1)?;
        let line = *self.source_lines.get(line_index)?;
        let start = line.rfind(alias)?;
        Some(AnalysisRange {
            file_path: self.current_source_path(),
            line: line_index,
            start_character: start,
            end_character: start + alias.len(),
        })
    }

    fn find_from_import_alias_range(
        &self,
        line_number: usize,
        imported_name_column: usize,
        alias: &str,
    ) -> Option<AnalysisRange> {
        let line_index = line_number.checked_sub(1)?;
        let line = *self.source_lines.get(line_index)?;
        let segment_start = imported_name_column.saturating_sub(1);
        let remainder = line.get(segment_start..)?;
        let segment = remainder.split(',').next()?;
        let relative_start = segment.rfind(alias)?;
        let start = segment_start + relative_start;
        Some(AnalysisRange {
            file_path: self.current_source_path(),
            line: line_index,
            start_character: start,
            end_character: start + alias.len(),
        })
    }

    fn complete(
        &self,
        line: usize,
        character: usize,
        trigger_character: Option<char>,
    ) -> Result<Vec<AnalysisCompletion>> {
        let line_text = self.source_lines.get(line).copied().unwrap_or("");

        if trigger_character == Some('.') {
            let Some(receiver_text) = extract_receiver_before_dot(line_text, character) else {
                return Ok(Vec::new());
            };
            let receiver_expr = parser::parse_expression(&receiver_text)?;
            let scope = self.scope_for_position(line, character);
            if let ExprKind::Name(name) = &receiver_expr.kind {
                if let Some(binding) = scope.get(name) {
                    if !binding.trait_bounds.is_empty() {
                        return Ok(self.trait_bound_member_completions(&binding.trait_bounds));
                    }
                }
                if !scope.contains_key(name) {
                    let associated = builtin_associated_function_completions(name);
                    if !associated.is_empty() {
                        return Ok(associated);
                    }
                }
            }
            if let ExprKind::Index { object, .. } = &receiver_expr.kind {
                if let ExprKind::Name(name) = &object.kind {
                    if matches!(name.as_str(), "Array" | "list" | "dict" | "set") {
                        return Ok(builtin_specialized_associated_function_completions(
                            name,
                            &receiver_text,
                        ));
                    }
                }
            }
            if let ExprKind::Specialize { expr, .. } = &receiver_expr.kind {
                if let ExprKind::Name(name) = &expr.kind {
                    if matches!(name.as_str(), "Array" | "list" | "dict" | "set") {
                        return Ok(builtin_specialized_associated_function_completions(
                            name,
                            &receiver_text,
                        ));
                    }
                }
            }
            let Some(receiver_type) = self.infer_expr_type(&receiver_expr, &scope) else {
                return Ok(Vec::new());
            };
            return Ok(self.member_completions(&receiver_type));
        }

        let scope = self.scope_for_position(line, character);
        let source = self.source_lines.join("\n");
        let mut completions =
            requests::keyword_argument_completions(self, &source, line, character, &scope);
        completions.extend(self.top_level_completions());
        if crate::freestanding_check_target().is_some() {
            let (name, detail) = if line_text.starts_with(char::is_whitespace) {
                ("asm", "Freestanding inline assembly")
            } else {
                ("module_asm", "Module-level assembly")
            };
            if line_text
                .get(..character)
                .is_some_and(|prefix| name.starts_with(prefix.trim_start()))
            {
                completions.push(AnalysisCompletion {
                    name: name.into(),
                    kind: "keyword".into(),
                    detail: detail.into(),
                    documentation: None,
                });
            }
        }
        completions.retain(|completion| {
            (!matches!(completion.kind.as_str(), "constant" | "variable")
                || scope.contains_key(&completion.name))
                && !is_decorator_generated(&completion.name)
        });
        let mut names = completions
            .iter()
            .map(|completion| completion.name.clone())
            .collect::<BTreeSet<_>>();
        for (name, binding) in scope {
            if !is_generated_binding(&name) && names.insert(name.clone()) {
                completions.push(AnalysisCompletion {
                    name,
                    kind: "variable".to_string(),
                    detail: binding.ty.to_string(),
                    documentation: None,
                });
            }
        }
        Ok(completions)
    }

    fn function_scope(
        &self,
        function_decl: &FunctionDecl,
        function_info: &FunctionInfo,
    ) -> BTreeMap<String, BindingInfo> {
        let mut scope = self.constant_scope();
        for (param, ty) in function_decl
            .params
            .iter()
            .zip(&function_info.signature.params)
        {
            let range = range_from_span(param.span, param.name.len());
            scope.insert(
                param.name.clone(),
                BindingInfo {
                    ty: ty.clone(),
                    trait_bounds: match ty {
                        Type::TypeParam(name) => function_info
                            .type_param_bounds
                            .get(name)
                            .cloned()
                            .unwrap_or_default(),
                        _ => Vec::new(),
                    },
                    definition: range.clone(),
                    hover: format_param_hover(param, ty),
                },
            );
        }
        scope
    }

    fn constant_scope(&self) -> BTreeMap<String, BindingInfo> {
        self.program
            .constants
            .iter()
            .map(|(name, info)| (name.clone(), self.constant_binding_info(name, info)))
            .collect()
    }

    fn constant_scope_before_line(&self, target_line: usize) -> BTreeMap<String, BindingInfo> {
        let ready_local_constants = self
            .program
            .module
            .constants
            .iter()
            .filter(|constant| expression_end_line(&constant.value) < target_line)
            .map(|constant| constant.name.as_str())
            .collect::<BTreeSet<_>>();

        self.program
            .constants
            .iter()
            .filter(|(name, info)| {
                info.module_name != self.program.module_name
                    || ready_local_constants.contains(name.as_str())
            })
            .map(|(name, info)| (name.clone(), self.constant_binding_info(name, info)))
            .collect()
    }

    fn top_level_constant_scope(&self, target_line: usize) -> BTreeMap<String, BindingInfo> {
        let inside_initializer = self.program.module.constants.iter().any(|constant| {
            constant.span.line <= target_line && target_line <= expression_end_line(&constant.value)
        });
        if inside_initializer {
            self.constant_scope_before_line(target_line)
        } else {
            // Executable top-level statements start only after the complete
            // module initialization phase, so every constant is ready there.
            self.constant_scope()
        }
    }

    fn constant_binding_info(&self, name: &str, info: &crate::sema::ConstantInfo) -> BindingInfo {
        BindingInfo {
            ty: info.ty.clone(),
            trait_bounds: Vec::new(),
            definition: self.constant_definition(info),
            hover: self.constant_hover(name, info),
        }
    }

    /// The hover for a module constant. A decorated function shows its
    /// decorators above its signature.
    fn constant_hover(&self, name: &str, info: &crate::sema::ConstantInfo) -> String {
        if info.decl.mutable {
            return format_value_hover("module binding", name, &info.ty);
        }
        let generated = format!("{}{}", crate::sema::UNDECORATED_PREFIX, info.decl.name);
        let function = if info.module_name == self.program.module_name {
            self.program.functions.get(&generated)
        } else {
            self.program
                .module_registry
                .get(&info.module_name)
                .and_then(|namespace| namespace.all_functions.get(&generated))
        };
        match function {
            Some(function) if !function.decl.decorators.is_empty() => {
                let mut decl = function.decl.clone();
                decl.name = name.to_string();
                let decorators = decl
                    .decorators
                    .iter()
                    .map(|decorator| format!("{}\n", decorator.text))
                    .collect::<String>();
                format_function_hover(&decl).replacen(
                    "```aura\n",
                    &format!("```aura\n{decorators}"),
                    1,
                )
            }
            _ => format_value_hover("module constant", name, &info.ty),
        }
    }

    fn method_scope(
        &self,
        class_name: &str,
        method_decl: &FunctionDecl,
        method_info: &MethodInfo,
    ) -> BTreeMap<String, BindingInfo> {
        let mut scope = self.function_scope(
            method_decl,
            &FunctionInfo {
                module_name: self.program.module_name.clone(),
                decl: method_decl.clone(),
                signature: method_info.signature.clone(),
                type_param_bounds: method_info.type_param_bounds.clone(),
            },
        );

        if method_decl.receiver.is_some() {
            let definition = self
                .find_identifier_range(method_decl.span.line, "self")
                .unwrap_or_else(|| range_from_span(method_decl.span, method_decl.name.len()));
            scope.insert(
                "self".to_string(),
                BindingInfo {
                    ty: Type::named(class_name),
                    trait_bounds: Vec::new(),
                    definition,
                    hover: format_value_hover("param", "self", &Type::named(class_name)),
                },
            );
        }

        scope
    }

    fn implementation_scope(
        &self,
        implementation: &crate::sema::TraitImplInfo,
        method: &crate::sema::TraitImplMethodInfo,
    ) -> BTreeMap<String, BindingInfo> {
        let mut bounds = implementation.type_param_bounds.clone();
        bounds.extend(method.type_param_bounds.clone());
        let mut scope = self.function_scope(
            &method.decl,
            &FunctionInfo {
                module_name: implementation.module_name.clone(),
                decl: method.decl.clone(),
                signature: method.signature.clone(),
                type_param_bounds: bounds,
            },
        );
        if method.decl.receiver.is_some() {
            let definition = self
                .find_identifier_range(method.decl.span.line, "self")
                .unwrap_or_else(|| range_from_span(method.decl.span, method.decl.name.len()));
            scope.insert(
                "self".to_owned(),
                BindingInfo {
                    ty: implementation.for_type.clone(),
                    trait_bounds: Vec::new(),
                    definition,
                    hover: format_value_hover("param", "self", &implementation.for_type),
                },
            );
        }
        scope
    }

    fn enclosing_implementation_method(
        &self,
        line: usize,
    ) -> Option<(
        &crate::sema::TraitImplInfo,
        &crate::sema::TraitImplMethodInfo,
    )> {
        self.program
            .trait_impls
            .iter()
            .filter(|implementation| implementation.module_name == self.program.module_name)
            .flat_map(|implementation| {
                implementation
                    .methods
                    .values()
                    .map(move |method| (implementation, method))
            })
            .find(|(_, method)| callable_contains_line(&method.decl.body, line))
    }

    fn scope_for_line(&self, line: usize) -> BTreeMap<String, BindingInfo> {
        let target_line = line + 1;

        if let Some((function_decl, function_info)) = self.enclosing_function(target_line) {
            let mut scope = self.function_scope(function_decl, function_info);
            self.accumulate_scope_from_stmts(&function_decl.body, target_line, &mut scope);
            return scope;
        }

        if let Some((class_name, method_decl, method_info)) = self.enclosing_method(target_line) {
            let mut scope = self.method_scope(class_name, method_decl, method_info);
            self.accumulate_scope_from_stmts(&method_decl.body, target_line, &mut scope);
            return scope;
        }

        if let Some((implementation, method)) = self.enclosing_implementation_method(target_line) {
            let mut scope = self.implementation_scope(implementation, method);
            self.accumulate_scope_from_stmts(&method.decl.body, target_line, &mut scope);
            return scope;
        }

        let mut scope = self.top_level_constant_scope(target_line);
        self.accumulate_scope_from_stmts(&self.program.top_level_stmts, target_line, &mut scope);
        scope
    }

    fn scope_for_position(&self, line: usize, character: usize) -> BTreeMap<String, BindingInfo> {
        let mut scope = self.scope_for_line(line);
        let target_line = line + 1;

        if let Some((function_decl, _)) = self.enclosing_function(target_line) {
            self.extend_lambda_scope_from_stmts(
                &function_decl.body,
                target_line,
                character,
                &mut scope,
            );
        } else if let Some((_, method_decl, _)) = self.enclosing_method(target_line) {
            self.extend_lambda_scope_from_stmts(
                &method_decl.body,
                target_line,
                character,
                &mut scope,
            );
        } else if let Some((_, method)) = self.enclosing_implementation_method(target_line) {
            self.extend_lambda_scope_from_stmts(
                &method.decl.body,
                target_line,
                character,
                &mut scope,
            );
        } else {
            self.extend_lambda_scope_from_stmts(
                &self.program.top_level_stmts,
                target_line,
                character,
                &mut scope,
            );
        }

        scope
    }

    fn closure_info(&self, expr: &Expr) -> Option<&ClosureInfo> {
        self.program.closures.values().find(|info| {
            info.span.line == expr.span.line
                && info.span.column == expr.span.column
                && info.id.module_name == self.program.module_name
        })
    }

    fn comprehension_info(&self, expr: &Expr) -> Option<&ComprehensionInfo> {
        self.program.comprehensions.values().find(|info| {
            info.id.line == expr.span.line
                && info.id.column == expr.span.column
                && info.id.module_name == self.program.module_name
        })
    }

    fn extend_lambda_scope_from_stmts(
        &self,
        stmts: &[Stmt],
        target_line: usize,
        character: usize,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        for stmt in stmts {
            match stmt {
                Stmt::Assign(assign) => {
                    self.extend_lambda_scope_from_expr(
                        &assign.value,
                        target_line,
                        character,
                        scope,
                    );
                    match &assign.target {
                        AssignTarget::Member { object, .. } => self.extend_lambda_scope_from_expr(
                            object,
                            target_line,
                            character,
                            scope,
                        ),
                        AssignTarget::Index { object, index } => {
                            self.extend_lambda_scope_from_expr(
                                object,
                                target_line,
                                character,
                                scope,
                            );
                            self.extend_lambda_scope_from_expr(
                                index,
                                target_line,
                                character,
                                scope,
                            );
                        }
                        AssignTarget::Name(_) => {}
                    }
                }
                Stmt::View(view) => {
                    self.extend_lambda_scope_from_expr(&view.source, target_line, character, scope)
                }
                Stmt::Destructure(destructure) => self.extend_lambda_scope_from_expr(
                    &destructure.value,
                    target_line,
                    character,
                    scope,
                ),
                Stmt::Return(ret) => {
                    if let Some(value) = &ret.value {
                        self.extend_lambda_scope_from_expr(value, target_line, character, scope);
                    }
                }
                Stmt::Assert(assert_stmt) => {
                    self.extend_lambda_scope_from_expr(
                        &assert_stmt.condition,
                        target_line,
                        character,
                        scope,
                    );
                    if let Some(message) = &assert_stmt.message {
                        self.extend_lambda_scope_from_expr(message, target_line, character, scope);
                    }
                }
                Stmt::If(if_stmt) => {
                    for branch in &if_stmt.branches {
                        self.extend_lambda_scope_from_expr(
                            &branch.condition,
                            target_line,
                            character,
                            scope,
                        );
                        self.extend_lambda_scope_from_stmts(
                            &branch.body,
                            target_line,
                            character,
                            scope,
                        );
                    }
                    if let Some(body) = &if_stmt.else_body {
                        self.extend_lambda_scope_from_stmts(body, target_line, character, scope);
                    }
                }
                Stmt::Match(match_stmt) => {
                    self.extend_lambda_scope_from_expr(
                        &match_stmt.scrutinee,
                        target_line,
                        character,
                        scope,
                    );
                    for arm in &match_stmt.arms {
                        self.extend_lambda_scope_from_stmts(
                            &arm.body,
                            target_line,
                            character,
                            scope,
                        );
                    }
                }
                Stmt::For(for_stmt) => {
                    self.extend_lambda_scope_from_expr(
                        &for_stmt.iterable,
                        target_line,
                        character,
                        scope,
                    );
                    self.extend_lambda_scope_from_stmts(
                        &for_stmt.body,
                        target_line,
                        character,
                        scope,
                    );
                }
                Stmt::With(with_stmt) => {
                    self.extend_lambda_scope_from_expr(
                        &with_stmt.value,
                        target_line,
                        character,
                        scope,
                    );
                    self.extend_lambda_scope_from_stmts(
                        &with_stmt.body,
                        target_line,
                        character,
                        scope,
                    );
                }
                Stmt::While(while_stmt) => {
                    self.extend_lambda_scope_from_expr(
                        &while_stmt.condition,
                        target_line,
                        character,
                        scope,
                    );
                    self.extend_lambda_scope_from_stmts(
                        &while_stmt.body,
                        target_line,
                        character,
                        scope,
                    );
                }
                Stmt::Expr(expr_stmt) => self.extend_lambda_scope_from_expr(
                    &expr_stmt.expr,
                    target_line,
                    character,
                    scope,
                ),
                Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
            }
        }
    }

    fn extend_lambda_scope_from_expr(
        &self,
        expr: &Expr,
        target_line: usize,
        character: usize,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        match &expr.kind {
            ExprKind::Lambda { params, body, .. } => {
                let inside = match body {
                    crate::ast::ClosureBody::Expression(value) => {
                        expression_contains_position(value, target_line, character)
                    }
                    crate::ast::ClosureBody::Function { statements, .. } => {
                        target_line >= expr.span.line
                            && statements
                                .last()
                                .is_some_and(|stmt| target_line <= stmt_end_line(stmt))
                    }
                };
                if inside {
                    if let Some(info) = self.closure_info(expr) {
                        for (param, contract) in params.iter().zip(&info.params) {
                            let definition = range_from_span(param.span, param.name.len());
                            scope.insert(
                                param.name.clone(),
                                BindingInfo {
                                    ty: contract.ty.clone(),
                                    trait_bounds: Vec::new(),
                                    definition,
                                    hover: format_lambda_param_hover(param, &contract.ty),
                                },
                            );
                        }
                    }
                    match body {
                        crate::ast::ClosureBody::Expression(value) => {
                            self.extend_lambda_scope_from_expr(value, target_line, character, scope)
                        }
                        crate::ast::ClosureBody::Function { statements, .. } => {
                            self.accumulate_scope_from_stmts(statements, target_line, scope);
                            self.extend_lambda_scope_from_stmts(
                                statements,
                                target_line,
                                character,
                                scope,
                            );
                        }
                    }
                }
            }
            ExprKind::Membership {
                value, container, ..
            } => {
                self.extend_lambda_scope_from_expr(value, target_line, character, scope);
                self.extend_lambda_scope_from_expr(container, target_line, character, scope);
            }
            ExprKind::CompareChain { first, links } => {
                self.extend_lambda_scope_from_expr(first, target_line, character, scope);
                for link in links {
                    self.extend_lambda_scope_from_expr(
                        &link.operand,
                        target_line,
                        character,
                        scope,
                    );
                }
            }
            ExprKind::Member { object, .. }
            | ExprKind::Specialize { expr: object, .. }
            | ExprKind::Cast { expr: object, .. }
            | ExprKind::Unary { expr: object, .. }
            | ExprKind::IsNone { value: object, .. }
            | ExprKind::Try(object)
            | ExprKind::Group(object) => {
                self.extend_lambda_scope_from_expr(object, target_line, character, scope);
            }
            ExprKind::Call { callee, args } => {
                self.extend_lambda_scope_from_expr(callee, target_line, character, scope);
                for arg in args {
                    self.extend_lambda_scope_from_expr(&arg.value, target_line, character, scope);
                }
            }
            ExprKind::FString(parts) => {
                for part in parts {
                    match part {
                        crate::ast::FormatPart::Expr(part_expr)
                        | crate::ast::FormatPart::Formatted {
                            expr: part_expr, ..
                        } => {
                            self.extend_lambda_scope_from_expr(
                                part_expr,
                                target_line,
                                character,
                                scope,
                            );
                        }
                        crate::ast::FormatPart::Literal(_) => {}
                    }
                }
            }
            ExprKind::Binary { left, right, .. } => {
                self.extend_lambda_scope_from_expr(left, target_line, character, scope);
                self.extend_lambda_scope_from_expr(right, target_line, character, scope);
            }
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                self.extend_lambda_scope_from_expr(then_expr, target_line, character, scope);
                self.extend_lambda_scope_from_expr(condition, target_line, character, scope);
                self.extend_lambda_scope_from_expr(else_expr, target_line, character, scope);
            }
            ExprKind::Comprehension { output, clauses } => {
                self.extend_comprehension_scope_for_position(
                    expr,
                    output,
                    clauses,
                    target_line,
                    character,
                    scope,
                );
            }
            ExprKind::Tuple(elements) | ExprKind::List(elements) | ExprKind::Set(elements) => {
                for element in elements {
                    self.extend_lambda_scope_from_expr(element, target_line, character, scope);
                }
            }
            ExprKind::Map(entries) => {
                for entry in entries {
                    self.extend_lambda_scope_from_expr(&entry.key, target_line, character, scope);
                    self.extend_lambda_scope_from_expr(&entry.value, target_line, character, scope);
                }
            }
            ExprKind::Index { object, index } => {
                self.extend_lambda_scope_from_expr(object, target_line, character, scope);
                self.extend_lambda_scope_from_expr(index, target_line, character, scope);
            }
            ExprKind::Slice {
                object, start, end, ..
            } => {
                self.extend_lambda_scope_from_expr(object, target_line, character, scope);
                if let Some(start) = start {
                    self.extend_lambda_scope_from_expr(start, target_line, character, scope);
                }
                if let Some(end) = end {
                    self.extend_lambda_scope_from_expr(end, target_line, character, scope);
                }
            }
            ExprKind::Match {
                scrutinee, arms, ..
            } => {
                self.extend_lambda_scope_from_expr(scrutinee, target_line, character, scope);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.extend_lambda_scope_from_expr(guard, target_line, character, scope);
                    }
                    self.extend_lambda_scope_from_expr(&arm.value, target_line, character, scope);
                }
            }
            ExprKind::Name(_)
            | ExprKind::Int(_)
            | ExprKind::DurationNanos(_)
            | ExprKind::BuiltinOmitted
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::String(_) => {}
        }
    }

    fn extend_comprehension_scope_for_position(
        &self,
        expr: &Expr,
        output: &ComprehensionOutput,
        clauses: &[crate::ast::ComprehensionClause],
        target_line: usize,
        character: usize,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        let Some(first_clause) = clauses.first() else {
            return;
        };
        let expression_start = expression_start_span(expr);
        if position_is_before_span(target_line, character, expression_start)
            || target_line > expression_end_line(expr)
        {
            return;
        }
        let mut comprehension_scope = scope.clone();
        let checked_clause_types = self
            .comprehension_info(expr)
            .map(|info| {
                info.clauses
                    .iter()
                    .map(|clause| clause.binding_type.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // The output is written first but executes after every clause. A
        // cursor before the first `for` therefore sees all comprehension
        // targets, in execution order.
        if position_is_before_span(target_line, character, first_clause.span) {
            for (clause_index, clause) in clauses.iter().enumerate() {
                let binding_ty = checked_clause_types
                    .get(clause_index)
                    .cloned()
                    .unwrap_or(Type::Unit);
                self.insert_scope_target_exact(
                    &clause.target,
                    &binding_ty,
                    "local",
                    &mut comprehension_scope,
                );
            }
            self.extend_lambda_scope_from_comprehension_output(
                output,
                target_line,
                character,
                &mut comprehension_scope,
            );
            *scope = comprehension_scope;
            return;
        }

        for (clause_index, clause) in clauses.iter().enumerate() {
            if position_is_before_span(
                target_line,
                character,
                expression_start_span(&clause.iterable),
            ) {
                *scope = comprehension_scope;
                return;
            }

            let next_clause_span = clauses.get(clause_index + 1).map(|next| next.span);
            let first_filter_span = clause.filters.first().map(expression_start_span);
            let iterable_boundary = first_filter_span.or(next_clause_span);
            if iterable_boundary.is_some_and(|boundary| {
                position_is_before_span(target_line, character, boundary)
                    && !first_filter_span.is_some_and(|filter_span| {
                        self.position_is_after_filter_keyword(
                            target_line,
                            character,
                            clause.span,
                            filter_span,
                        )
                    })
            }) {
                self.extend_lambda_scope_from_expr(
                    &clause.iterable,
                    target_line,
                    character,
                    &mut comprehension_scope,
                );
                *scope = comprehension_scope;
                return;
            }
            if iterable_boundary.is_none() && target_line <= expression_end_line(&clause.iterable) {
                self.extend_lambda_scope_from_expr(
                    &clause.iterable,
                    target_line,
                    character,
                    &mut comprehension_scope,
                );
                *scope = comprehension_scope;
                return;
            }

            let binding_ty = checked_clause_types
                .get(clause_index)
                .cloned()
                .unwrap_or(Type::Unit);
            self.insert_scope_target_exact(
                &clause.target,
                &binding_ty,
                "local",
                &mut comprehension_scope,
            );

            for (filter_index, filter) in clause.filters.iter().enumerate() {
                if position_is_before_span(target_line, character, expression_start_span(filter)) {
                    *scope = comprehension_scope;
                    return;
                }
                let filter_boundary = clause
                    .filters
                    .get(filter_index + 1)
                    .map(expression_start_span)
                    .or(next_clause_span);
                if filter_boundary.is_some_and(|boundary| {
                    position_is_before_span(target_line, character, boundary)
                }) || (filter_boundary.is_none() && target_line <= expression_end_line(filter))
                {
                    self.extend_lambda_scope_from_expr(
                        filter,
                        target_line,
                        character,
                        &mut comprehension_scope,
                    );
                    *scope = comprehension_scope;
                    return;
                }
            }
        }
    }

    fn position_is_after_filter_keyword(
        &self,
        target_line: usize,
        character: usize,
        clause_span: Span,
        following_span: Span,
    ) -> bool {
        let clause_line = clause_span.line.saturating_sub(1);
        let following_line = following_span.line.saturating_sub(1);
        let source_between = self.source_lines[clause_line..=following_line]
            .iter()
            .enumerate()
            .map(|(line_offset, line)| {
                let start = if line_offset == 0 {
                    clause_span.column.saturating_sub(1)
                } else {
                    0
                };
                let end = if clause_line + line_offset == following_line {
                    following_span.column.saturating_sub(1)
                } else {
                    line.len()
                };
                &line[start..end]
            })
            .collect::<Vec<_>>()
            .join("\n");
        let Some(keyword_span) = crate::lexer::lex(&source_between).ok().and_then(|tokens| {
            tokens.into_iter().rev().find_map(|token| {
                matches!(token.kind, crate::lexer::TokenKind::KwIf).then_some(token.span)
            })
        }) else {
            return false;
        };
        let keyword_line = clause_line + keyword_span.line.saturating_sub(1);
        let keyword_byte = if keyword_span.line == 1 {
            clause_span.column.saturating_sub(1) + keyword_span.column.saturating_sub(1)
        } else {
            keyword_span.column.saturating_sub(1)
        };
        let keyword_end = self.source_lines[keyword_line][..keyword_byte]
            .encode_utf16()
            .count()
            + "if".encode_utf16().count();
        (target_line.saturating_sub(1), character) >= (keyword_line, keyword_end)
    }

    fn extend_lambda_scope_from_comprehension_output(
        &self,
        output: &ComprehensionOutput,
        target_line: usize,
        character: usize,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        match output {
            ComprehensionOutput::List(value)
            | ComprehensionOutput::Set(value)
            | ComprehensionOutput::Generator(value) => {
                self.extend_lambda_scope_from_expr(value, target_line, character, scope);
            }
            ComprehensionOutput::Map { key, value } => {
                self.extend_lambda_scope_from_expr(key, target_line, character, scope);
                self.extend_lambda_scope_from_expr(value, target_line, character, scope);
            }
        }
    }

    fn enclosing_function(&self, line: usize) -> Option<(&FunctionDecl, &FunctionInfo)> {
        self.program
            .module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function(function_decl)
                    if callable_contains_line(&function_decl.body, line) =>
                {
                    Some((
                        function_decl,
                        self.program.functions.get(&function_decl.name).unwrap(),
                    ))
                }
                _ => None,
            })
            .next_back()
    }

    fn enclosing_method(&self, line: usize) -> Option<(&str, &FunctionDecl, &MethodInfo)> {
        self.program
            .module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Class(class_decl) => class_decl
                    .methods
                    .iter()
                    .filter(|method| callable_contains_line(&method.body, line))
                    .map(|method| {
                        (
                            class_decl.name.as_str(),
                            method,
                            self.program.classes[&class_decl.name]
                                .methods
                                .get(&method.name)
                                .unwrap(),
                        )
                    })
                    .next_back(),
                _ => None,
            })
            .next_back()
    }

    fn accumulate_scope_from_stmts(
        &self,
        stmts: &[Stmt],
        target_line: usize,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        for stmt in stmts {
            if stmt_start_line(stmt) > target_line {
                break;
            }

            match stmt {
                Stmt::Assign(assign) => self.bind_assignment(assign, scope),
                Stmt::View(view) => {
                    let ty = self
                        .infer_view_source_type(&view.source, scope)
                        .unwrap_or(Type::Unit);
                    self.insert_scope_binding(
                        &view.name,
                        ty,
                        view.span.line,
                        if view.mutable { "mutable view" } else { "view" },
                        scope,
                    );
                }
                Stmt::Destructure(destructure) => {
                    let ty = self
                        .infer_expr_type(&destructure.value, scope)
                        .unwrap_or(Type::Unit);
                    self.insert_scope_target(
                        &destructure.target,
                        &ty,
                        destructure.span.line,
                        "binding",
                        scope,
                    );
                }
                Stmt::If(if_stmt) => {
                    for branch in &if_stmt.branches {
                        if block_contains_line(&branch.body, target_line) {
                            self.accumulate_scope_from_stmts(&branch.body, target_line, scope);
                            return;
                        }
                    }
                    if let Some(body) = &if_stmt.else_body {
                        if block_contains_line(body, target_line) {
                            self.accumulate_scope_from_stmts(body, target_line, scope);
                            return;
                        }
                    }
                }
                Stmt::Match(match_stmt) => {
                    let scrutinee_type = self.infer_expr_type(&match_stmt.scrutinee, scope);
                    for arm in &match_stmt.arms {
                        if block_contains_line(&arm.body, target_line) {
                            self.bind_match_arm_scope(arm, scrutinee_type.as_ref(), scope);
                            self.accumulate_scope_from_stmts(&arm.body, target_line, scope);
                            return;
                        }
                    }
                }
                Stmt::For(for_stmt) => {
                    if block_contains_line(&for_stmt.body, target_line) {
                        let binding_ty = self
                            .infer_iterable_binding_type(&for_stmt.iterable, scope)
                            .unwrap_or(Type::Unit);
                        self.insert_scope_target(
                            &for_stmt.target,
                            &binding_ty,
                            for_stmt.span.line,
                            "local",
                            scope,
                        );
                        self.accumulate_scope_from_stmts(&for_stmt.body, target_line, scope);
                        return;
                    }
                }
                Stmt::With(with_stmt) => {
                    if block_contains_line(&with_stmt.body, target_line) {
                        let (binding_ty, kind) = self.with_item_binding(with_stmt, scope);
                        let definition = self.with_binding_range(with_stmt);
                        let hover = format_value_hover(kind, &with_stmt.binding, &binding_ty);
                        scope.insert(
                            with_stmt.binding.clone(),
                            BindingInfo {
                                ty: binding_ty,
                                trait_bounds: Vec::new(),
                                definition,
                                hover,
                            },
                        );
                        self.accumulate_scope_from_stmts(&with_stmt.body, target_line, scope);
                        return;
                    }
                }
                Stmt::While(while_stmt) => {
                    if block_contains_line(&while_stmt.body, target_line) {
                        self.accumulate_scope_from_stmts(&while_stmt.body, target_line, scope);
                        return;
                    }
                }
                Stmt::Pass(_)
                | Stmt::Assert(_)
                | Stmt::Return(_)
                | Stmt::Break(_)
                | Stmt::Continue(_)
                | Stmt::Expr(_) => {}
            }
        }
    }

    fn bind_assignment(&self, assign: &AssignStmt, scope: &mut BTreeMap<String, BindingInfo>) {
        let AssignTarget::Name(name) = &assign.target else {
            return;
        };
        if scope.contains_key(name) {
            return;
        }
        let inferred_ty = self.infer_expr_type(&assign.value, scope);
        let binding_ty = match inferred_ty {
            Some(ty @ Type::Closure { .. }) => ty,
            inferred_ty => assign
                .annotation
                .as_ref()
                .map(|ty| self.lower_analysis_type_ref(ty))
                .or(inferred_ty)
                .unwrap_or(Type::Unit),
        };
        let definition = self
            .find_identifier_range(assign.span.line, name)
            .unwrap_or_else(|| range_from_span(assign.span, name.len()));
        scope.insert(
            name.clone(),
            BindingInfo {
                ty: binding_ty.clone(),
                trait_bounds: Vec::new(),
                definition: definition.clone(),
                hover: format_value_hover("binding", name, &binding_ty),
            },
        );
    }

    fn top_level_completions(&self) -> Vec<AnalysisCompletion> {
        let mut completions = Vec::new();
        for keyword in KEYWORDS {
            completions.push(AnalysisCompletion {
                name: keyword.to_string(),
                kind: "keyword".to_string(),
                detail: "Aura keyword".to_string(),
                documentation: None,
            });
        }
        for (visible_name, class_info) in &self.program.classes {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "class".to_string(),
                detail: format_class_detail(class_info),
                documentation: doc_summary(class_info.decl.doc.as_ref()),
            });
        }
        for (visible_name, enum_info) in &self.program.enums {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "enum".to_string(),
                detail: "Aura enum".to_string(),
                documentation: doc_summary(enum_info.decl.doc.as_ref()),
            });
        }
        for (visible_name, trait_info) in &self.program.traits {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "trait".to_string(),
                detail: "Aura trait".to_string(),
                documentation: doc_summary(trait_info.decl.doc.as_ref()),
            });
        }
        for (visible_name, alias) in &self.program.aliases {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "type".to_string(),
                detail: format_alias_detail(alias),
                documentation: None,
            });
        }
        for builtin_enum in BUILTIN_ENUM_COMPLETIONS {
            completions.push(AnalysisCompletion {
                name: builtin_enum.name.to_string(),
                kind: "enum".to_string(),
                detail: builtin_enum.detail.to_string(),
                documentation: None,
            });
        }
        completions.push(AnalysisCompletion {
            name: "Array".to_string(),
            kind: "class".to_string(),
            detail: "Array[T] numeric multidimensional array".to_string(),
            documentation: None,
        });
        for (name, detail) in [
            ("fixed", "fixed[T, N] inline array"),
            ("ptr", "ptr[T] raw pointer"),
        ] {
            completions.push(AnalysisCompletion {
                name: name.into(),
                kind: "type".into(),
                detail: detail.into(),
                documentation: None,
            });
        }
        for (visible_name, function_info) in &self.program.functions {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "function".to_string(),
                detail: format_function_detail(&function_info.decl),
                documentation: doc_summary(function_info.decl.doc.as_ref()),
            });
        }
        for (visible_name, constant) in &self.program.constants {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: storage_symbol_kind(&constant.decl).into(),
                detail: constant.ty.to_string(),
                documentation: None,
            });
        }
        for (visible_name, function_info) in &self.program.extern_functions {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "function".to_string(),
                detail: format_extern_function_detail(&function_info.decl),
                documentation: None,
            });
        }
        for (visible_name, handle_info) in &self.program.opaque_handles {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "class".to_string(),
                detail: format_extern_opaque_detail(&handle_info.decl),
                documentation: None,
            });
        }
        for builtin in ALL_BUILTIN_FUNCTIONS {
            completions.push(AnalysisCompletion {
                name: builtin.name().to_string(),
                kind: "function".to_string(),
                detail: builtin.detail().to_string(),
                documentation: None,
            });
        }
        for (visible_name, namespace) in &self.program.imported_modules {
            completions.push(AnalysisCompletion {
                name: visible_name.clone(),
                kind: "module".to_string(),
                detail: format!("module {}", namespace.path),
                documentation: doc_summary(self.module_doc(&namespace.path).as_ref()),
            });
        }
        completions
    }

    fn member_completions(&self, receiver_type: &Type) -> Vec<AnalysisCompletion> {
        let mut completions = Vec::new();
        if let Type::Module(path) = receiver_type {
            if let Some(namespace) = self.module_namespace(path) {
                if systems_data::builtin_mem(namespace) {
                    completions.extend(systems_data::mem_completions());
                }
                if namespace.path == recover::MODULE {
                    completions.push(AnalysisCompletion {
                        name: recover::RECOVER.into(),
                        kind: "function".into(),
                        detail: recover::SIGNATURE.into(),
                        documentation: Some(recover::SUMMARY.into()),
                    });
                    completions.push(AnalysisCompletion {
                        name: recover::BUDGET.into(),
                        kind: "function".into(),
                        detail: recover::BUDGET_SIGNATURE.into(),
                        documentation: Some(recover::BUDGET_SUMMARY.into()),
                    });
                }
                if namespace.path == sandbox::MODULE {
                    completions.push(AnalysisCompletion {
                        name: sandbox::RUN.into(),
                        kind: "function".into(),
                        detail: sandbox::SIGNATURE.into(),
                        documentation: Some(sandbox::SUMMARY.into()),
                    });
                }
                for child in namespace.modules.values() {
                    completions.push(AnalysisCompletion {
                        name: child.name.clone(),
                        kind: "module".to_string(),
                        detail: format!("module {}", child.path),
                        documentation: doc_summary(self.module_doc(&child.path).as_ref()),
                    });
                }
                for function in namespace.functions.values() {
                    // The host half of a builtin module is not public API.
                    if function.decl.name.starts_with("__aura_") {
                        continue;
                    }
                    completions.push(AnalysisCompletion {
                        name: function.decl.name.clone(),
                        kind: "function".to_string(),
                        detail: format_function_detail(&function.decl),
                        documentation: doc_summary(function.decl.doc.as_ref()),
                    });
                }
                for constant in namespace.constants.values() {
                    completions.push(AnalysisCompletion {
                        name: constant.decl.name.clone(),
                        kind: storage_symbol_kind(&constant.decl).into(),
                        detail: constant.ty.to_string(),
                        documentation: None,
                    });
                }
                for function in namespace.extern_functions.values() {
                    completions.push(AnalysisCompletion {
                        name: function.decl.name.clone(),
                        kind: "function".to_string(),
                        detail: format_extern_function_detail(&function.decl),
                        documentation: None,
                    });
                }
                for handle in namespace.opaque_handles.values() {
                    completions.push(AnalysisCompletion {
                        name: handle.decl.name.clone(),
                        kind: "class".to_string(),
                        detail: format_extern_opaque_detail(&handle.decl),
                        documentation: None,
                    });
                }
                for class_info in namespace.classes.values() {
                    completions.push(AnalysisCompletion {
                        name: class_info.decl.name.clone(),
                        kind: "class".to_string(),
                        detail: format_class_detail(class_info),
                        documentation: doc_summary(class_info.decl.doc.as_ref()),
                    });
                }
                for enum_info in namespace.enums.values() {
                    completions.push(AnalysisCompletion {
                        name: enum_info.decl.name.clone(),
                        kind: "enum".to_string(),
                        detail: "Aura enum".to_string(),
                        documentation: doc_summary(enum_info.decl.doc.as_ref()),
                    });
                }
                for trait_info in namespace.traits.values() {
                    completions.push(AnalysisCompletion {
                        name: trait_info.decl.name.clone(),
                        kind: "trait".to_string(),
                        detail: "Aura trait".to_string(),
                        documentation: doc_summary(trait_info.decl.doc.as_ref()),
                    });
                }
            }
            return completions;
        }
        // A trait object offers the methods of its trait and its
        // supertraits that one call can serve.
        if receiver_type.is_trait_object() {
            let bounds = self.trait_object_bounds(receiver_type);
            let mut completions = self.trait_bound_member_completions(&bounds);
            completions.retain(|completion| {
                !bounds.iter().any(|bound| {
                    self.trait_info_named(&bound.trait_name)
                        .and_then(|info| info.methods.get(&completion.name))
                        .is_some_and(|method| crate::sema::dyn_call_obstacle(method).is_some())
                })
            });
            return completions;
        }
        let base_name = base_type_name(receiver_type);

        if let Some(class_info) = self.class_info_for_type_name(base_name) {
            // A private member of a class from another module cannot be
            // named here, so it is not offered.
            let outside =
                !class_info.is_builtin && class_info.module_name != self.program.module_name;
            for (name, field) in &class_info.fields {
                if outside && !field.public {
                    continue;
                }
                completions.push(AnalysisCompletion {
                    name: name.clone(),
                    kind: "field".to_string(),
                    detail: field.ty.to_string(),
                    documentation: doc_summary(field_doc(class_info, name)),
                });
            }
            for (name, method) in &class_info.methods {
                // `__init__` runs only through a class call; the invariant check is hidden.
                if name == crate::sema::INITIALIZER_NAME
                    || name == crate::ast::CLASS_INVARIANT_METHOD
                    || (class_info.decl.c_union.is_some() && name.starts_with("__write_"))
                    || name == "__drop__"
                    || name.ends_with(crate::ast::PROPERTY_SETTER_SUFFIX)
                    || is_decorator_generated(name)
                {
                    continue;
                }
                if outside && !method.decl.public {
                    continue;
                }
                completions.push(member_completion(name, &method.decl));
            }
        }

        for trait_impl in self.trait_impls_in_scope() {
            if self
                .trait_impl_substitutions(trait_impl, receiver_type)
                .is_some()
            {
                for (name, method) in &trait_impl.methods {
                    if completions.iter().any(|existing| existing.name == *name) {
                        continue;
                    }
                    completions.push(AnalysisCompletion {
                        name: name.clone(),
                        kind: "method".to_string(),
                        detail: format_function_detail(&method.decl),
                        documentation: doc_summary(
                            self.implementation_method_doc(trait_impl, &method.decl),
                        ),
                    });
                }
            }
        }

        if let Some(enum_info) = self.resolve_named_enum_info(base_name) {
            let enum_name = self.canonical_enum_identity(base_name, enum_info);
            for (name, variant) in &enum_info.variants {
                completions.push(AnalysisCompletion {
                    name: name.clone(),
                    kind: "variant".to_string(),
                    detail: if variant.payloads.is_empty() {
                        format!("{} -> {}", name, enum_name)
                    } else {
                        format!(
                            "{}({}) -> {}",
                            name,
                            variant
                                .payloads
                                .iter()
                                .map(format_enum_variant_payload)
                                .collect::<Vec<_>>()
                                .join(", "),
                            enum_name
                        )
                    },
                    documentation: None,
                });
            }
        }

        for builtin in builtin_enum_variant_completions(base_name) {
            completions.push(builtin);
        }
        for builtin in builtin_member_completions(receiver_type) {
            completions.push(builtin);
        }
        completions
    }

    fn trait_impls_in_scope(&self) -> impl Iterator<Item = &crate::sema::TraitImplInfo> + '_ {
        self.program.trait_impls.iter().chain(
            self.program
                .module_registry
                .values()
                .flat_map(|namespace| namespace.trait_impls.iter()),
        )
    }

    /// Fills in an impl's hidden `S.Iter` (from a bound `S: IntoIterator[T]`)
    /// from the implementation of the bound's trait for the type `S` matched.
    fn infer_hidden_impl_type_args(
        &self,
        trait_impl: &crate::sema::TraitImplInfo,
        substitutions: &mut std::collections::HashMap<String, Type>,
    ) {
        let hidden = trait_impl
            .type_params
            .iter()
            .filter(|name| name.contains('.') && !substitutions.contains_key(*name))
            .cloned()
            .collect::<BTreeSet<_>>();
        if hidden.is_empty() {
            return;
        }
        for (param, bounds) in &trait_impl.type_param_bounds {
            let Some(actual) = substitutions.get(param).cloned() else {
                continue;
            };
            for bound in bounds {
                let open = bound
                    .trait_args
                    .iter()
                    .any(|arg| matches!(arg, Type::TypeParam(name) if hidden.contains(name)));
                if !open {
                    continue;
                }
                let matched = self
                    .trait_impls_in_scope()
                    .filter(|candidate| {
                        candidate.trait_name == bound.trait_name
                            && candidate.trait_args.len() == bound.trait_args.len()
                    })
                    .find_map(|candidate| {
                        let inner = self.trait_impl_substitutions(candidate, &actual)?;
                        let mut trial = substitutions.clone();
                        substitute_trait_bound(bound, substitutions)
                            .trait_args
                            .iter()
                            .zip(&candidate.trait_args)
                            .all(|(pattern, implemented)| {
                                crate::sema::type_pattern_matches(
                                    pattern,
                                    &crate::sema::substitute_type(implemented, &inner),
                                    &hidden,
                                    &mut trial,
                                )
                            })
                            .then_some(trial)
                    });
                if let Some(trial) = matched {
                    *substitutions = trial;
                }
            }
        }
    }

    fn trait_impl_substitutions(
        &self,
        trait_impl: &crate::sema::TraitImplInfo,
        actual: &Type,
    ) -> Option<std::collections::HashMap<String, Type>> {
        let type_params = trait_impl
            .type_params
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut substitutions = std::collections::HashMap::new();
        if !crate::sema::type_pattern_matches(
            &trait_impl.for_type,
            actual,
            &type_params,
            &mut substitutions,
        ) {
            return None;
        }
        self.infer_hidden_impl_type_args(trait_impl, &mut substitutions);
        for (type_param, bounds) in &trait_impl.type_param_bounds {
            if is_hidden_assoc_param(type_param) {
                // The implementation that fixed it already proved its bounds.
                continue;
            }
            let actual_ty = substitutions.get(type_param)?;
            for bound in bounds {
                let resolved_bound = substitute_trait_bound(bound, &substitutions);
                if !self.type_implements_trait_bound(actual_ty, &resolved_bound) {
                    return None;
                }
            }
        }
        Some(substitutions)
    }

    fn trait_impl_substitutions_for_bound(
        &self,
        trait_impl: &crate::sema::TraitImplInfo,
        actual: &Type,
        bound: &TraitBound,
    ) -> Option<std::collections::HashMap<String, Type>> {
        if trait_impl.trait_name != bound.trait_name
            || trait_impl.trait_args.len() != bound.trait_args.len()
        {
            return None;
        }
        let type_params = trait_impl
            .type_params
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        let mut substitutions = std::collections::HashMap::new();
        if !crate::sema::type_pattern_matches(
            &trait_impl.for_type,
            actual,
            &type_params,
            &mut substitutions,
        ) {
            return None;
        }
        for (pattern, actual_arg) in trait_impl.trait_args.iter().zip(&bound.trait_args) {
            if !crate::sema::type_pattern_matches(
                pattern,
                actual_arg,
                &type_params,
                &mut substitutions,
            ) {
                return None;
            }
        }
        self.infer_hidden_impl_type_args(trait_impl, &mut substitutions);
        for (type_param, bounds) in &trait_impl.type_param_bounds {
            if is_hidden_assoc_param(type_param) {
                // The implementation that fixed it already proved its bounds.
                continue;
            }
            let actual_ty = substitutions.get(type_param)?;
            for impl_bound in bounds {
                let resolved_bound = substitute_trait_bound(impl_bound, &substitutions);
                if !self.type_implements_trait_bound(actual_ty, &resolved_bound) {
                    return None;
                }
            }
        }
        Some(substitutions)
    }

    fn type_implements_trait_bound(&self, ty: &Type, bound: &TraitBound) -> bool {
        self.trait_impls_in_scope().any(|trait_impl| {
            self.trait_impl_substitutions_for_bound(trait_impl, ty, bound)
                .or_else(|| {
                    if bound.trait_args.is_empty() && trait_impl.trait_name == bound.trait_name {
                        self.trait_impl_substitutions(trait_impl, ty)
                    } else {
                        None
                    }
                })
                .is_some()
        })
    }

    fn trait_method_for_receiver(
        &self,
        receiver_type: &Type,
        field: &str,
    ) -> Option<(
        &crate::sema::TraitImplInfo,
        &crate::sema::TraitImplMethodInfo,
        std::collections::HashMap<String, Type>,
    )> {
        self.trait_impls_in_scope()
            .filter_map(|trait_impl| {
                self.trait_impl_substitutions(trait_impl, receiver_type)
                    .map(|substitutions| (trait_impl, substitutions))
            })
            .find_map(|(trait_impl, substitutions)| {
                trait_impl
                    .methods
                    .get(field)
                    .map(|method| (trait_impl, method, substitutions))
            })
    }

    fn module_namespace(&self, path: &str) -> Option<&crate::sema::ModuleNamespace> {
        if let Some(namespace) = self.program.module_registry.get(path) {
            return Some(namespace);
        }
        let mut segments = path.split('.');
        let first = segments.next()?;
        let mut namespace = self.program.imported_modules.get(first)?;
        for segment in segments {
            namespace = namespace.modules.get(segment)?;
        }
        Some(namespace)
    }

    fn class_info_for_type_name(&self, name: &str) -> Option<&ClassInfo> {
        self.program.classes.get(name).or_else(|| {
            let (module_path, item_name) = name.rsplit_once('.')?;
            self.program
                .module_registry
                .get(module_path)
                .or_else(|| self.module_namespace(module_path))
                .and_then(|namespace| {
                    namespace
                        .classes
                        .get(item_name)
                        .or_else(|| namespace.all_classes.get(item_name))
                })
        })
    }

    fn current_source_path(&self) -> Option<String> {
        self.program.source_path.clone()
    }

    fn module_source_path(&self, module_name: &str) -> Option<String> {
        if self.program.module_name == module_name {
            return self.current_source_path();
        }
        self.program
            .module_registry
            .get(module_name)
            .and_then(|namespace| namespace.source_path.clone())
    }

    fn definition_range(&self, module_name: &str, span: Span, name: &str) -> AnalysisRange {
        let file_path = self.module_source_path(module_name);
        let line = span.line.saturating_sub(1);
        if module_name == self.program.module_name {
            let text = self.source_lines.get(line).copied();
            return declared_name_range(text, span, name, file_path);
        }
        let Some(path) = file_path.clone() else {
            // A builtin module has no file. The Aura-source part of one, such
            // as `json.encode`, carries spans into a source the editor cannot
            // open, so it points at the same place a host builtin does.
            return range_from_span_with_path(Span::new(1, 1), name.len(), file_path);
        };
        let mut sources = self.module_sources.borrow_mut();
        let lines = sources.entry(path).or_insert_with_key(|path| {
            crate::read_source_file(Path::new(path))
                .map(|source| source.lines().map(str::to_owned).collect())
                .unwrap_or_default()
        });
        let text = lines.get(line).map(String::as_str);
        declared_name_range(text, span, name, file_path)
    }

    fn function_definition(&self, function: &FunctionInfo) -> AnalysisRange {
        self.definition_range(
            &function.module_name,
            function.decl.span,
            &function.decl.name,
        )
    }

    fn constant_definition(&self, constant: &crate::sema::ConstantInfo) -> AnalysisRange {
        self.definition_range(
            &constant.module_name,
            constant.decl.span,
            &constant.decl.name,
        )
    }

    fn extern_function_definition(&self, function: &ExternFunctionInfo) -> AnalysisRange {
        self.definition_range(
            &function.module_name,
            function.decl.name_span,
            &function.decl.name,
        )
    }

    fn opaque_handle_definition(&self, handle: &OpaqueHandleInfo) -> AnalysisRange {
        self.definition_range(
            &handle.module_name,
            handle.decl.name_span,
            &handle.decl.name,
        )
    }

    fn class_definition(&self, class_info: &ClassInfo) -> AnalysisRange {
        self.definition_range(
            &class_info.module_name,
            class_info.decl.span,
            &class_info.decl.name,
        )
    }

    fn enum_definition(&self, enum_info: &EnumInfo) -> AnalysisRange {
        self.definition_range(
            &enum_info.module_name,
            enum_info.decl.span,
            &enum_info.decl.name,
        )
    }

    fn alias_definition(&self, alias: &AliasInfo) -> AnalysisRange {
        self.definition_range(&alias.module_name, alias.decl.span, &alias.decl.name)
    }

    /// An implementation method's docstring, falling back to the trait
    /// method's docstring when the implementation has no visible text.
    fn implementation_method_doc<'b>(
        &'b self,
        trait_impl: &'b crate::sema::TraitImplInfo,
        method: &'b FunctionDecl,
    ) -> Option<&'b DocString> {
        if method
            .doc
            .as_ref()
            .is_some_and(|doc| presentation_docstring(&doc.text).is_some())
        {
            return method.doc.as_ref();
        }
        let local = trait_impl
            .trait_name
            .rsplit('.')
            .next()
            .unwrap_or(&trait_impl.trait_name);
        self.program
            .traits
            .get(&trait_impl.trait_name)
            .or_else(|| {
                self.module_namespace(&trait_impl.module_name)
                    .and_then(|namespace| namespace.all_traits.get(local))
            })
            .and_then(|trait_info| trait_info.methods.get(&method.name))
            .and_then(|trait_method| trait_method.decl.doc.as_ref())
    }

    /// The docstring of the module at `path`, read from its source file.
    fn module_doc(&self, path: &str) -> Option<DocString> {
        let source_path = self.module_namespace(path)?.source_path.clone()?;
        if let Some(cached) = self.module_docs.borrow().get(&source_path) {
            return cached.clone();
        }
        let doc = crate::read_source_file(Path::new(&source_path))
            .ok()
            .and_then(|source| parser::parse_all_syntax(&source).ok())
            .and_then(|module| module.doc);
        self.module_docs
            .borrow_mut()
            .insert(source_path, doc.clone());
        doc
    }

    fn module_hover(&self, signature: String, path: &str) -> String {
        with_doc(signature, self.module_doc(path).as_ref())
    }

    fn trait_definition(&self, trait_info: &crate::sema::TraitInfo) -> AnalysisRange {
        self.definition_range(
            &trait_info.module_name,
            trait_info.decl.span,
            &trait_info.decl.name,
        )
    }

    fn find_imported_module_range(&self, target_path: &str) -> Option<AnalysisRange> {
        if let Some(namespace) = self.module_namespace(target_path) {
            if let Some(file_path) = &namespace.source_path {
                return Some(AnalysisRange {
                    file_path: Some(file_path.clone()),
                    line: 0,
                    start_character: 0,
                    end_character: 0,
                });
            }
        }
        let target_segments = target_path.split('.').collect::<Vec<_>>();
        for import in &self.program.module.imports {
            let ImportKind::Module { path, .. } = &import.kind else {
                continue;
            };
            if path.len() < target_segments.len() {
                continue;
            }
            if !path
                .iter()
                .take(target_segments.len())
                .map(String::as_str)
                .eq(target_segments.iter().copied())
            {
                continue;
            }
            let line_index = import.span.line.checked_sub(1)?;
            let line = *self.source_lines.get(line_index)?;
            let token = target_segments.join(".");
            if let Some((start, end)) = line.find(&token).map(|start| (start, start + token.len()))
            {
                return Some(AnalysisRange {
                    file_path: self.current_source_path(),
                    line: line_index,
                    start_character: start,
                    end_character: end,
                });
            }
        }
        None
    }

    fn resolve_named_enum_info(&self, name: &str) -> Option<&EnumInfo> {
        if let Some((module_path, item_name)) = name.rsplit_once('.') {
            return self
                .program
                .module_registry
                .get(module_path)
                .or_else(|| self.module_namespace(module_path))
                .and_then(|namespace| {
                    namespace
                        .enums
                        .get(item_name)
                        .or_else(|| namespace.all_enums.get(item_name))
                });
        }
        self.program.enums.get(name)
    }

    fn canonical_enum_identity(&self, surface_name: &str, enum_info: &EnumInfo) -> String {
        self.program
            .canonical_type_names
            .get(surface_name)
            .cloned()
            .unwrap_or_else(|| {
                if surface_name.contains('.') || enum_info.module_name == self.program.module_name {
                    surface_name.to_string()
                } else {
                    format!("{}.{}", enum_info.module_name, enum_info.decl.name)
                }
            })
    }

    fn resolve_match_variant_enum(&self, enum_name: &str) -> Option<ResolvedSymbol> {
        match enum_name {
            "Lookup" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "Lookup[T]",
                    "Lookup outcomes with `Found(T)` and `Missing`.",
                ),
                definition: None,
            }),
            "Poll" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "Poll[T]",
                    "Poll outcomes with `Ready(T)` and `Unavailable`.",
                ),
                definition: None,
            }),
            "Result" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "Result[T, E]",
                    "Success-or-error values with `Ok(T)` and `Err(E)`.",
                ),
                definition: None,
            }),
            "SendError" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "SendError[T]",
                    "Queue send failures that preserve the unsent value.",
                ),
                definition: None,
            }),
            _ => self
                .resolve_named_enum_info(enum_name)
                .map(|enum_info| ResolvedSymbol {
                    hover: format_enum_hover_named(
                        &self.canonical_enum_identity(enum_name, enum_info),
                        enum_info.decl.doc.as_ref(),
                    ),
                    definition: Some(self.enum_definition(enum_info)),
                }),
        }
    }

    fn resolve_match_variant(
        &self,
        scrutinee_type: Option<&Type>,
        variant: &VariantPattern,
    ) -> Option<ResolvedSymbol> {
        if let Some(ty) = scrutinee_type {
            if let Some(resolved) = match (base_type_name(ty), variant.variant_name.as_str()) {
                ("Lookup", "Found") => Some(ResolvedSymbol {
                    hover: format_variant_hover("Lookup", "Found", ty.type_arguments().first()),
                    definition: None,
                }),
                ("Lookup", "Missing") => Some(ResolvedSymbol {
                    hover: format_variant_hover("Lookup", "Missing", None),
                    definition: None,
                }),
                ("Poll", "Ready") => Some(ResolvedSymbol {
                    hover: format_variant_hover("Poll", "Ready", ty.type_arguments().first()),
                    definition: None,
                }),
                ("Poll", "Unavailable") => Some(ResolvedSymbol {
                    hover: format_variant_hover("Poll", "Unavailable", None),
                    definition: None,
                }),
                ("Result", "Ok") => Some(ResolvedSymbol {
                    hover: format_variant_hover("Result", "Ok", ty.type_arguments().first()),
                    definition: None,
                }),
                ("Result", "Err") => Some(ResolvedSymbol {
                    hover: format_variant_hover("Result", "Err", ty.type_arguments().get(1)),
                    definition: None,
                }),
                ("SendError", "Closed" | "Cancelled") => Some(ResolvedSymbol {
                    hover: format_variant_hover(
                        "SendError",
                        variant.variant_name.as_str(),
                        ty.type_arguments().first(),
                    ),
                    definition: None,
                }),
                _ => None,
            } {
                return Some(resolved);
            }
        }

        let enum_name = variant
            .enum_name
            .as_deref()
            .or_else(|| scrutinee_type.map(base_type_name))?;
        let enum_info = self.resolve_named_enum_info(enum_name)?;
        let canonical_enum_name = self.canonical_enum_identity(enum_name, enum_info);
        let variant_decl = enum_info
            .decl
            .variants
            .iter()
            .find(|decl| decl.name == variant.variant_name)?;
        let variant_info = enum_info.variants.get(&variant.variant_name)?;
        Some(ResolvedSymbol {
            hover: format_variant_hover_payloads(
                &canonical_enum_name,
                &variant.variant_name,
                variant_info
                    .payloads
                    .iter()
                    .map(format_enum_variant_payload),
            ),
            definition: Some(self.definition_range(
                &enum_info.module_name,
                variant_decl.span,
                &variant_decl.name,
            )),
        })
    }

    /// The trait `name` names: one of this module, or `module.Trait` of an
    /// imported one.
    fn trait_info_named(&self, name: &str) -> Option<&crate::sema::TraitInfo> {
        if let Some(info) = self.program.traits.get(name) {
            return Some(info);
        }
        let (module, leaf) = name.rsplit_once('.')?;
        self.module_namespace(module)?.traits.get(leaf)
    }

    /// The bounds a trait object type stands for: its trait, then each
    /// supertrait, once.
    fn trait_object_bounds(&self, ty: &Type) -> Vec<TraitBound> {
        let mut bounds: Vec<TraitBound> = ty.trait_object_bound().into_iter().collect();
        let mut next = 0;
        while let Some(bound) = bounds.get(next).cloned() {
            next += 1;
            let Some(info) = self.trait_info_named(&bound.trait_name) else {
                continue;
            };
            for supertrait in &info.supertraits {
                let mut supertrait = supertrait.clone();
                // A supertrait of an imported trait is named from that
                // trait's module.
                if self.trait_info_named(&supertrait.trait_name).is_none() {
                    supertrait.trait_name =
                        format!("{}.{}", info.module_name, supertrait.trait_name);
                }
                if !bounds
                    .iter()
                    .any(|seen| seen.trait_name == supertrait.trait_name)
                {
                    bounds.push(supertrait);
                }
            }
        }
        bounds
    }

    fn trait_bound_member_completions(&self, bounds: &[TraitBound]) -> Vec<AnalysisCompletion> {
        let mut completions = Vec::new();
        for bound in bounds {
            let Some(trait_info) = self.trait_info_named(&bound.trait_name) else {
                continue;
            };
            for method in trait_info.methods.values() {
                if completions
                    .iter()
                    .any(|existing: &AnalysisCompletion| existing.name == method.decl.name)
                {
                    continue;
                }
                completions.push(AnalysisCompletion {
                    name: method.decl.name.clone(),
                    kind: "method".to_string(),
                    detail: format_function_detail(&method.decl),
                    documentation: doc_summary(method.decl.doc.as_ref()),
                });
            }
        }
        completions
    }

    fn visit_stmts(&mut self, stmts: &[Stmt], scope: &mut BTreeMap<String, BindingInfo>) {
        for stmt in stmts {
            self.visit_stmt(stmt, scope);
        }
    }

    fn visit_stmt(&mut self, stmt: &Stmt, scope: &mut BTreeMap<String, BindingInfo>) {
        match stmt {
            Stmt::Assign(assign) => self.visit_assign(assign, scope),
            Stmt::View(view) => {
                self.visit_expr(&view.source, scope);
                let ty = self
                    .infer_view_source_type(&view.source, scope)
                    .unwrap_or(Type::Unit);
                self.bind_view_value(view, ty, scope);
            }
            Stmt::Return(ret) => {
                if let Some(value) = &ret.value {
                    self.visit_expr(value, scope);
                }
            }
            Stmt::Assert(assert_stmt) => {
                self.visit_expr(&assert_stmt.condition, scope);
                if let Some(message) = &assert_stmt.message {
                    self.visit_expr(message, scope);
                }
                if let Some(hints) = &assert_stmt.by {
                    self.visit_stmts(hints, &mut scope.clone());
                }
            }
            Stmt::If(if_stmt) => {
                for branch in &if_stmt.branches {
                    self.visit_expr(&branch.condition, scope);
                    let mut branch_scope = scope.clone();
                    self.visit_stmts(&branch.body, &mut branch_scope);
                }
                if let Some(body) = &if_stmt.else_body {
                    let mut else_scope = scope.clone();
                    self.visit_stmts(body, &mut else_scope);
                }
            }
            Stmt::Match(match_stmt) => {
                self.visit_expr(&match_stmt.scrutinee, scope);
                let scrutinee_type = self.infer_expr_type(&match_stmt.scrutinee, scope);
                for arm in &match_stmt.arms {
                    let mut arm_scope = scope.clone();
                    self.visit_match_arm_pattern(arm, scrutinee_type.as_ref());
                    self.bind_match_arm(arm, scrutinee_type.as_ref(), &mut arm_scope);
                    if let Some(guard) = &arm.guard {
                        self.visit_expr(guard, &arm_scope);
                    }
                    self.visit_stmts(&arm.body, &mut arm_scope);
                }
            }
            Stmt::For(for_stmt) => {
                self.visit_expr(&for_stmt.iterable, scope);
                let mut body_scope = scope.clone();
                let binding_ty = self
                    .infer_iterable_binding_type(&for_stmt.iterable, scope)
                    .unwrap_or(Type::Unit);
                self.bind_target_value(
                    &for_stmt.target,
                    &binding_ty,
                    for_stmt.span.line,
                    "local",
                    &mut body_scope,
                );
                for clause in &for_stmt.contracts {
                    self.visit_expr(&clause.condition, &body_scope);
                }
                self.visit_stmts(&for_stmt.body, &mut body_scope);
            }
            Stmt::Destructure(destructure) => {
                self.visit_expr(&destructure.value, scope);
                let ty = self
                    .infer_expr_type(&destructure.value, scope)
                    .unwrap_or(Type::Unit);
                self.bind_target_value(
                    &destructure.target,
                    &ty,
                    destructure.span.line,
                    "binding",
                    scope,
                );
            }
            Stmt::With(with_stmt) => {
                self.visit_expr(&with_stmt.value, scope);
                let mut body_scope = scope.clone();
                let (binding_ty, kind) = self.with_item_binding(with_stmt, scope);
                let definition = self.with_binding_range(with_stmt);
                let hover = format_value_hover(kind, &with_stmt.binding, &binding_ty);
                body_scope.insert(
                    with_stmt.binding.clone(),
                    BindingInfo {
                        ty: binding_ty,
                        trait_bounds: Vec::new(),
                        definition: definition.clone(),
                        hover: hover.clone(),
                    },
                );
                self.push_occurrence(definition.clone(), hover, Some(definition));
                self.visit_stmts(&with_stmt.body, &mut body_scope);
            }
            Stmt::While(while_stmt) => {
                self.visit_expr(&while_stmt.condition, scope);
                for clause in &while_stmt.contracts {
                    self.visit_expr(&clause.condition, scope);
                }
                let mut loop_scope = scope.clone();
                self.visit_stmts(&while_stmt.body, &mut loop_scope);
            }
            Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::Expr(expr_stmt) => {
                if let Ok(Some(assembly)) = crate::inline_asm::AsmStatement::parse(&expr_stmt.expr)
                {
                    for (_, operand) in assembly.inputs.into_iter().chain(assembly.outputs) {
                        self.visit_expr(operand, scope);
                    }
                } else {
                    self.visit_expr(&expr_stmt.expr, scope);
                }
            }
        }
    }

    fn visit_assign(&mut self, assign: &AssignStmt, scope: &mut BTreeMap<String, BindingInfo>) {
        if let Some(annotation) = &assign.annotation {
            self.visit_type_reference(annotation);
        }
        self.visit_expr(&assign.value, scope);

        match &assign.target {
            AssignTarget::Name(name) => {
                if let Some(existing) = scope.get(name) {
                    self.push_occurrence(
                        self.find_identifier_range(assign.span.line, name)
                            .unwrap_or_else(|| range_from_span(assign.span, name.len())),
                        existing.hover.clone(),
                        Some(existing.definition.clone()),
                    );
                    return;
                }

                let inferred_ty = self.infer_expr_type(&assign.value, scope);
                // The scope binding carries the expanded annotation so member
                // lookup sees through an alias; the hover keeps the alias the
                // author wrote, exactly as the checker's diagnostics do.
                let annotation_written = assign.annotation.as_ref().map(lower_type_ref);
                let annotation_expanded = assign
                    .annotation
                    .as_ref()
                    .map(|ty| self.lower_analysis_type_ref(ty));
                let (binding_ty, display_ty) = match inferred_ty {
                    Some(ty @ Type::Closure { .. }) => (ty, None),
                    inferred_ty => match (annotation_expanded, annotation_written) {
                        (Some(expanded), Some(written)) => {
                            let display = (written != expanded).then_some(written);
                            (expanded, display)
                        }
                        _ => (inferred_ty.unwrap_or(Type::Unit), None),
                    },
                };
                self.bind_named_value_displayed(
                    name,
                    binding_ty,
                    display_ty,
                    assign.span.line,
                    "binding",
                    scope,
                );
            }
            AssignTarget::Member { object, field } => {
                self.visit_expr(object, scope);
                if let Some(member) = self.resolve_member_expr(object, field, scope) {
                    if let Some(range) = self.find_identifier_range(assign.span.line, field) {
                        self.push_occurrence(range, member.hover, member.definition);
                    }
                }
            }
            AssignTarget::Index { object, index } => {
                self.visit_expr(object, scope);
                self.visit_expr(index, scope);
            }
        }
    }

    fn bind_match_arm(
        &mut self,
        arm: &MatchArm,
        scrutinee_type: Option<&Type>,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        let mut bindings = Vec::new();
        self.collect_match_pattern_bindings(&arm.pattern, scrutinee_type, &mut bindings);
        for (name, ty, line) in bindings {
            self.bind_named_value(&name, ty, line, "local", scope);
        }
    }

    fn bind_match_arm_scope(
        &self,
        arm: &MatchArm,
        scrutinee_type: Option<&Type>,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        let mut bindings = Vec::new();
        self.collect_match_pattern_bindings(&arm.pattern, scrutinee_type, &mut bindings);
        for (name, ty, line) in bindings {
            self.insert_scope_binding(&name, ty, line, "local", scope);
        }
    }

    fn collect_match_pattern_bindings(
        &self,
        pattern: &Pattern,
        expected_type: Option<&Type>,
        bindings: &mut Vec<(String, Type, usize)>,
    ) {
        match pattern {
            Pattern::Type(pattern) => bindings.push((
                pattern.binding.name.clone(),
                self.lower_analysis_type_ref(&pattern.ty),
                pattern.binding.span.line,
            )),
            Pattern::Or(pattern) => {
                // Every alternative has the same checked binding set. Record
                // the first once so completion/hover expose one logical arm
                // scope rather than duplicate definitions.
                if let Some(alternative) = pattern.alternatives.first() {
                    self.collect_match_pattern_bindings(alternative, expected_type, bindings);
                }
            }
            Pattern::Binding(binding) => bindings.push((
                binding.name.clone(),
                expected_type.cloned().unwrap_or(Type::Unit),
                binding.span.line,
            )),
            Pattern::Tuple(tuple) => {
                for (element, element_ty) in
                    tuple_pattern_element_types(&tuple.elements, expected_type)
                {
                    self.collect_match_pattern_bindings(element, element_ty.as_ref(), bindings);
                }
            }
            Pattern::Sequence(sequence) => {
                let element_ty = match expected_type {
                    Some(Type::Named(name, args)) if name == "list" && args.len() == 1 => {
                        Some(&args[0])
                    }
                    _ => None,
                };
                for element in &sequence.elements {
                    match element {
                        Pattern::Rest(_) => {
                            self.collect_match_pattern_bindings(element, expected_type, bindings)
                        }
                        element => {
                            self.collect_match_pattern_bindings(element, element_ty, bindings)
                        }
                    }
                }
            }
            Pattern::Rest(rest) => {
                if let Some(name) = &rest.name {
                    bindings.push((
                        name.clone(),
                        expected_type.cloned().unwrap_or(Type::Unit),
                        rest.span.line,
                    ));
                }
            }
            Pattern::Class(class) => {
                let member = self.class_pattern_member(class, expected_type);
                for field in &class.fields {
                    let field_ty = member
                        .as_ref()
                        .and_then(|member| self.resolve_member_type(member, &field.name))
                        .and_then(|resolved| resolved.ty);
                    self.collect_match_pattern_bindings(
                        &field.pattern,
                        field_ty.as_ref(),
                        bindings,
                    );
                }
            }
            Pattern::Variant(variant) => {
                let payload_types = self.match_binding_types(
                    expected_type,
                    variant.enum_name.as_deref(),
                    &variant.variant_name,
                );
                for (index, subpattern) in variant.subpatterns.iter().enumerate() {
                    self.collect_match_pattern_bindings(
                        subpattern,
                        payload_types.get(index),
                        bindings,
                    );
                }
            }
            Pattern::Literal(_) | Pattern::Wildcard(_) => {}
        }
    }

    /// The class type a class pattern tests: the scrutinee itself, or the
    /// union member that names the same class.
    fn class_pattern_member(
        &self,
        class: &crate::ast::ClassPattern,
        expected_type: Option<&Type>,
    ) -> Option<Type> {
        let class_info = self.class_info_for_type_name(&class.class_name)?;
        let identity = (&class_info.module_name, &class_info.decl.name);
        let same_class = |ty: &Type| {
            self.class_info_for_type_name(base_type_name(ty))
                .is_some_and(|info| (&info.module_name, &info.decl.name) == identity)
        };
        match expected_type {
            Some(Type::Union(union)) => union.members.iter().find(|ty| same_class(ty)).cloned(),
            ty => ty.filter(|ty| same_class(ty)).cloned(),
        }
    }

    fn visit_match_arm_pattern(&mut self, arm: &MatchArm, scrutinee_type: Option<&Type>) {
        self.visit_match_pattern_occurrences(&arm.pattern, scrutinee_type);
    }

    fn visit_match_pattern_occurrences(&mut self, pattern: &Pattern, expected_type: Option<&Type>) {
        match pattern {
            Pattern::Type(pattern) => self.visit_type_reference(&pattern.ty),
            Pattern::Or(pattern) => {
                for alternative in &pattern.alternatives {
                    self.visit_match_pattern_occurrences(alternative, expected_type);
                }
            }
            Pattern::Tuple(tuple) => {
                for (element, element_ty) in
                    tuple_pattern_element_types(&tuple.elements, expected_type)
                {
                    self.visit_match_pattern_occurrences(element, element_ty.as_ref());
                }
            }
            Pattern::Sequence(sequence) => {
                let element_ty = match expected_type {
                    Some(Type::Named(name, args)) if name == "list" && args.len() == 1 => {
                        Some(args[0].clone())
                    }
                    _ => None,
                };
                for element in &sequence.elements {
                    self.visit_match_pattern_occurrences(element, element_ty.as_ref());
                }
            }
            Pattern::Class(class) => {
                if let Some(class_info) = self.class_info_for_type_name(&class.class_name) {
                    let hover = format_class_hover(class_info);
                    let definition = self.class_definition(class_info);
                    let range = range_from_span_with_path(
                        class.span,
                        class.class_name.len(),
                        self.current_source_path(),
                    );
                    self.push_occurrence(range, hover, Some(definition));
                }
                let member = self.class_pattern_member(class, expected_type);
                for field in &class.fields {
                    let resolved = member
                        .as_ref()
                        .and_then(|member| self.resolve_member_type(member, &field.name));
                    let field_ty = resolved.as_ref().and_then(|resolved| resolved.ty.clone());
                    if let Some(resolved) = resolved {
                        let range = range_from_span_with_path(
                            field.name_span,
                            field.name.len(),
                            self.current_source_path(),
                        );
                        self.push_occurrence(range, resolved.hover, resolved.definition);
                    }
                    self.visit_match_pattern_occurrences(&field.pattern, field_ty.as_ref());
                }
            }
            Pattern::Variant(variant) => {
                if let Some(resolved) = self.resolve_match_variant(expected_type, variant) {
                    if let Some(range) = self.find_match_variant_range(variant.span.line, variant) {
                        self.push_occurrence(range, resolved.hover, resolved.definition);
                    }
                }
                if let Some(enum_name) = &variant.enum_name {
                    if let Some(resolved_enum) = self.resolve_match_variant_enum(enum_name) {
                        if let Some(range) =
                            self.find_match_enum_range(variant.span.line, enum_name)
                        {
                            self.push_occurrence(
                                range,
                                resolved_enum.hover,
                                resolved_enum.definition,
                            );
                        }
                    }
                }
                let payload_types = self.match_binding_types(
                    expected_type,
                    variant.enum_name.as_deref(),
                    &variant.variant_name,
                );
                for (index, subpattern) in variant.subpatterns.iter().enumerate() {
                    self.visit_match_pattern_occurrences(subpattern, payload_types.get(index));
                }
            }
            Pattern::Binding(_) | Pattern::Literal(_) | Pattern::Wildcard(_) | Pattern::Rest(_) => {
            }
        }
    }

    fn bind_named_value(
        &mut self,
        name: &str,
        ty: Type,
        line: usize,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        self.bind_named_value_displayed(name, ty, None, line, kind, scope);
    }

    /// Binds a value whose hover shows `display_ty` (the type as written, for
    /// example an alias name) while the scope entry carries `ty` (its
    /// expansion) for member and call resolution.
    fn bind_named_value_displayed(
        &mut self,
        name: &str,
        ty: Type,
        display_ty: Option<Type>,
        line: usize,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        let definition = self
            .find_identifier_range(line, name)
            .unwrap_or(AnalysisRange {
                file_path: self.current_source_path(),
                line: line.saturating_sub(1),
                start_character: 0,
                end_character: name.len(),
            });
        let hover = format_value_hover(kind, name, display_ty.as_ref().unwrap_or(&ty));
        scope.insert(
            name.to_string(),
            BindingInfo {
                ty,
                trait_bounds: Vec::new(),
                definition: definition.clone(),
                hover: hover.clone(),
            },
        );
        if !is_generated_binding(name) {
            self.push_occurrence(definition.clone(), hover, Some(definition));
        }
    }

    /// The type and hover kind of a `with` item's name. A manager whose
    /// `__enter__` returns a view binds that view; any other item binds the
    /// manager itself.
    fn with_item_binding(
        &self,
        with_stmt: &WithStmt,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> (Type, &'static str) {
        let manager_ty = self
            .infer_expr_type(&with_stmt.value, scope)
            .unwrap_or(Type::Unit);
        let class_info = self.class_info_for_type_name(base_type_name(&manager_ty));
        match crate::sema::classify_manager(&manager_ty, class_info).map(|shape| shape.entry) {
            Ok(crate::sema::ManagerEntry::Lock { payload }) => return (payload, "mutable view"),
            Ok(crate::sema::ManagerEntry::View { mutable }) => {
                if let Some(view_ty) = self
                    .resolve_member_type(&manager_ty, "__enter__")
                    .and_then(|member| member.ty)
                {
                    return (view_ty, if mutable { "mutable view" } else { "view" });
                }
            }
            _ => {}
        }
        (manager_ty, "local")
    }

    /// Where a `with` item declares its name: after `as` in the
    /// `expression as name` form, otherwise at the start of the item. A
    /// header can hold several items, so the search starts at this item.
    fn with_binding_range(&self, with_stmt: &WithStmt) -> AnalysisRange {
        let line_index = with_stmt.span.line.saturating_sub(1);
        let fallback = self
            .find_identifier_range(with_stmt.span.line, &with_stmt.binding)
            .unwrap_or_else(|| range_from_span(with_stmt.span, with_stmt.binding.len()));
        let Some(text) = self.source_lines.get(line_index).copied() else {
            return fallback;
        };
        let item_start = with_stmt.span.column.saturating_sub(1).min(text.len());
        let Some(item) = text.get(item_start..) else {
            return fallback;
        };
        find_with_item_binding(item, &with_stmt.binding)
            .map(|(start, end)| AnalysisRange {
                file_path: self.current_source_path(),
                line: line_index,
                start_character: item_start + start,
                end_character: item_start + end,
            })
            .unwrap_or(fallback)
    }

    fn bind_view_value(
        &mut self,
        view: &ViewStmt,
        ty: Type,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        let declaration = self
            .find_identifier_range(view.span.line, &view.name)
            .unwrap_or_else(|| range_from_span(view.span, view.name.len()));
        let returned_origin = self.returned_view_origin(&view.source, scope);
        let source = render_view_source(&view.source)
            .or_else(|| returned_origin.as_ref().map(|(source, _)| source.clone()))
            .unwrap_or_else(|| "<place>".to_string());
        let definition = returned_origin
            .map(|(_, definition)| definition)
            .or_else(|| {
                view_source_root(&view.source)
                    .and_then(|root| scope.get(root))
                    .map(|binding| binding.definition.clone())
            })
            .unwrap_or_else(|| declaration.clone());
        let hover = format!(
            "```aura\nview {}{}: {} from {}\n```",
            if view.mutable { "mut " } else { "" },
            view.name,
            ty,
            source
        );
        scope.insert(
            view.name.clone(),
            BindingInfo {
                ty,
                trait_bounds: Vec::new(),
                definition: definition.clone(),
                hover: hover.clone(),
            },
        );
        if !is_generated_binding(&view.name) {
            self.push_occurrence(declaration, hover, Some(definition));
        }
    }

    fn keyword_argument_definition(
        &self,
        callee: &Expr,
        args: &[crate::ast::Argument],
        scope: &BTreeMap<String, BindingInfo>,
        name: &str,
    ) -> Option<AnalysisRange> {
        match &callee.kind {
            ExprKind::Group(inner) | ExprKind::Specialize { expr: inner, .. } => {
                return self.keyword_argument_definition(inner, args, scope, name);
            }
            _ => {}
        }
        if let Some((decl, _)) = self.returned_view_callee_decl(callee, scope) {
            let symbol = match &callee.kind {
                ExprKind::Name(name) => self.resolve_name(name, scope),
                ExprKind::Member { object, field } => self
                    .resolve_member_expr(object, field, scope)
                    .map(|member| ResolvedSymbol {
                        hover: member.hover,
                        definition: member.definition,
                    }),
                _ => None,
            }?;
            let owner = symbol.definition?;
            return decl
                .params
                .iter()
                .find(|param| param.name == name)
                .map(|param| range_from_span_with_path(param.span, name.len(), owner.file_path));
        }
        if matches!(
            self.infer_expr_type(callee, scope),
            Some(Type::Function { .. } | Type::Closure { .. } | Type::Callable(_))
        ) {
            return None;
        }
        // Constructor keywords refer to fields, including alias constructors.
        self.infer_call_type(callee, args, scope)
            .and_then(|ty| match ty {
                Type::Named(name, _) => self.class_info_for_type_name(&name),
                _ => None,
            })
            .and_then(|class| {
                class
                    .fields
                    .get(name)
                    .map(|field| self.definition_range(&class.module_name, field.span, name))
            })
    }

    fn returned_view_callee_decl(
        &self,
        callee: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<(FunctionDecl, Option<Expr>)> {
        if let ExprKind::Group(inner) = &callee.kind {
            if let ExprKind::Index { object, .. } = &inner.kind {
                if let Some((decl, receiver)) = self.returned_view_callee_decl(object, scope) {
                    if decl.view_return.is_some() {
                        return Some((decl, receiver));
                    }
                }
            }
            return self.returned_view_callee_decl(inner, scope);
        }
        if let ExprKind::Specialize { expr: inner, .. } = &callee.kind {
            return self.returned_view_callee_decl(inner, scope);
        }
        match &callee.kind {
            ExprKind::Name(name) => self
                .program
                .functions
                .get(name)
                .map(|function| (function.decl.clone(), None)),
            ExprKind::Member { object, field } => {
                let receiver_ty = self.infer_expr_type(object, scope)?;
                if let Type::Module(module_path) = &receiver_ty {
                    let function = self.module_namespace(module_path).and_then(|namespace| {
                        namespace
                            .functions
                            .get(field)
                            .or_else(|| namespace.all_functions.get(field))
                    });
                    return function.map(|function| (function.decl.clone(), None));
                }
                if let Type::Named(class_name, _) = &receiver_ty {
                    if let Some(method) = self
                        .class_info_for_type_name(class_name)
                        .and_then(|class| class.methods.get(field))
                    {
                        return Some((method.decl.clone(), Some((**object).clone())));
                    }
                }
                if let Some((_trait_impl, method, _)) =
                    self.trait_method_for_receiver(&receiver_ty, field)
                {
                    return Some((method.decl.clone(), Some((**object).clone())));
                }
                if let Some((_trait_info, method, _bound)) =
                    self.unambiguous_trait_bound_method(&receiver_ty, field, scope)
                {
                    return Some((method.decl.clone(), Some((**object).clone())));
                }
                None
            }
            _ => None,
        }
    }

    fn returned_view_origin(
        &self,
        expr: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<(String, AnalysisRange)> {
        if let ExprKind::Group(inner) = &expr.kind {
            return self.returned_view_origin(inner, scope);
        }
        let ExprKind::Call { callee, args } = &expr.kind else {
            return None;
        };
        let (decl, receiver) = self.returned_view_callee_decl(callee, scope)?;
        let contract = decl.view_return.as_ref()?;
        let origin = if contract.origin == "self" {
            receiver.as_ref()?
        } else {
            let index = decl
                .params
                .iter()
                .position(|param| param.name == contract.origin)?;
            let ordered = bind_call_arguments(
                &format!("callable `{}`", decl.name),
                &callable_params_from_decl(&decl.params),
                args,
                callee.span,
                CallConvention::PositionalOrNamed,
            )
            .ok()?;
            &ordered.get(index).copied().flatten()?.value
        };
        if let Some(source) = render_view_source(origin) {
            let root = view_source_root(origin)?;
            let definition = scope.get(root)?.definition.clone();
            Some((source, definition))
        } else {
            self.returned_view_origin(origin, scope)
        }
    }

    fn bind_target_value(
        &mut self,
        target: &crate::ast::BindingTarget,
        ty: &Type,
        line: usize,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        match (target, ty) {
            (crate::ast::BindingTarget::Name { name, .. }, ty) => {
                self.bind_named_value(name, ty.clone(), line, kind, scope)
            }
            (crate::ast::BindingTarget::Tuple { elements, .. }, Type::Tuple(element_types)) => {
                for (element, element_ty) in tuple_target_element_types(elements, element_types) {
                    self.bind_target_value(&element, &element_ty, line, kind, scope);
                }
            }
            _ => {}
        }
    }

    fn bind_target_value_exact(
        &mut self,
        target: &crate::ast::BindingTarget,
        ty: &Type,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        match (target, ty) {
            (crate::ast::BindingTarget::Name { name, span }, ty) => {
                let definition =
                    range_from_span_with_path(*span, name.len(), self.current_source_path());
                let hover = format_value_hover(kind, name, ty);
                scope.insert(
                    name.clone(),
                    BindingInfo {
                        ty: ty.clone(),
                        trait_bounds: Vec::new(),
                        definition: definition.clone(),
                        hover: hover.clone(),
                    },
                );
                self.push_occurrence(definition.clone(), hover, Some(definition));
            }
            (crate::ast::BindingTarget::Tuple { elements, .. }, Type::Tuple(element_types)) => {
                for (element, element_ty) in tuple_target_element_types(elements, element_types) {
                    self.bind_target_value_exact(&element, &element_ty, kind, scope);
                }
            }
            _ => {}
        }
    }

    fn indexed_collection_callee(
        &self,
        expr: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Expr> {
        expr.indexed_collection_callee(|object| {
            self.infer_expr_type(object, scope).is_some_and(
                |ty| matches!(&ty, Type::Named(name, _) if name == "list" || name == "dict"),
            )
        })
    }

    fn visit_expr(&mut self, expr: &Expr, scope: &BTreeMap<String, BindingInfo>) {
        if let Some(indexed) = self.indexed_collection_callee(expr, scope) {
            self.visit_expr(&indexed, scope);
            return;
        }
        match &expr.kind {
            ExprKind::Membership {
                value, container, ..
            } => {
                self.visit_expr(value, scope);
                self.visit_expr(container, scope);
            }
            ExprKind::CompareChain { first, links } => {
                self.visit_expr(first, scope);
                for link in links {
                    self.visit_expr(&link.operand, scope);
                }
            }
            // Rewritten properties and decorated callables use internal bindings.
            ExprKind::Name(name) if is_generated_binding(name) => {}
            ExprKind::Name(name) => {
                if let Some(resolved) = self.resolve_name(name, scope) {
                    let hover = self.narrowed_hover(expr, resolved.hover);
                    self.push_occurrence(
                        range_from_span(expr.span, name.len()),
                        hover,
                        resolved.definition,
                    );
                }
            }
            ExprKind::Member { object, field } => {
                self.visit_expr(object, scope);
                if let Some((range, member)) = self.written_union_member(expr, object, field, scope)
                {
                    self.push_occurrence(range, member.hover, member.definition);
                } else if let Some(resolved) = self.resolve_member_expr(object, field, scope) {
                    let hover = self.narrowed_hover(expr, resolved.hover);
                    let range = range_from_span(expr.span, method_source_name(field).len());
                    self.push_occurrence(range, hover, resolved.definition);
                }
            }
            ExprKind::Specialize { expr, type_args } => {
                self.visit_expr(expr, scope);
                for ty in type_args {
                    self.visit_type_reference(ty);
                }
            }
            ExprKind::Call { callee, args } => {
                self.visit_expr(callee, scope);
                if self.visit_offset_field(callee, args, scope) {
                    return;
                }
                for arg in args {
                    if let Some(name) = &arg.name {
                        if let Some(definition) =
                            self.keyword_argument_definition(callee, args, scope, name)
                        {
                            self.push_occurrence(
                                range_from_span(arg.span, name.len()),
                                format!("parameter `{name}`"),
                                Some(definition),
                            );
                        }
                    }
                    self.visit_expr(&arg.value, scope);
                }
            }
            ExprKind::FString(parts) => {
                for part in parts {
                    match part {
                        crate::ast::FormatPart::Expr(expr)
                        | crate::ast::FormatPart::Formatted { expr, .. } => {
                            self.visit_expr(expr, scope);
                        }
                        crate::ast::FormatPart::Literal(_) => {}
                    }
                }
            }
            ExprKind::Binary { left, right, .. } => {
                self.visit_expr(left, scope);
                self.visit_expr(right, scope);
            }
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                self.visit_expr(then_expr, scope);
                self.visit_expr(condition, scope);
                self.visit_expr(else_expr, scope);
            }
            ExprKind::Comprehension { output, clauses } => {
                let mut comprehension_scope = scope.clone();
                let checked_clause_types = self
                    .comprehension_info(expr)
                    .map(|info| {
                        info.clauses
                            .iter()
                            .map(|clause| clause.binding_type.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                for (clause_index, clause) in clauses.iter().enumerate() {
                    self.visit_expr(&clause.iterable, &comprehension_scope);
                    let binding_ty = checked_clause_types
                        .get(clause_index)
                        .cloned()
                        .unwrap_or(Type::Unit);
                    self.bind_target_value_exact(
                        &clause.target,
                        &binding_ty,
                        "local",
                        &mut comprehension_scope,
                    );
                    for filter in &clause.filters {
                        self.visit_expr(filter, &comprehension_scope);
                    }
                }
                self.visit_comprehension_output(output, &comprehension_scope);
            }
            ExprKind::Lambda {
                captures,
                params,
                return_type,
                body,
            } => {
                for ty in params.iter().filter_map(|param| param.ty.as_ref()) {
                    self.visit_type_reference(ty);
                }
                if let Some(ty) = return_type {
                    self.visit_type_reference(ty);
                }
                let mut lambda_scope = scope.clone();
                if let Some(captures) = captures {
                    for capture in captures {
                        let Some(binding) = scope.get(&capture.name) else {
                            continue;
                        };
                        let range = range_from_span_with_path(
                            capture.span,
                            capture.name.len(),
                            self.current_source_path(),
                        );
                        self.push_occurrence(
                            range,
                            binding.hover.clone(),
                            Some(binding.definition.clone()),
                        );
                    }
                }
                if let Some(contracts) = self.closure_info(expr).map(|info| info.params.clone()) {
                    for (param, contract) in params.iter().zip(&contracts) {
                        let definition = range_from_span(param.span, param.name.len());
                        let binding = BindingInfo {
                            ty: contract.ty.clone(),
                            trait_bounds: Vec::new(),
                            definition: definition.clone(),
                            hover: format_lambda_param_hover(param, &contract.ty),
                        };
                        self.push_occurrence(
                            definition,
                            binding.hover.clone(),
                            Some(binding.definition.clone()),
                        );
                        lambda_scope.insert(param.name.clone(), binding);
                    }
                }
                match body {
                    crate::ast::ClosureBody::Expression(value) => {
                        self.visit_expr(value, &lambda_scope)
                    }
                    crate::ast::ClosureBody::Function { statements, .. } => {
                        self.visit_stmts(statements, &mut lambda_scope)
                    }
                }
            }
            ExprKind::Cast { expr, ty } => {
                self.visit_expr(expr, scope);
                self.visit_type_reference(ty);
            }
            ExprKind::IsNone { value: expr, .. } | ExprKind::Unary { expr, .. } => {
                self.visit_expr(expr, scope)
            }
            ExprKind::Try(inner) | ExprKind::Group(inner) => self.visit_expr(inner, scope),
            ExprKind::Tuple(elements) | ExprKind::List(elements) | ExprKind::Set(elements) => {
                for element in elements {
                    self.visit_expr(element, scope);
                }
            }
            ExprKind::Map(entries) => {
                for entry in entries {
                    self.visit_expr(&entry.key, scope);
                    self.visit_expr(&entry.value, scope);
                }
            }
            ExprKind::Index { object, index } => {
                self.visit_expr(object, scope);
                self.visit_expr(index, scope);
            }
            ExprKind::Slice {
                object, start, end, ..
            } => {
                self.visit_expr(object, scope);
                if let Some(start) = start {
                    self.visit_expr(start, scope);
                }
                if let Some(end) = end {
                    self.visit_expr(end, scope);
                }
            }
            ExprKind::Match {
                scrutinee, arms, ..
            } => {
                self.visit_expr(scrutinee, scope);
                let scrutinee_type = self.infer_expr_type(scrutinee, scope);
                // A generator expression's tuple target becomes a match on the
                // generated item; bind its names at their written positions,
                // which share a line with the expression that reads them.
                let generated_target = matches!(&scrutinee.kind,
                    ExprKind::Name(name) if name.starts_with("__aura_item_"));
                if let (true, [arm], Some(ty)) =
                    (generated_target, arms.as_slice(), scrutinee_type.as_ref())
                {
                    if let Some(target) = pattern_binding_target(&arm.pattern) {
                        let mut arm_scope = scope.clone();
                        self.bind_target_value_exact(&target, ty, "local", &mut arm_scope);
                        self.visit_expr(&arm.value, &arm_scope);
                        return;
                    }
                }
                for arm in arms {
                    let mut arm_scope = scope.clone();
                    self.visit_match_pattern_occurrences(&arm.pattern, scrutinee_type.as_ref());
                    let mut bindings = Vec::new();
                    self.collect_match_pattern_bindings(
                        &arm.pattern,
                        scrutinee_type.as_ref(),
                        &mut bindings,
                    );
                    for (name, ty, line) in bindings {
                        self.bind_named_value(&name, ty, line, "local", &mut arm_scope);
                    }
                    if let Some(guard) = &arm.guard {
                        self.visit_expr(guard, &arm_scope);
                    }
                    self.visit_expr(&arm.value, &arm_scope);
                }
            }
            ExprKind::Int(_)
            | ExprKind::DurationNanos(_)
            | ExprKind::BuiltinOmitted
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::String(_) => {}
        }
    }

    fn visit_comprehension_output(
        &mut self,
        output: &ComprehensionOutput,
        scope: &BTreeMap<String, BindingInfo>,
    ) {
        match output {
            ComprehensionOutput::List(value)
            | ComprehensionOutput::Set(value)
            | ComprehensionOutput::Generator(value) => {
                self.visit_expr(value, scope);
            }
            ComprehensionOutput::Map { key, value } => {
                self.visit_expr(key, scope);
                self.visit_expr(value, scope);
            }
        }
    }

    fn resolve_name(
        &self,
        name: &str,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<ResolvedSymbol> {
        if let Some(binding) = scope.get(name) {
            return Some(ResolvedSymbol {
                hover: binding.hover.clone(),
                definition: Some(binding.definition.clone()),
            });
        }

        if let Some(constant) = self.program.constants.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    self.constant_hover(name, constant),
                    name,
                    &constant.module_name,
                    &constant.decl.name,
                ),
                definition: Some(self.constant_definition(constant)),
            });
        }

        if let Some(function) = self.program.functions.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_function_hover(&function.decl),
                    name,
                    &function.module_name,
                    &function.decl.name,
                ),
                definition: Some(self.function_definition(function)),
            });
        }

        if let Some(function) = self.program.extern_functions.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_extern_function_hover(&function.decl),
                    name,
                    &function.module_name,
                    &function.decl.name,
                ),
                definition: Some(self.extern_function_definition(function)),
            });
        }

        if let Some(handle) = self.program.opaque_handles.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_extern_opaque_hover(&handle.decl),
                    name,
                    &handle.module_name,
                    &handle.decl.name,
                ),
                definition: Some(self.opaque_handle_definition(handle)),
            });
        }

        if let Some(class_info) = self.program.classes.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_class_hover(class_info),
                    name,
                    &class_info.module_name,
                    &class_info.decl.name,
                ),
                definition: Some(self.class_definition(class_info)),
            });
        }

        if let Some(enum_info) = self.program.enums.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_enum_hover_named(
                        &self.canonical_enum_identity(name, enum_info),
                        enum_info.decl.doc.as_ref(),
                    ),
                    name,
                    &enum_info.module_name,
                    &enum_info.decl.name,
                ),
                definition: Some(self.enum_definition(enum_info)),
            });
        }

        if let Some(trait_info) = self.program.traits.get(name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_trait_hover(trait_info),
                    name,
                    &trait_info.module_name,
                    &trait_info.decl.name,
                ),
                definition: Some(self.trait_definition(trait_info)),
            });
        }

        if let Some(alias) = self.program.alias_info(name, &self.program.module_name) {
            return Some(ResolvedSymbol {
                hover: append_alias_target(
                    format_alias_hover(alias),
                    name,
                    &alias.module_name,
                    &alias.decl.name,
                ),
                definition: Some(self.alias_definition(alias)),
            });
        }

        if let Some(builtin) = BuiltinFunction::from_name(name) {
            return Some(ResolvedSymbol {
                hover: builtin_function_hover(builtin.detail(), builtin.docs()),
                definition: None,
            });
        }

        if let Some(namespace) = self.program.imported_modules.get(name) {
            return Some(ResolvedSymbol {
                hover: self.module_hover(
                    if namespace.path == name {
                        format!("```aura\nmodule {}\n```", namespace.path)
                    } else {
                        format!("```aura\nmodule {name} = {}\n```", namespace.path)
                    },
                    &namespace.path,
                ),
                definition: self.find_imported_module_range(&namespace.path),
            });
        }

        match name {
            "fixed" => Some(ResolvedSymbol {
                hover: builtin_type_hover(
                    "fixed[T, N]",
                    "An inline array of N elements of type T.",
                ),
                definition: None,
            }),
            "ptr" => Some(ResolvedSymbol {
                hover: builtin_type_hover("ptr[T]", "A raw address pointing to a value of type T."),
                definition: None,
            }),
            "Array" => Some(ResolvedSymbol {
                hover: builtin_type_hover(
                    "Array[T]",
                    "An owned multidimensional Array with dtype int32, int64, float32, or float64.",
                ),
                definition: None,
            }),
            "Duration" => Some(ResolvedSymbol {
                hover: builtin_type_hover(
                    "Duration",
                    "A signed nanosecond-precision duration value.",
                ),
                definition: None,
            }),
            "Lookup" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "Lookup[T]",
                    "Lookup outcomes with `Found(T)` and `Missing`.",
                ),
                definition: None,
            }),
            "Poll" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "Poll[T]",
                    "Poll outcomes with `Ready(T)` and `Unavailable`.",
                ),
                definition: None,
            }),
            "Result" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "Result[T, E]",
                    "Success-or-error values with `Ok(T)` and `Err(E)`.",
                ),
                definition: None,
            }),
            "SendError" => Some(ResolvedSymbol {
                hover: builtin_enum_hover(
                    "SendError[T]",
                    "Queue send failures that preserve the unsent value.",
                ),
                definition: None,
            }),
            _ => None,
        }
    }

    fn resolve_member_expr(
        &self,
        object: &Expr,
        field: &str,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<ResolvedMember> {
        if let ExprKind::Specialize {
            expr: specialized,
            type_args,
        } = &object.kind
        {
            if matches!(&specialized.kind, ExprKind::Name(name) if name == "Array")
                && type_args.len() == 1
            {
                let associated = BuiltinAssociatedFunction::resolve("Array", field)?;
                let dtype = self.lower_analysis_type_ref(&type_args[0]);
                return Some(ResolvedMember {
                    hover: builtin_function_hover(associated.detail(), associated.docs()),
                    definition: None,
                    ty: Some(Type::Named("Array".to_string(), vec![dtype])),
                });
            }
        }
        if let ExprKind::Name(type_name) = &object.kind {
            if !scope.contains_key(type_name) {
                let associated_ty = match (type_name.as_str(), field) {
                    ("Duration", "ms" | "seconds" | "minutes") => Some(Type::named("Duration")),
                    ("str", "from_bytes") => Some(Type::Named(
                        "Result".to_string(),
                        vec![Type::named("str"), Type::named("bytes.Error")],
                    )),
                    _ => None,
                };
                if let Some(ty) = associated_ty {
                    let associated = BuiltinAssociatedFunction::resolve(type_name, field)
                        .expect("recognized associated member should resolve");
                    return Some(ResolvedMember {
                        hover: builtin_function_hover(associated.detail(), associated.docs()),
                        definition: None,
                        ty: Some(ty),
                    });
                }
            }
        }
        let receiver_type = self.infer_expr_type(object, scope)?;
        if let Some((trait_info, method, bound)) =
            self.unambiguous_trait_bound_method(&receiver_type, field, scope)
        {
            let substitutions = crate::sema::self_type_substitutions(
                &trait_info.decl,
                &bound.trait_args,
                receiver_type.clone(),
            );
            return Some(ResolvedMember {
                hover: format_method_hover(&method.decl),
                definition: Some(self.definition_range(
                    &trait_info.module_name,
                    method.decl.span,
                    &method.decl.name,
                )),
                ty: Some(crate::sema::substitute_type(
                    &method.signature.return_type,
                    &substitutions,
                )),
            });
        }
        self.resolve_member_type(&receiver_type, field)
    }

    fn unambiguous_trait_bound_method(
        &self,
        receiver_type: &Type,
        field: &str,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<(
        &crate::sema::TraitInfo,
        &crate::sema::TraitMethodInfo,
        TraitBound,
    )> {
        let object_bounds = self.trait_object_bounds(receiver_type);
        let bounds = match receiver_type {
            Type::TypeParam(type_param) => {
                &scope
                    .values()
                    .find(|binding| binding.ty == Type::TypeParam(type_param.clone()))?
                    .trait_bounds
            }
            _ if receiver_type.is_trait_object() => &object_bounds,
            _ => return None,
        };

        let mut selected: Option<(
            &crate::sema::TraitInfo,
            &crate::sema::TraitMethodInfo,
            TraitBound,
        )> = None;
        for bound in bounds {
            let Some(trait_info) = self.trait_info_named(&bound.trait_name) else {
                continue;
            };
            let Some(method) = trait_info.methods.get(field) else {
                continue;
            };
            if let Some((selected_trait, selected_method, selected_bound)) = &selected {
                let same_declaration = selected_trait.module_name == trait_info.module_name
                    && selected_method.decl.span.line == method.decl.span.line
                    && selected_method.decl.span.column == method.decl.span.column
                    && selected_method.decl.name == method.decl.name
                    && selected_bound == bound;
                if !same_declaration {
                    return None;
                }
            } else {
                selected = Some((trait_info, method, bound.clone()));
            }
        }
        selected
    }

    fn resolve_member_type(&self, receiver_type: &Type, field: &str) -> Option<ResolvedMember> {
        if let Some(element) = receiver_type.as_raw_pointer() {
            let (signature, ty) = systems_data::raw_pointer_signature(element, field)?;
            return Some(ResolvedMember {
                hover: format!("```aura\n{signature}\n```"),
                definition: None,
                ty: Some(ty),
            });
        }
        if let Type::Module(path) = receiver_type {
            let namespace = self.module_namespace(path)?;
            if namespace.path == recover::MODULE && field == recover::RECOVER {
                return Some(ResolvedMember {
                    hover: format!(
                        "```aura\nfunction {}\n```\n\n{}",
                        recover::SIGNATURE,
                        recover::SUMMARY
                    ),
                    definition: None,
                    ty: None,
                });
            }
            if namespace.path == recover::MODULE && field == recover::BUDGET {
                return Some(ResolvedMember {
                    hover: format!(
                        "```aura\nfunction {}\n```\n\n{}",
                        recover::BUDGET_SIGNATURE,
                        recover::BUDGET_SUMMARY
                    ),
                    definition: None,
                    ty: None,
                });
            }
            if namespace.path == sandbox::MODULE && field == sandbox::RUN {
                return Some(ResolvedMember {
                    hover: format!(
                        "```aura\nfunction {}\n```\n\n{}",
                        sandbox::SIGNATURE,
                        sandbox::SUMMARY
                    ),
                    definition: None,
                    ty: None,
                });
            }
            if let Some(child) = namespace.modules.get(field) {
                return Some(ResolvedMember {
                    hover: self
                        .module_hover(format!("```aura\nmodule {}\n```", child.path), &child.path),
                    definition: self.find_imported_module_range(&child.path),
                    ty: Some(Type::Module(child.path.clone())),
                });
            }
            if systems_data::builtin_mem(namespace) {
                if let Some(member) = systems_data::mem_member(field) {
                    return Some(member);
                }
            }
            if let Some(alias) = namespace.aliases.get(field) {
                return Some(ResolvedMember {
                    hover: format_alias_hover(alias),
                    definition: Some(self.alias_definition(alias)),
                    ty: Some(alias.target.clone()),
                });
            }
            if let Some(constant) = namespace.constants.get(field) {
                return Some(ResolvedMember {
                    hover: self.constant_hover(field, constant),
                    definition: Some(self.constant_definition(constant)),
                    ty: Some(constant.ty.clone()),
                });
            }
            if let Some(function) = namespace.functions.get(field) {
                return Some(ResolvedMember {
                    hover: format_function_hover(&function.decl),
                    definition: Some(self.function_definition(function)),
                    ty: Some(Type::Function {
                        params: function
                            .decl
                            .params
                            .iter()
                            .zip(&function.signature.params)
                            .zip(&function.signature.param_passings)
                            .map(|((decl, ty), passing)| FunctionParamContract {
                                keyword_only: decl.keyword_only,
                                name: decl.name.clone(),
                                ty: ty.clone(),
                                passing: *passing,
                                has_default: decl.default.is_some(),
                            })
                            .collect(),
                        return_type: Box::new(function.signature.return_type.clone()),
                    }),
                });
            }
            if let Some(function) = namespace.extern_functions.get(field) {
                return Some(ResolvedMember {
                    hover: format_extern_function_hover(&function.decl),
                    definition: Some(self.extern_function_definition(function)),
                    ty: Some(Type::Function {
                        params: function
                            .decl
                            .params
                            .iter()
                            .zip(&function.signature.params)
                            .zip(&function.signature.param_passings)
                            .map(|((decl, ty), passing)| FunctionParamContract {
                                keyword_only: decl.keyword_only,
                                name: decl.name.clone(),
                                ty: ty.clone(),
                                passing: *passing,
                                has_default: false,
                            })
                            .collect(),
                        return_type: Box::new(function.signature.return_type.clone()),
                    }),
                });
            }
            if let Some(handle) = namespace.opaque_handles.get(field) {
                return Some(ResolvedMember {
                    hover: format_extern_opaque_hover(&handle.decl),
                    definition: Some(self.opaque_handle_definition(handle)),
                    ty: Some(Type::named(format!(
                        "{}.{}",
                        namespace.path, handle.decl.name
                    ))),
                });
            }
            if let Some(class_info) = namespace.classes.get(field) {
                return Some(ResolvedMember {
                    hover: format_class_hover(class_info),
                    definition: Some(self.class_definition(class_info)),
                    ty: Some(self.analysis_class_type(
                        &format!("{}.{}", namespace.path, class_info.decl.name),
                        class_info,
                        Vec::new(),
                    )),
                });
            }
            if let Some(enum_info) = namespace.enums.get(field) {
                let enum_name = format!("{}.{}", namespace.path, enum_info.decl.name);
                return Some(ResolvedMember {
                    hover: format_enum_hover_named(&enum_name, enum_info.decl.doc.as_ref()),
                    definition: Some(self.enum_definition(enum_info)),
                    ty: Some(Type::named(enum_name)),
                });
            }
            if let Some(trait_info) = namespace.traits.get(field) {
                return Some(ResolvedMember {
                    hover: format_trait_hover(trait_info),
                    definition: Some(self.trait_definition(trait_info)),
                    ty: None,
                });
            }
            return None;
        }

        let base_name = base_type_name(receiver_type);
        if let Some(class_info) = self.class_info_for_type_name(base_name) {
            let class_substitutions = match receiver_type {
                Type::Named(_, args) if class_info.decl.type_params.len() == args.len() => {
                    crate::sema::substitutions_from_decl_type_args(
                        &class_info.decl.type_params,
                        args,
                    )
                }
                _ => std::collections::HashMap::new(),
            };
            if let Some(field_info) = class_info.fields.get(field) {
                return Some(ResolvedMember {
                    hover: with_doc(
                        format_value_hover(
                            "field",
                            field,
                            &crate::sema::substitute_type(&field_info.ty, &class_substitutions),
                        ),
                        field_doc(class_info, field),
                    ),
                    definition: Some(self.definition_range(
                        &class_info.module_name,
                        field_info.span,
                        field,
                    )),
                    ty: Some(crate::sema::substitute_type(
                        &field_info.ty,
                        &class_substitutions,
                    )),
                });
            }
            if let Some(method_info) = class_info.methods.get(field) {
                return Some(ResolvedMember {
                    hover: format_method_hover(&method_info.decl),
                    definition: Some(self.definition_range(
                        &class_info.module_name,
                        method_info.decl.span,
                        method_source_name(&method_info.decl.name),
                    )),
                    ty: Some(crate::sema::substitute_type(
                        &method_info.signature.return_type,
                        &class_substitutions,
                    )),
                });
            }
        }

        if let Some((trait_impl, trait_method, substitutions)) =
            self.trait_method_for_receiver(receiver_type, field)
        {
            return Some(ResolvedMember {
                hover: format_method_hover_with_doc(
                    &trait_method.decl,
                    self.implementation_method_doc(trait_impl, &trait_method.decl),
                ),
                definition: Some(
                    self.implementation_method_definition(trait_impl, &trait_method.decl),
                ),
                ty: Some(crate::sema::substitute_type(
                    &trait_method.signature.return_type,
                    &substitutions,
                )),
            });
        }

        if let Some(enum_info) = self.resolve_named_enum_info(base_name) {
            if let Some(variant_info) = enum_info.variants.get(field) {
                let enum_name = self.canonical_enum_identity(base_name, enum_info);
                return Some(ResolvedMember {
                    hover: format_variant_hover_payloads(
                        &enum_name,
                        field,
                        variant_info
                            .payloads
                            .iter()
                            .map(format_enum_variant_payload),
                    ),
                    definition: Some(self.definition_range(
                        &enum_info.module_name,
                        variant_info.span,
                        field,
                    )),
                    ty: Some(Type::named(enum_name)),
                });
            }
        }

        if let Some(builtin_member) = BuiltinMember::resolve(base_name, field) {
            let ty = match builtin_member {
                BuiltinMember::FloatSqrt
                | BuiltinMember::IntegerToFloat
                | BuiltinMember::DurationToMilliseconds
                | BuiltinMember::DurationToSeconds => Some(Type::named("float64")),
                BuiltinMember::IntegerBits(method) => Some(if method.counts() {
                    Type::named("int64")
                } else {
                    receiver_type.clone()
                }),
                BuiltinMember::IntegerWrappingAdd
                | BuiltinMember::IntegerWrappingSub
                | BuiltinMember::IntegerWrappingMul
                | BuiltinMember::IntegerSaturatingAdd
                | BuiltinMember::IntegerSaturatingSub
                | BuiltinMember::IntegerSaturatingMul
                | BuiltinMember::IntegerWrappingShl
                | BuiltinMember::IntegerWrappingShr
                | BuiltinMember::IntegerSaturatingShl
                | BuiltinMember::IntegerSaturatingShr => Some(receiver_type.clone()),
                BuiltinMember::StringLen | BuiltinMember::StringByteLen => {
                    Some(Type::named("int64"))
                }
                BuiltinMember::StringToBytes => {
                    Some(Type::Named("list".to_string(), vec![Type::named("uint8")]))
                }
                BuiltinMember::StringContains
                | BuiltinMember::StringStartsWith
                | BuiltinMember::StringEndsWith => Some(Type::named("bool")),
                BuiltinMember::StringSplit => {
                    Some(Type::Named("list".to_string(), vec![Type::named("str")]))
                }
                BuiltinMember::StringReplace
                | BuiltinMember::StringToLower
                | BuiltinMember::StringToUpper
                | BuiltinMember::StringTrim
                | BuiltinMember::StringJoin
                | BuiltinMember::ScalarToString => Some(Type::named("str")),
                BuiltinMember::StringStripPrefix | BuiltinMember::StringStripSuffix => {
                    Some(optional_type(Type::named("str")))
                }
                BuiltinMember::StringTrimStart
                | BuiltinMember::StringTrimEnd
                | BuiltinMember::StringSplitOnce
                | BuiltinMember::StringRsplitOnce
                | BuiltinMember::StringLines
                | BuiltinMember::StringChars
                | BuiltinMember::StringSplitWhitespace
                | BuiltinMember::StringFind
                | BuiltinMember::StringCount
                | BuiltinMember::StringRepeat
                | BuiltinMember::StringCharAt => {
                    crate::sema::text_convenience_result_type(builtin_member.name())
                }
                BuiltinMember::ArrayShape => {
                    Some(Type::Named("list".to_string(), vec![Type::named("int64")]))
                }
                BuiltinMember::ArrayLen => Some(Type::named("int64")),
                BuiltinMember::ArrayClone
                | BuiltinMember::ArrayMatmul
                | BuiltinMember::ArrayReshape
                | BuiltinMember::ArrayFlatten
                | BuiltinMember::ArrayTranspose
                | BuiltinMember::ArrayPermute
                | BuiltinMember::ArrayWrappingAdd
                | BuiltinMember::ArrayWrappingSub
                | BuiltinMember::ArrayWrappingMul
                | BuiltinMember::ArraySaturatingAdd
                | BuiltinMember::ArraySaturatingSub
                | BuiltinMember::ArraySaturatingMul
                | BuiltinMember::ArrayAbs
                | BuiltinMember::ArrayMinimum
                | BuiltinMember::ArrayMaximum
                | BuiltinMember::ArraySqrt
                | BuiltinMember::ArrayExp
                | BuiltinMember::ArrayLog
                | BuiltinMember::ArrayLog2
                | BuiltinMember::ArrayLog10
                | BuiltinMember::ArraySin
                | BuiltinMember::ArrayCos
                | BuiltinMember::ArrayTan
                | BuiltinMember::ArrayPow
                | BuiltinMember::ArrayLogicalAnd
                | BuiltinMember::ArrayLogicalOr
                | BuiltinMember::ArrayLogicalNot => Some(receiver_type.clone()),
                BuiltinMember::ArrayGet | BuiltinMember::ArraySet => {
                    let payload = receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(optional_type(payload))
                }
                BuiltinMember::ArrayFill => Some(Type::Unit),
                BuiltinMember::ArrayMap | BuiltinMember::ArrayChoose => None,
                BuiltinMember::ArrayFloor
                | BuiltinMember::ArrayCeil
                | BuiltinMember::ArrayTrunc => {
                    Some(Type::Named("Array".to_string(), vec![Type::named("int64")]))
                }
                BuiltinMember::ArrayToFloat => Some(Type::Named(
                    "Array".to_string(),
                    vec![Type::named("float64")],
                )),
                BuiltinMember::ArrayLess
                | BuiltinMember::ArrayLessEqual
                | BuiltinMember::ArrayGreater
                | BuiltinMember::ArrayGreaterEqual
                | BuiltinMember::ArrayEqual
                | BuiltinMember::ArrayNotEqual => {
                    Some(Type::Named("Array".to_string(), vec![Type::named("bool")]))
                }
                BuiltinMember::ArrayAny | BuiltinMember::ArrayAll => Some(Type::named("bool")),
                BuiltinMember::ArrayCount => Some(Type::named("int64")),
                BuiltinMember::ArraySum
                | BuiltinMember::ArrayMin
                | BuiltinMember::ArrayMax
                | BuiltinMember::ArrayFastSum
                | BuiltinMember::ArrayDot => receiver_type.type_arguments().first().cloned(),
                BuiltinMember::ArrayMean | BuiltinMember::ArrayFastMean => {
                    Some(Type::named("float64"))
                }
                BuiltinMember::VecLen => Some(Type::named("int64")),
                BuiltinMember::VecIsEmpty => Some(Type::named("bool")),
                BuiltinMember::VecClone => Some(receiver_type.clone()),
                BuiltinMember::VecPush
                | BuiltinMember::VecRemove
                | BuiltinMember::VecClear
                | BuiltinMember::VecReverse
                | BuiltinMember::VecSort
                | BuiltinMember::VecInsert
                | BuiltinMember::VecSwap
                | BuiltinMember::VecExtend
                | BuiltinMember::VecReserve => Some(Type::Unit),
                BuiltinMember::VecIndex | BuiltinMember::VecCount => Some(Type::named("int64")),
                BuiltinMember::VecMap => None,
                BuiltinMember::VecFilter => Some(receiver_type.clone()),
                BuiltinMember::VecContains => Some(Type::named("bool")),
                BuiltinMember::MapLen => Some(Type::named("int64")),
                BuiltinMember::MapIsEmpty => Some(Type::named("bool")),
                BuiltinMember::MapClone => Some(receiver_type.clone()),
                BuiltinMember::MapContainsKey => Some(Type::named("bool")),
                BuiltinMember::MapKeys => receiver_type
                    .type_arguments()
                    .first()
                    .cloned()
                    .map(|key| Type::Named("list".to_string(), vec![key])),
                BuiltinMember::MapValues => receiver_type
                    .type_arguments()
                    .get(1)
                    .cloned()
                    .map(|value| Type::Named("list".to_string(), vec![value])),
                BuiltinMember::MapItems => Some(Type::Named(
                    "list".to_string(),
                    vec![Type::Tuple(vec![
                        receiver_type
                            .type_arguments()
                            .first()
                            .cloned()
                            .unwrap_or(Type::Unit),
                        receiver_type
                            .type_arguments()
                            .get(1)
                            .cloned()
                            .unwrap_or(Type::Unit),
                    ])],
                )),
                BuiltinMember::MapClear | BuiltinMember::MapExtend | BuiltinMember::MapReserve => {
                    Some(Type::Unit)
                }
                BuiltinMember::MapGet | BuiltinMember::MapSet | BuiltinMember::MapRemove => {
                    let payload = receiver_type
                        .type_arguments()
                        .get(1)
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(lookup_type(payload))
                }
                BuiltinMember::VecPop | BuiltinMember::VecSet => {
                    let payload = receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(payload)
                }
                BuiltinMember::VecGet => {
                    let payload = receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(lookup_type(payload))
                }
                BuiltinMember::StringClone => Some(Type::named("str")),
                BuiltinMember::SetLen => Some(Type::named("int64")),
                BuiltinMember::SetIsEmpty => Some(Type::named("bool")),
                BuiltinMember::SetClone
                | BuiltinMember::SetUnion
                | BuiltinMember::SetIntersection
                | BuiltinMember::SetDifference
                | BuiltinMember::SetSymmetricDifference => Some(receiver_type.clone()),
                BuiltinMember::SetContains
                | BuiltinMember::SetIsSubset
                | BuiltinMember::SetIsSuperset
                | BuiltinMember::SetIsDisjoint => Some(Type::named("bool")),
                BuiltinMember::SetInsert
                | BuiltinMember::SetRemove
                | BuiltinMember::SetDiscard
                | BuiltinMember::SetUpdate
                | BuiltinMember::SetClear
                | BuiltinMember::SetReserve => Some(Type::Unit),
                BuiltinMember::QueuePut | BuiltinMember::QueueTryPut => {
                    let payload = receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(Type::Named(
                        "Result".to_string(),
                        vec![
                            Type::Unit,
                            Type::Named("SendError".to_string(), vec![payload]),
                        ],
                    ))
                }
                BuiltinMember::QueueGet => {
                    let payload = receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(Type::Named("QueueReceive".to_string(), vec![payload]))
                }
                BuiltinMember::QueuePoll => {
                    let payload = receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit);
                    Some(poll_type(payload))
                }
                BuiltinMember::QueueGetOr => receiver_type.type_arguments().first().cloned(),
                BuiltinMember::QueueClose | BuiltinMember::TaskGroupCancel => Some(Type::Unit),
                BuiltinMember::TaskResult => Some(Type::Named(
                    "TaskResult".to_string(),
                    vec![receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit)],
                )),
                BuiltinMember::TaskPoll => Some(poll_type(
                    receiver_type
                        .type_arguments()
                        .first()
                        .cloned()
                        .unwrap_or(Type::Unit),
                )),
                BuiltinMember::TaskResultOr => receiver_type.type_arguments().first().cloned(),
                BuiltinMember::TaskGroupStart | BuiltinMember::TaskGroupStartWithStack => {
                    Some(Type::Named("Task".to_string(), vec![Type::Unit]))
                }
                BuiltinMember::TaskGroupStartSoon | BuiltinMember::TaskGroupStartSoonWithStack => {
                    Some(Type::Unit)
                }
                BuiltinMember::ProcessChildStdin
                | BuiltinMember::ProcessChildStdout
                | BuiltinMember::ProcessChildStderr => Some(optional_type(Type::Named(
                    "process.Pipe".to_string(),
                    Vec::new(),
                ))),
                BuiltinMember::ProcessChildWait => {
                    Some(Type::Named("process.Wait".to_string(), Vec::new()))
                }
                BuiltinMember::ProcessChildWaitOrNone => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("process.ExitStatus".to_string(), Vec::new())),
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessChildWaitOk => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("process.ExitStatus".to_string(), Vec::new()),
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessChildKill | BuiltinMember::ProcessChildTerminate => {
                    Some(Type::Named(
                        "Result".to_string(),
                        vec![
                            Type::Unit,
                            Type::Named("process.Error".to_string(), Vec::new()),
                        ],
                    ))
                }
                BuiltinMember::ProcessChildClose => Some(Type::Unit),
                BuiltinMember::ProcessPipeReadAll => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessPipeReadLine => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::named("str")),
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessPipeReadBytes => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("list".to_string(), vec![Type::named("uint8")])),
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessPipeWriteAll
                | BuiltinMember::ProcessPipeWriteBytes
                | BuiltinMember::ProcessPipeFlush => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Unit,
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessPipeClose => Some(Type::Unit),
                BuiltinMember::ProcessCompletedStatus => {
                    Some(Type::Named("process.ExitStatus".to_string(), Vec::new()))
                }
                BuiltinMember::ProcessCompletedSuccess => Some(Type::named("bool")),
                BuiltinMember::ProcessCompletedStdout | BuiltinMember::ProcessCompletedStderr => {
                    Some(Type::named("str"))
                }
                BuiltinMember::ProcessCompletedStdoutBytes
                | BuiltinMember::ProcessCompletedStderrBytes => {
                    Some(Type::Named("list".to_string(), vec![Type::named("uint8")]))
                }
                BuiltinMember::ProcessCompletedCheck => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Unit,
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessSupervisorStart | BuiltinMember::ProcessSupervisorStop => {
                    Some(Type::Named(
                        "Result".to_string(),
                        vec![
                            Type::Unit,
                            Type::Named("process.Error".to_string(), Vec::new()),
                        ],
                    ))
                }
                BuiltinMember::ProcessSupervisorWait => Some(Type::Named(
                    "process.SupervisorWait".to_string(),
                    Vec::new(),
                )),
                BuiltinMember::ProcessSupervisorWaitOrNone => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named(
                            "process.SupervisorEvent".to_string(),
                            Vec::new(),
                        )),
                        Type::Named("process.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::ProcessSupervisorIsEmpty => Some(Type::named("bool")),
                BuiltinMember::ProcessSupervisorClose => Some(Type::Unit),
                BuiltinMember::RngNextInt => Some(Type::named("int64")),
                BuiltinMember::RngNextFloat => Some(Type::named("float64")),
                BuiltinMember::RngShuffle => Some(Type::Unit),
                BuiltinMember::FileReadAll => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::FileReadBytes => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("list".to_string(), vec![Type::named("uint8")]),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::FileReadLine => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::named("str")),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::FileReadLines => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("list".to_string(), vec![Type::named("str")]),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::FileReadChunk => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("list".to_string(), vec![Type::named("uint8")])),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::FileWriteAll
                | BuiltinMember::FileWriteBytes
                | BuiltinMember::FileFlush
                | BuiltinMember::FileSync
                | BuiltinMember::FileTruncate => Some(Type::Named(
                    "Result".to_string(),
                    vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                )),
                BuiltinMember::FileSeek
                | BuiltinMember::FileSeekRelative
                | BuiltinMember::FileSeekFromEnd
                | BuiltinMember::FileTell => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("int64"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::FileClose => Some(Type::Unit),
                BuiltinMember::TcpListenerAccept => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("net.TcpStream".to_string(), Vec::new()),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TcpListenerLocalAddr => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TcpListenerClose => Some(Type::Unit),
                BuiltinMember::TcpStreamReadAll
                | BuiltinMember::TcpStreamLocalAddr
                | BuiltinMember::TcpStreamPeerAddr => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TcpStreamReadLine => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::named("str")),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TcpStreamReadBytes => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("list".to_string(), vec![Type::named("uint8")])),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TcpStreamReadExact => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("list".to_string(), vec![Type::named("uint8")]),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TcpStreamWriteAll
                | BuiltinMember::TcpStreamWriteBytes
                | BuiltinMember::TcpStreamFlush
                | BuiltinMember::TcpStreamShutdownRead
                | BuiltinMember::TcpStreamShutdownWrite
                | BuiltinMember::TcpStreamShutdownBoth => Some(Type::Named(
                    "Result".to_string(),
                    vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                )),
                BuiltinMember::TcpStreamClose => Some(Type::Unit),
                BuiltinMember::UdpSocketSendText | BuiltinMember::UdpSocketSendBytes => {
                    Some(Type::Named(
                        "Result".to_string(),
                        vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                    ))
                }
                BuiltinMember::UdpSocketRecv => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("list".to_string(), vec![Type::named("uint8")])),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::UdpSocketRecvFrom => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("net.UdpDatagram".to_string(), Vec::new())),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::UdpSocketLocalAddr | BuiltinMember::UdpSocketPeerAddr => {
                    Some(Type::Named(
                        "Result".to_string(),
                        vec![
                            Type::named("str"),
                            Type::Named("io.Error".to_string(), Vec::new()),
                        ],
                    ))
                }
                BuiltinMember::UdpSocketClose => Some(Type::Unit),
                BuiltinMember::UdpDatagramAddress => Some(Type::named("str")),
                BuiltinMember::UdpDatagramBytes => {
                    Some(Type::Named("list".to_string(), vec![Type::named("uint8")]))
                }
                BuiltinMember::UdpDatagramText => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::HttpListenerAccept => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("net.HttpExchange".to_string(), Vec::new()),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::HttpListenerLocalAddr => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::HttpListenerClose => Some(Type::Unit),
                BuiltinMember::HttpExchangeMethod | BuiltinMember::HttpExchangePath => {
                    Some(Type::named("str"))
                }
                BuiltinMember::HttpExchangeHeaders => Some(Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("str")],
                )),
                BuiltinMember::HttpExchangeBodyText => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::HttpExchangeBodyBytes => {
                    Some(Type::Named("list".to_string(), vec![Type::named("uint8")]))
                }
                BuiltinMember::HttpExchangeHeaderItems => Some(Type::Named(
                    "list".to_string(),
                    vec![Type::Tuple(vec![Type::named("str"), Type::named("str")])],
                )),
                BuiltinMember::HttpExchangeStartResponse
                | BuiltinMember::HttpExchangeWriteChunk
                | BuiltinMember::HttpExchangeFinishResponse
                | BuiltinMember::HttpExchangeRespondText
                | BuiltinMember::HttpExchangeRespondBytes => Some(Type::Named(
                    "Result".to_string(),
                    vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                )),
                BuiltinMember::WebSocketListenerAccept => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("net.WebSocket".to_string(), Vec::new()),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::WebSocketListenerLocalAddr => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::WebSocketSendText | BuiltinMember::WebSocketSendBytes => {
                    Some(Type::Named(
                        "Result".to_string(),
                        vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                    ))
                }
                BuiltinMember::WebSocketRecvText => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::named("str")),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::WebSocketRecvBytes => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::Named("list".to_string(), vec![Type::named("uint8")])),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::WebSocketClose => Some(Type::Unit),
                BuiltinMember::UnixListenerAccept => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("net.UnixStream".to_string(), Vec::new()),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::UnixListenerClose => Some(Type::Unit),
                BuiltinMember::UnixStreamReadLine => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::named("str")),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::UnixStreamReadExact => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("list".to_string(), vec![Type::named("uint8")]),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::UnixStreamWriteAll => Some(Type::Named(
                    "Result".to_string(),
                    vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                )),
                BuiltinMember::UnixStreamClose => Some(Type::Unit),
                BuiltinMember::TlsListenerAccept => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("net.TlsStream".to_string(), Vec::new()),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TlsListenerLocalAddr => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::named("str"),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TlsListenerClose => Some(Type::Unit),
                BuiltinMember::TlsStreamReadLine => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        optional_type(Type::named("str")),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TlsStreamReadExact => Some(Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Named("list".to_string(), vec![Type::named("uint8")]),
                        Type::Named("io.Error".to_string(), Vec::new()),
                    ],
                )),
                BuiltinMember::TlsStreamWriteAll => Some(Type::Named(
                    "Result".to_string(),
                    vec![Type::Unit, Type::Named("io.Error".to_string(), Vec::new())],
                )),
                BuiltinMember::TlsStreamClose => Some(Type::Unit),
            };
            return Some(ResolvedMember {
                hover: builtin_function_hover(builtin_member.detail(), builtin_member.docs()),
                definition: None,
                ty,
            });
        }

        match base_name {
            "Lookup" if field == "Found" => Some(ResolvedMember {
                hover: format_variant_hover("Lookup", "Found", Some(&Type::named("T"))),
                definition: None,
                ty: Some(Type::named("Lookup")),
            }),
            "Lookup" if field == "Missing" => Some(ResolvedMember {
                hover: format_variant_hover("Lookup", "Missing", None),
                definition: None,
                ty: Some(Type::named("Lookup")),
            }),
            "Poll" if field == "Ready" => Some(ResolvedMember {
                hover: format_variant_hover("Poll", "Ready", Some(&Type::named("T"))),
                definition: None,
                ty: Some(Type::named("Poll")),
            }),
            "Poll" if field == "Unavailable" => Some(ResolvedMember {
                hover: format_variant_hover("Poll", "Unavailable", None),
                definition: None,
                ty: Some(Type::named("Poll")),
            }),
            "Result" if field == "Ok" => Some(ResolvedMember {
                hover: format_variant_hover("Result", "Ok", Some(&Type::named("T"))),
                definition: None,
                ty: Some(Type::named("Result")),
            }),
            "Result" if field == "Err" => Some(ResolvedMember {
                hover: format_variant_hover("Result", "Err", Some(&Type::named("E"))),
                definition: None,
                ty: Some(Type::named("Result")),
            }),
            "SendError" if matches!(field, "Closed" | "Cancelled" | "TimedOut" | "Full") => {
                Some(ResolvedMember {
                    hover: format_variant_hover("SendError", field, Some(&Type::named("T"))),
                    definition: None,
                    ty: Some(Type::named("SendError")),
                })
            }
            "QueueReceive" if field == "Item" => Some(ResolvedMember {
                hover: format_variant_hover("QueueReceive", field, Some(&Type::named("T"))),
                definition: None,
                ty: Some(Type::named("QueueReceive")),
            }),
            "QueueReceive" if matches!(field, "Closed" | "TimedOut" | "Cancelled") => {
                Some(ResolvedMember {
                    hover: format_variant_hover("QueueReceive", field, None),
                    definition: None,
                    ty: Some(Type::named("QueueReceive")),
                })
            }
            "TaskResult" if field == "Ready" => Some(ResolvedMember {
                hover: format_variant_hover("TaskResult", field, Some(&Type::named("T"))),
                definition: None,
                ty: Some(Type::named("TaskResult")),
            }),
            "TaskResult" if field == "Error" => Some(ResolvedMember {
                hover: format_variant_hover("TaskResult", field, Some(&Type::named("str"))),
                definition: None,
                ty: Some(Type::named("TaskResult")),
            }),
            "TaskResult" if matches!(field, "TimedOut" | "Cancelled") => Some(ResolvedMember {
                hover: format_variant_hover("TaskResult", field, None),
                definition: None,
                ty: Some(Type::named("TaskResult")),
            }),
            "WaitAny" if field == "Ready" => Some(ResolvedMember {
                hover: format_variant_hover_payloads(
                    "WaitAny",
                    field,
                    ["own int64".to_string(), "own T".to_string()],
                ),
                definition: None,
                ty: Some(Type::named("WaitAny")),
            }),
            "WaitAny" if field == "Error" => Some(ResolvedMember {
                hover: format_variant_hover_payloads(
                    "WaitAny",
                    field,
                    ["own int64".to_string(), "own str".to_string()],
                ),
                definition: None,
                ty: Some(Type::named("WaitAny")),
            }),
            "WaitAny" if matches!(field, "TimedOut" | "Cancelled") => Some(ResolvedMember {
                hover: format_variant_hover("WaitAny", field, None),
                definition: None,
                ty: Some(Type::named("WaitAny")),
            }),
            "WaitAll" if field == "Ready" => Some(ResolvedMember {
                hover: format_variant_hover_payloads("WaitAll", field, ["own list[T]".to_string()]),
                definition: None,
                ty: Some(Type::named("WaitAll")),
            }),
            "WaitAll" if field == "Error" => Some(ResolvedMember {
                hover: format_variant_hover_payloads(
                    "WaitAll",
                    field,
                    ["own int64".to_string(), "own str".to_string()],
                ),
                definition: None,
                ty: Some(Type::named("WaitAll")),
            }),
            "WaitAll" if matches!(field, "TimedOut" | "Cancelled") => Some(ResolvedMember {
                hover: format_variant_hover("WaitAll", field, None),
                definition: None,
                ty: Some(Type::named("WaitAll")),
            }),
            "SelectOutcome" if field == "Queue" => Some(ResolvedMember {
                hover: format_variant_hover_payloads(
                    "SelectOutcome",
                    field,
                    ["own int64".to_string(), "own QueueReceive[Q]".to_string()],
                ),
                definition: None,
                ty: Some(Type::named("SelectOutcome")),
            }),
            "SelectOutcome" if field == "Task" => Some(ResolvedMember {
                hover: format_variant_hover_payloads(
                    "SelectOutcome",
                    field,
                    ["own int64".to_string(), "own TaskResult[T]".to_string()],
                ),
                definition: None,
                ty: Some(Type::named("SelectOutcome")),
            }),
            "SelectOutcome" if field == "Deadline" => Some(ResolvedMember {
                hover: format_variant_hover("SelectOutcome", field, Some(&Type::named("int64"))),
                definition: None,
                ty: Some(Type::named("SelectOutcome")),
            }),
            "SelectOutcome" if field == "Cancelled" => Some(ResolvedMember {
                hover: format_variant_hover("SelectOutcome", field, None),
                definition: None,
                ty: Some(Type::named("SelectOutcome")),
            }),
            _ => None,
        }
    }

    fn lower_analysis_type_ref(&self, ty: &TypeRef) -> Type {
        match &ty.kind {
            crate::ast::TypeRefKind::Union(members) => Type::normalize_union(
                members
                    .iter()
                    .map(|member| self.lower_analysis_type_ref(member))
                    .collect(),
                &self.program.module_name,
                &self.program.canonical_type_names,
            )
            .expect("checked union has members"),
            crate::ast::TypeRefKind::Callable {
                task,
                call_kind,
                signature,
            } => {
                lower_callable_type_ref(*task, *call_kind, self.lower_analysis_type_ref(signature))
            }
            crate::ast::TypeRefKind::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|element| self.lower_analysis_type_ref(element))
                    .collect(),
            ),
            crate::ast::TypeRefKind::Function {
                params,
                return_type,
                view_return,
            } => {
                let params = params
                    .iter()
                    .map(|param| FunctionParamContract {
                        keyword_only: param.keyword_only,
                        name: param.name.clone().unwrap_or_default(),
                        ty: self.lower_analysis_type_ref(&param.ty),
                        passing: resolve_param_passing(param.mode),
                        has_default: param.has_default,
                    })
                    .collect::<Vec<_>>();
                let return_type = crate::sema::wrap_returned_view(
                    &params,
                    self.lower_analysis_type_ref(return_type),
                    view_return.as_ref(),
                );
                Type::Function {
                    params,
                    return_type: Box::new(return_type),
                }
            }
            crate::ast::TypeRefKind::Named { name, args } => {
                if name == "None" {
                    return Type::Unit;
                }
                let name = match name.as_str() {
                    "str" => "str",
                    "int" => "int64",
                    name => name,
                };
                let args = args
                    .iter()
                    .map(|arg| self.lower_analysis_type_ref(arg))
                    .collect::<Vec<_>>();
                if let Some(expanded) =
                    self.program
                        .resolve_alias_type(name, &args, &self.program.module_name)
                {
                    return expanded;
                }
                self.program
                    .classes
                    .get(name)
                    .map(|class_info| self.analysis_class_type(name, class_info, args.clone()))
                    .unwrap_or_else(|| {
                        Type::Named(
                            self.program
                                .canonical_type_names
                                .get(name)
                                .cloned()
                                .unwrap_or_else(|| name.to_string()),
                            args,
                        )
                    })
            }
        }
    }

    fn analysis_class_type(
        &self,
        surface_name: &str,
        class_info: &ClassInfo,
        args: Vec<Type>,
    ) -> Type {
        let name = class_info
            .builtin_constructor()
            .map(|constructor| constructor.qualified_name().to_string())
            .or_else(|| self.program.canonical_type_names.get(surface_name).cloned())
            .unwrap_or_else(|| {
                if surface_name.contains('.') {
                    surface_name.to_string()
                } else if class_info.module_name == self.program.module_name {
                    class_info.decl.name.clone()
                } else {
                    format!("{}.{}", class_info.module_name, class_info.decl.name)
                }
            });
        Type::Named(name, args)
    }

    /// The function type of `Class.method` or `module.Class.method` naming an
    /// associated method of a non-generic class (C6); `None` for instance
    /// receivers, generic owners, and receiver methods.
    fn associated_method_value_type(
        &self,
        object: &Expr,
        field: &str,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        let class_info = match &object.kind {
            ExprKind::Name(name) if !scope.contains_key(name) => self.program.classes.get(name)?,
            ExprKind::Member {
                object: module,
                field: class_name,
            } => {
                let Type::Module(path) = self.infer_expr_type(module, scope)? else {
                    return None;
                };
                self.module_namespace(&path)?.classes.get(class_name)?
            }
            _ => return None,
        };
        if !class_info.decl.type_params.is_empty() {
            return None;
        }
        let method = class_info.methods.get(field)?;
        if method.decl.receiver.is_some() {
            return None;
        }
        Some(Type::Function {
            params: method
                .decl
                .params
                .iter()
                .zip(&method.signature.params)
                .zip(&method.signature.param_passings)
                .map(|((decl, ty), passing)| FunctionParamContract {
                    keyword_only: decl.keyword_only,
                    name: decl.name.clone(),
                    ty: ty.clone(),
                    passing: *passing,
                    has_default: decl.default.is_some(),
                })
                .collect(),
            return_type: Box::new(method.signature.return_type.clone()),
        })
    }

    /// The type a `view` binding takes: a slice source lends a `Span[T]`.
    fn infer_view_source_type(
        &self,
        source: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        let mut grouped = source;
        while let ExprKind::Group(inner) = &grouped.kind {
            grouped = inner;
        }
        let ExprKind::Slice { object, .. } = &grouped.kind else {
            return self.infer_expr_type(source, scope);
        };
        let ty = self.infer_expr_type(object, scope)?;
        matches!(base_type_name(&ty), "list" | "Span")
            .then(|| Type::Named("Span".to_string(), ty.type_arguments().to_vec()))
    }

    fn infer_expr_type(&self, expr: &Expr, scope: &BTreeMap<String, BindingInfo>) -> Option<Type> {
        if let Some(indexed) = self.indexed_collection_callee(expr, scope) {
            return self.infer_expr_type(&indexed, scope);
        }
        match &expr.kind {
            ExprKind::IsNone { .. }
            | ExprKind::Membership { .. }
            | ExprKind::CompareChain { .. } => Some(Type::named("bool")),
            ExprKind::Int(_) => Some(Type::named("int64")),
            ExprKind::DurationNanos(_) => Some(Type::named("Duration")),
            ExprKind::BuiltinOmitted => None,
            ExprKind::Float(_) => Some(Type::named("float64")),
            ExprKind::Bool(_) => Some(Type::named("bool")),
            ExprKind::String(_) => Some(Type::named("str")),
            ExprKind::Lambda { .. } => self.closure_info(expr).map(ClosureInfo::ty),
            ExprKind::Tuple(elements) => Some(Type::Tuple(
                elements
                    .iter()
                    .map(|element| {
                        self.infer_expr_type(element, scope)
                            .unwrap_or(Type::named("Unknown"))
                    })
                    .collect(),
            )),
            ExprKind::List(elements) => Some(Type::Named(
                "list".to_string(),
                vec![elements
                    .first()
                    .and_then(|element| self.infer_expr_type(element, scope))
                    .unwrap_or(Type::named("Unknown"))],
            )),
            ExprKind::Set(elements) => Some(Type::Named(
                "set".to_string(),
                vec![elements
                    .first()
                    .and_then(|element| self.infer_expr_type(element, scope))
                    .unwrap_or(Type::named("Unknown"))],
            )),
            ExprKind::Map(entries) => Some(Type::Named(
                "dict".to_string(),
                vec![
                    entries
                        .first()
                        .and_then(|entry| self.infer_expr_type(&entry.key, scope))
                        .unwrap_or(Type::named("Unknown")),
                    entries
                        .first()
                        .and_then(|entry| self.infer_expr_type(&entry.value, scope))
                        .unwrap_or(Type::named("Unknown")),
                ],
            )),
            ExprKind::Comprehension { .. } => self
                .comprehension_info(expr)
                .map(|info| info.result_type.clone()),
            ExprKind::FString(_) => Some(Type::named("str")),
            ExprKind::Specialize { expr, type_args } => match &expr.kind {
                ExprKind::Name(name)
                    if self.program.classes.contains_key(name)
                        || self.program.enums.contains_key(name)
                        || matches!(
                            name.as_str(),
                            "Lookup"
                                | "Poll"
                                | "Result"
                                | "SendError"
                                | "Queue"
                                | "Array"
                                | "list"
                                | "set"
                                | "dict"
                                | "Task"
                        ) =>
                {
                    let args = type_args
                        .iter()
                        .map(|ty| self.lower_analysis_type_ref(ty))
                        .collect::<Vec<_>>();
                    Some(
                        self.program
                            .classes
                            .get(name)
                            .map(|class_info| {
                                self.analysis_class_type(name, class_info, args.clone())
                            })
                            .unwrap_or_else(|| {
                                Type::Named(
                                    self.program
                                        .canonical_type_names
                                        .get(name)
                                        .cloned()
                                        .unwrap_or_else(|| name.clone()),
                                    args,
                                )
                            }),
                    )
                }
                _ => self.infer_expr_type(expr, scope),
            },
            ExprKind::Group(inner) => self.infer_expr_type(inner, scope),
            ExprKind::Cast { ty, .. } => Some(self.lower_analysis_type_ref(ty)),
            ExprKind::Unary { op, expr } => {
                let inner_ty = self.infer_expr_type(expr, scope)?;
                match op {
                    crate::ast::UnaryOp::Not => Some(Type::named("bool")),
                    crate::ast::UnaryOp::Neg | crate::ast::UnaryOp::BitNot => Some(inner_ty),
                }
            }
            ExprKind::Try(inner) => {
                let inner_ty = self.infer_expr_type(inner, scope)?;
                match inner_ty {
                    Type::Named(name, mut args) if name == "Result" && args.len() == 2 => {
                        Some(args.remove(0))
                    }
                    _ => None,
                }
            }
            ExprKind::Name(name) => {
                if let Some(binding) = scope.get(name) {
                    return Some(binding.ty.clone());
                }
                if let Some(namespace) = self.program.imported_modules.get(name) {
                    return Some(Type::Module(namespace.path.clone()));
                }
                if let Some(class_info) = self.program.classes.get(name) {
                    return Some(self.analysis_class_type(name, class_info, Vec::new()));
                }
                if self.program.enums.contains_key(name)
                    || matches!(
                        name.as_str(),
                        "Lookup"
                            | "Poll"
                            | "Result"
                            | "SendError"
                            | "QueueReceive"
                            | "TaskResult"
                            | "WaitAny"
                            | "WaitAll"
                            | "SelectOutcome"
                            | "Queue"
                            | "TaskGroup"
                    )
                {
                    return Some(Type::named(
                        self.program
                            .canonical_type_names
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| name.clone()),
                    ));
                }
                if let Some(function) = self.program.functions.get(name) {
                    return Some(Type::Function {
                        params: function
                            .decl
                            .params
                            .iter()
                            .zip(&function.signature.params)
                            .zip(&function.signature.param_passings)
                            .map(|((decl, ty), passing)| FunctionParamContract {
                                keyword_only: decl.keyword_only,
                                name: decl.name.clone(),
                                ty: ty.clone(),
                                passing: *passing,
                                has_default: decl.default.is_some(),
                            })
                            .collect(),
                        return_type: Box::new(function.signature.return_type.clone()),
                    });
                }
                builtin_function_return_type(name)
            }
            ExprKind::Member { object, field } => {
                // Batch 1 phase 1 (C6): outside call position a receiver
                // method is the checker's closure over its receiver, and
                // `Class.method` is a thin function value.
                if let Some(info) = self.closure_info(expr) {
                    return Some(info.ty());
                }
                if let Some(function_type) = self.associated_method_value_type(object, field, scope)
                {
                    return Some(function_type);
                }
                self.resolve_member_expr(object, field, scope)
                    .and_then(|member| member.ty)
            }
            ExprKind::Index { object, index } => {
                // `receiver.method[T]` binds the checker's closure (C6).
                if matches!(object.kind, ExprKind::Member { .. }) {
                    if let Some(info) = self.closure_info(object) {
                        return Some(info.ty());
                    }
                }
                self.infer_expr_type(object, scope)
                    .and_then(|ty| match &ty {
                        Type::Tuple(elements) => match &index.kind {
                            ExprKind::Int(value) => usize::try_from(*value)
                                .ok()
                                .and_then(|index| elements.get(index).cloned()),
                            _ => None,
                        },
                        _ => match base_type_name(&ty) {
                            // A slice among the components selects part of
                            // the Array, not one element.
                            "Array" if crate::parser::index_has_slice(index) => Some(ty.clone()),
                            "Array" => ty.type_arguments().first().cloned(),
                            "fixed" => ty.as_fixed_array().map(|(element, _)| element.clone()),
                            "list" | "Span" => ty.type_arguments().first().cloned(),
                            "dict" => ty.type_arguments().get(1).cloned(),
                            "str" => Some(ty.clone()),
                            _ => None,
                        },
                    })
            }
            // A value slice is an owned copy; a slice of a span copies into
            // a list.
            ExprKind::Slice { object, .. } => {
                self.infer_expr_type(object, scope)
                    .and_then(|ty| match base_type_name(&ty) {
                        "Array" | "list" | "str" => Some(ty),
                        "Span" => Some(Type::Named(
                            "list".to_string(),
                            ty.type_arguments().to_vec(),
                        )),
                        _ => None,
                    })
            }
            ExprKind::Call { callee, args } => self.infer_call_type(callee, args, scope),
            ExprKind::Conditional {
                then_expr,
                else_expr,
                ..
            } => {
                let then_ty = self.infer_expr_type(then_expr, scope);
                let else_ty = self.infer_expr_type(else_expr, scope);
                match (then_ty, else_ty) {
                    (None, other) | (other, None) => other,
                    (Some(then_ty), Some(else_ty)) if then_ty == else_ty => Some(then_ty),
                    (Some(Type::Unit), Some(else_ty)) => Some(else_ty),
                    (Some(then_ty), Some(Type::Unit)) => Some(then_ty),
                    (Some(then_ty), Some(else_ty))
                        if analysis_type_contains_unknown(&then_ty)
                            && !analysis_type_contains_unknown(&else_ty) =>
                    {
                        Some(else_ty)
                    }
                    (Some(then_ty), Some(else_ty))
                        if analysis_type_contains_unknown(&else_ty)
                            && !analysis_type_contains_unknown(&then_ty) =>
                    {
                        Some(then_ty)
                    }
                    (Some(_), Some(else_ty))
                        if analysis_is_integer_literal(then_expr)
                            && analysis_is_numeric_type(&else_ty) =>
                    {
                        Some(else_ty)
                    }
                    (Some(then_ty), Some(_))
                        if analysis_is_integer_literal(else_expr)
                            && analysis_is_numeric_type(&then_ty) =>
                    {
                        Some(then_ty)
                    }
                    (Some(_), Some(else_ty))
                        if analysis_is_float_literal(then_expr)
                            && !analysis_is_float_literal(else_expr)
                            && analysis_is_float_type(&else_ty) =>
                    {
                        Some(else_ty)
                    }
                    (Some(then_ty), Some(_))
                        if analysis_is_float_literal(else_expr)
                            && !analysis_is_float_literal(then_expr)
                            && analysis_is_float_type(&then_ty) =>
                    {
                        Some(then_ty)
                    }
                    (Some(then_ty), Some(_)) => Some(then_ty),
                }
            }
            ExprKind::Match { arms, .. } => arms
                .first()
                .and_then(|arm| self.infer_expr_type(&arm.value, scope)),
            ExprKind::Binary { op, left, right } => {
                let left_ty = self.infer_expr_type(left, scope)?;
                let right_ty = self.infer_expr_type(right, scope)?;
                let left_array = (base_type_name(&left_ty) == "Array").then_some(&left_ty);
                let right_array = (base_type_name(&right_ty) == "Array").then_some(&right_ty);
                if left_array.is_some() || right_array.is_some() {
                    debug_assert!(matches!(
                        op,
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
                    ));
                    return left_array.or(right_array).cloned();
                }
                if let Some(result) = builtin_duration_binary_result(*op, &left_ty, &right_ty) {
                    return Some(result);
                }
                if let Some(result) = crate::call::list_binary_result_type(*op, &left_ty, &right_ty)
                {
                    return Some(result);
                }
                if crate::call::set_binary_method(*op, &left_ty, &right_ty).is_some() {
                    return Some(left_ty);
                }
                match op {
                    BinaryOp::And | BinaryOp::Or => Some(Type::named("bool")),
                    BinaryOp::Eq
                    | BinaryOp::NotEq
                    | BinaryOp::Less
                    | BinaryOp::LessEq
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEq => Some(Type::named("bool")),
                    BinaryOp::Add
                        if left_ty == Type::named("str") && right_ty == Type::named("str") =>
                    {
                        Some(Type::named("str"))
                    }
                    // `bytes + [0]`: the literal takes the left list's type.
                    BinaryOp::Add
                        if base_type_name(&left_ty) == "list"
                            && base_type_name(&right_ty) == "list" =>
                    {
                        Some(left_ty)
                    }
                    _ if left_ty == Type::named("float64")
                        || right_ty == Type::named("float64") =>
                    {
                        Some(Type::named("float64"))
                    }
                    _ if left_ty == right_ty => Some(left_ty),
                    _ => None,
                }
            }
        }
    }

    fn infer_call_type(
        &self,
        callee: &Expr,
        args: &[crate::ast::Argument],
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        match &callee.kind {
            ExprKind::Group(inner) => {
                if let ExprKind::Index { object, index } = &inner.kind {
                    let type_arg_exprs = match &index.kind {
                        ExprKind::Tuple(elements) => elements.as_slice(),
                        _ => std::slice::from_ref(index.as_ref()),
                    };
                    let concrete_args = type_arg_exprs
                        .iter()
                        .map(|expr| self.analysis_type_arg_expr(expr))
                        .collect::<Option<Vec<_>>>()?;
                    if let Some(return_type) = self.infer_specialized_callable_return_type(
                        object,
                        &concrete_args,
                        args,
                        scope,
                    ) {
                        return Some(return_type);
                    }
                }
                self.infer_call_type(inner, args, scope)
            }
            ExprKind::Name(name) => {
                if let Some(binding) = scope.get(name) {
                    match &binding.ty {
                        Type::Function { return_type, .. } | Type::Closure { return_type, .. } => {
                            return Some((**return_type).clone());
                        }
                        // A call through packed `Callable[...]` storage has the
                        // stored contract's result (Q13).
                        Type::Callable(callable) => {
                            return Some(callable.return_type.clone());
                        }
                        _ => {}
                    }
                }
                if let Some(function) = self.program.functions.get(name) {
                    return Some(self.infer_function_call_return_type(function, args, scope));
                }
                if let Some(function) = self.program.extern_functions.get(name) {
                    return Some(function.signature.return_type.clone());
                }
                if name == "TaskGroup" {
                    return Some(Type::named("TaskGroup"));
                }
                // An expanded alias constructor names its class canonically
                // (`pkg.shapes.Box`), so dotted names resolve here too.
                if let Some(class_info) = self.class_info_for_type_name(name) {
                    return Some(self.analysis_class_type(name, class_info, Vec::new()));
                }
                if let Some(alias) = self.analysis_alias_for_callee(callee, scope) {
                    return self.infer_alias_call_type(alias, None, callee.span, args, scope);
                }
                match BuiltinFunction::from_name(name)? {
                    builtin @ (BuiltinFunction::Min
                    | BuiltinFunction::Max
                    | BuiltinFunction::Sum)
                        if builtin.is_collection_reduction(args.len()) =>
                    {
                        args.first()
                            .and_then(|arg| self.infer_expr_type(&arg.value, scope))
                            .and_then(|ty| reduction_element_type(&ty))
                    }
                    BuiltinFunction::Any | BuiltinFunction::All => Some(Type::named("bool")),
                    builtin @ (BuiltinFunction::Sorted
                    | BuiltinFunction::Reversed
                    | BuiltinFunction::List) => {
                        let values = self.infer_expr_type(&args.first()?.value, scope)?;
                        let element = sequence_builtin_element_type(
                            &values,
                            builtin != BuiltinFunction::Reversed,
                        )?;
                        Some(Type::Named("list".to_string(), vec![element]))
                    }
                    BuiltinFunction::SliceStep => {
                        match self.infer_expr_type(&args.first()?.value, scope)? {
                            Type::Named(name, element) if name == "Span" => {
                                Some(Type::Named("list".to_string(), element))
                            }
                            values => Some(values),
                        }
                    }
                    BuiltinFunction::Abs | BuiltinFunction::Min | BuiltinFunction::Max => args
                        .first()
                        .and_then(|arg| self.infer_expr_type(&arg.value, scope)),
                    BuiltinFunction::Sqrt => args
                        .first()
                        .and_then(|arg| self.infer_expr_type(&arg.value, scope)),
                    BuiltinFunction::Round => args.first().and_then(|arg| {
                        let ty = self.infer_expr_type(&arg.value, scope)?;
                        Some(
                            if matches!(
                                ty,
                                Type::Named(ref name, ref type_args)
                                    if type_args.is_empty()
                                        && matches!(name.as_str(), "float32" | "float64")
                            ) {
                                Type::named("int64")
                            } else {
                                ty
                            },
                        )
                    }),
                    BuiltinFunction::Divmod => args.first().and_then(|arg| {
                        let ty = self.infer_expr_type(&arg.value, scope)?;
                        Some(Type::Tuple(vec![ty.clone(), ty]))
                    }),
                    BuiltinFunction::Select => {
                        if args.iter().any(|argument| argument.name.is_some()) {
                            return None;
                        }
                        let mut queue_payload = None;
                        let mut task_result = None;
                        for argument in args {
                            match self.infer_expr_type(&argument.value, scope)? {
                                Type::Named(name, source_args)
                                    if name == "Queue" && source_args.len() == 1 =>
                                {
                                    if queue_payload
                                        .as_ref()
                                        .is_some_and(|expected| expected != &source_args[0])
                                    {
                                        return None;
                                    }
                                    queue_payload.get_or_insert_with(|| source_args[0].clone());
                                }
                                Type::Named(name, source_args)
                                    if name == "Task" && source_args.len() == 1 =>
                                {
                                    if task_result
                                        .as_ref()
                                        .is_some_and(|expected| expected != &source_args[0])
                                    {
                                        return None;
                                    }
                                    task_result.get_or_insert_with(|| source_args[0].clone());
                                }
                                Type::Named(name, source_args)
                                    if name == "Duration" && source_args.is_empty() => {}
                                _ => return None,
                            }
                        }
                        (!args.is_empty()).then(|| {
                            Type::Named(
                                "SelectOutcome".to_string(),
                                vec![
                                    queue_payload.unwrap_or(Type::Unit),
                                    task_result.unwrap_or(Type::Unit),
                                ],
                            )
                        })
                    }
                    BuiltinFunction::WaitAny => args.first().and_then(|arg| {
                        let task_list = self.infer_expr_type(&arg.value, scope)?;
                        match task_list {
                            Type::Named(vec_name, vec_args)
                                if vec_name == "list" && vec_args.len() == 1 =>
                            {
                                match &vec_args[0] {
                                    Type::Named(task_name, task_args)
                                        if task_name == "Task" && task_args.len() == 1 =>
                                    {
                                        Some(Type::Named(
                                            "WaitAny".to_string(),
                                            vec![task_args[0].clone()],
                                        ))
                                    }
                                    _ => None,
                                }
                            }
                            _ => None,
                        }
                    }),
                    BuiltinFunction::WaitAll => args.first().and_then(|arg| {
                        let task_list = self.infer_expr_type(&arg.value, scope)?;
                        match task_list {
                            Type::Named(vec_name, vec_args)
                                if vec_name == "list" && vec_args.len() == 1 =>
                            {
                                match &vec_args[0] {
                                    Type::Named(task_name, task_args)
                                        if task_name == "Task" && task_args.len() == 1 =>
                                    {
                                        Some(Type::Named(
                                            "WaitAll".to_string(),
                                            vec![task_args[0].clone()],
                                        ))
                                    }
                                    _ => None,
                                }
                            }
                            _ => None,
                        }
                    }),
                    _ => builtin_function_return_type(name),
                }
            }
            ExprKind::Member { object, field } => {
                if let ExprKind::Name(enum_name) = &object.kind {
                    if !scope.contains_key(enum_name) {
                        match (enum_name.as_str(), field.as_str()) {
                            ("Duration", "ms" | "seconds" | "minutes") => {
                                return Some(Type::named("Duration"));
                            }
                            ("str", "from_bytes") => {
                                return Some(Type::Named(
                                    "Result".to_string(),
                                    vec![Type::named("str"), Type::named("bytes.Error")],
                                ));
                            }
                            _ => {}
                        }
                    }
                    if enum_name == "Duration" {
                        return None;
                    }
                    if matches!(
                        enum_name.as_str(),
                        "Lookup" | "Poll" | "Result" | "SendError"
                    ) {
                        return infer_builtin_variant_call(enum_name, field, args, |expr| {
                            self.infer_expr_type(expr, scope)
                        });
                    }
                    if self.program.enums.contains_key(enum_name) {
                        return Some(Type::named(enum_name));
                    }
                }
                let receiver_type = self.infer_expr_type(object, scope)?;
                if let Type::Module(path) = &receiver_type {
                    if field == "address_of"
                        && self
                            .module_namespace(path)
                            .is_some_and(systems_data::builtin_mem)
                    {
                        return Some(Type::Named(
                            "ptr".into(),
                            vec![self.infer_expr_type(&args.first()?.value, scope)?],
                        ));
                    }
                    if self
                        .module_namespace(path)
                        .is_some_and(|module| module.path == recover::MODULE)
                        && (field == recover::RECOVER || field == recover::BUDGET)
                    {
                        let skipped = usize::from(field == recover::BUDGET);
                        let (target, arguments) = args.get(skipped..)?.split_first()?;
                        let value = self
                            .infer_call_type(&target.value, arguments, scope)
                            .or_else(|| match self.infer_expr_type(&target.value, scope)? {
                                Type::Function { return_type, .. }
                                | Type::Closure { return_type, .. } => Some(*return_type),
                                Type::Callable(callable) => Some(callable.return_type.clone()),
                                _ => None,
                            })?;
                        return Some(Type::Named(
                            "Result".into(),
                            vec![value, Type::named("control.Trap")],
                        ));
                    }
                    if self
                        .module_namespace(path)
                        .is_some_and(|module| module.path == sandbox::MODULE)
                        && field == sandbox::RUN
                    {
                        let value = self.infer_call_type(&args.get(1)?.value, &args[2..], scope)?;
                        return Some(Type::Named(
                            "Result".into(),
                            vec![value, Type::named("sandbox.Error")],
                        ));
                    }
                    if let Some(alias) = self.analysis_alias_for_callee(callee, scope) {
                        return self.infer_alias_call_type(alias, None, callee.span, args, scope);
                    }
                }
                if BuiltinMember::resolve(base_type_name(&receiver_type), field)
                    == Some(BuiltinMember::VecMap)
                {
                    let callback_type = args
                        .first()
                        .and_then(|argument| self.infer_expr_type(&argument.value, scope))?;
                    let return_type = match callback_type {
                        Type::Function { return_type, .. } | Type::Closure { return_type, .. } => {
                            return_type
                        }
                        _ => return None,
                    };
                    return Some(Type::Named("list".to_string(), vec![*return_type]));
                }
                if BuiltinMember::resolve(base_type_name(&receiver_type), field)
                    == Some(BuiltinMember::ArrayMap)
                {
                    let callback_type = args
                        .first()
                        .and_then(|argument| self.infer_expr_type(&argument.value, scope))?;
                    let return_type = match callback_type {
                        Type::Function { return_type, .. } | Type::Closure { return_type, .. } => {
                            return_type
                        }
                        _ => return None,
                    };
                    return Some(Type::Named("Array".to_string(), vec![*return_type]));
                }
                self.infer_member_call_return_type(object, &receiver_type, field, args, None, scope)
            }
            ExprKind::Specialize { expr, type_args } => {
                if let Some(alias) = self.analysis_alias_for_callee(expr, scope) {
                    let concrete_args = type_args
                        .iter()
                        .map(|ty| self.lower_analysis_type_ref(ty))
                        .collect::<Vec<_>>();
                    return self.infer_alias_call_type(
                        alias,
                        Some(&concrete_args),
                        callee.span,
                        args,
                        scope,
                    );
                }
                match &expr.kind {
                    ExprKind::Name(name)
                        if self.class_info_for_type_name(name).is_some()
                            || matches!(
                                name.as_str(),
                                "Queue" | "Array" | "list" | "set" | "dict" | "Task"
                            ) =>
                    {
                        let args = type_args
                            .iter()
                            .map(|ty| self.lower_analysis_type_ref(ty))
                            .collect::<Vec<_>>();
                        Some(
                            self.class_info_for_type_name(name)
                                .map(|class_info| {
                                    self.analysis_class_type(name, class_info, args.clone())
                                })
                                .unwrap_or_else(|| Type::Named(name.clone(), args)),
                        )
                    }
                    _ => {
                        let concrete_args = type_args
                            .iter()
                            .map(|ty| self.lower_analysis_type_ref(ty))
                            .collect::<Vec<_>>();
                        self.infer_specialized_callable_return_type(
                            expr,
                            &concrete_args,
                            args,
                            scope,
                        )
                        .or_else(|| self.infer_call_type(expr, args, scope))
                    }
                }
            }
            _ => None,
        }
    }

    /// The alias named by a bare `Alias` or `module.Alias` callee (Q11). A
    /// local binding shadows the alias name exactly as it does in the checker.
    fn analysis_alias_for_callee(
        &self,
        callee: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<&AliasInfo> {
        match &callee.kind {
            ExprKind::Name(name) if !scope.contains_key(name) => {
                self.program.alias_info(name, &self.program.module_name)
            }
            ExprKind::Member { object, field } => {
                let Type::Module(path) = self.infer_expr_type(object, scope)? else {
                    return None;
                };
                self.module_namespace(&path)?.aliases.get(field)
            }
            _ => None,
        }
    }

    /// The type of `Alias(...)`: a non-generic callable alias packs or adapts
    /// its operand into the alias type (C5, Q14), and a constructor alias
    /// expands to the checker's nominal constructor before ordinary call
    /// inference, so explicit type arguments and `module.Alias` spellings
    /// follow the same path as a direct class call.
    fn infer_alias_call_type(
        &self,
        alias: &AliasInfo,
        explicit_type_args: Option<&[Type]>,
        span: Span,
        args: &[crate::ast::Argument],
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        if explicit_type_args.is_none()
            && alias.decl.type_params.is_empty()
            && matches!(alias.target, Type::Function { .. } | Type::Callable(_))
        {
            return Some(alias.target.clone());
        }
        let expanded = self
            .program
            .expand_alias_constructor(alias, explicit_type_args, span)?;
        self.infer_call_type(&expanded, args, scope)
    }

    fn infer_function_call_return_type(
        &self,
        function: &FunctionInfo,
        args: &[crate::ast::Argument],
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Type {
        self.infer_callable_return_type(
            &function.decl,
            &function.signature,
            args,
            None,
            scope,
            std::collections::HashMap::new(),
        )
    }

    fn infer_callable_return_type(
        &self,
        decl: &FunctionDecl,
        signature: &FunctionSignature,
        args: &[crate::ast::Argument],
        explicit_type_args: Option<&[Type]>,
        scope: &BTreeMap<String, BindingInfo>,
        mut substitutions: std::collections::HashMap<String, Type>,
    ) -> Type {
        if let Some(concrete_args) = explicit_type_args {
            if concrete_args.len() == decl.type_params.len() {
                substitutions.extend(crate::sema::substitutions_from_decl_type_args(
                    &decl.type_params,
                    concrete_args,
                ));
            }
            return crate::sema::substitute_type(&signature.return_type, &substitutions);
        }
        if decl.type_params.is_empty() {
            return crate::sema::substitute_type(&signature.return_type, &substitutions);
        }
        let Ok(ordered) = bind_call_arguments(
            &format!("callable `{}`", decl.name),
            &callable_params_from_decl(&decl.params),
            args,
            decl.span,
            CallConvention::PositionalOrNamed,
        ) else {
            return crate::sema::substitute_type(&signature.return_type, &substitutions);
        };
        let type_params = decl.type_params.iter().cloned().collect::<BTreeSet<_>>();
        let mut inferred = std::collections::HashMap::new();
        for (argument, pattern) in ordered.iter().zip(&signature.params) {
            let Some(argument) = argument else {
                continue;
            };
            let Some(actual) = self.infer_expr_type(&argument.value, scope) else {
                continue;
            };
            let pattern = crate::sema::substitute_type(pattern, &substitutions);
            let _ =
                crate::sema::type_pattern_matches(&pattern, &actual, &type_params, &mut inferred);
        }
        substitutions.extend(inferred);
        crate::sema::substitute_type(&signature.return_type, &substitutions)
    }

    fn analysis_function_info_for_callee(
        &self,
        callee: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<&FunctionInfo> {
        match &callee.kind {
            ExprKind::Name(name) if !scope.contains_key(name) => self.program.functions.get(name),
            ExprKind::Member { object, field } => {
                let Type::Module(path) = self.infer_expr_type(object, scope)? else {
                    return None;
                };
                self.module_namespace(&path).and_then(|namespace| {
                    namespace
                        .functions
                        .get(field)
                        .or_else(|| namespace.all_functions.get(field))
                })
            }
            ExprKind::Group(inner) | ExprKind::Specialize { expr: inner, .. } => {
                self.analysis_function_info_for_callee(inner, scope)
            }
            _ => None,
        }
    }

    fn analysis_type_arg_expr(&self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Name(name) => self
                .program
                .alias_info(name, &self.program.module_name)
                .map(|alias| alias.target.clone())
                .or_else(|| {
                    Some(Type::named(
                        self.program
                            .canonical_type_names
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| match name.as_str() {
                                "int" => "int64".to_string(),
                                _ => name.clone(),
                            }),
                    ))
                }),
            ExprKind::Group(inner) => self.analysis_type_arg_expr(inner),
            ExprKind::Index { object, index } => {
                let ExprKind::Name(name) = &object.kind else {
                    return None;
                };
                let args = match &index.kind {
                    ExprKind::Tuple(elements) => elements
                        .iter()
                        .map(|element| self.analysis_type_arg_expr(element))
                        .collect::<Option<Vec<_>>>()?,
                    _ => vec![self.analysis_type_arg_expr(index)?],
                };
                Some(Type::Named(name.clone(), args))
            }
            _ => None,
        }
    }

    fn infer_specialized_callable_return_type(
        &self,
        expr: &Expr,
        concrete_args: &[Type],
        args: &[crate::ast::Argument],
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        if let Some(function) = self.analysis_function_info_for_callee(expr, scope) {
            if function.decl.type_params.len() != concrete_args.len() {
                return None;
            }
            return Some(self.infer_callable_return_type(
                &function.decl,
                &function.signature,
                args,
                Some(concrete_args),
                scope,
                std::collections::HashMap::new(),
            ));
        }
        match &expr.kind {
            ExprKind::Member { object, field } => {
                let receiver_type = self.infer_expr_type(object, scope)?;
                self.infer_member_call_return_type(
                    object,
                    &receiver_type,
                    field,
                    args,
                    Some(concrete_args),
                    scope,
                )
            }
            ExprKind::Group(inner) => {
                self.infer_specialized_callable_return_type(inner, concrete_args, args, scope)
            }
            _ => None,
        }
    }

    fn infer_member_call_return_type(
        &self,
        object: &Expr,
        receiver_type: &Type,
        field: &str,
        args: &[crate::ast::Argument],
        explicit_type_args: Option<&[Type]>,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        if let Some((trait_info, method, bound)) =
            self.unambiguous_trait_bound_method(receiver_type, field, scope)
        {
            if explicit_type_args
                .is_some_and(|type_args| type_args.len() != method.decl.type_params.len())
            {
                return None;
            }
            let substitutions = crate::sema::self_type_substitutions(
                &trait_info.decl,
                &bound.trait_args,
                receiver_type.clone(),
            );
            return Some(self.infer_callable_return_type(
                &method.decl,
                &method.signature,
                args,
                explicit_type_args,
                scope,
                substitutions,
            ));
        }

        let base_name = base_type_name(receiver_type);
        if let Some(class_info) = self.class_info_for_type_name(base_name) {
            if let Some(method) = class_info.methods.get(field) {
                if explicit_type_args
                    .is_some_and(|type_args| type_args.len() != method.decl.type_params.len())
                {
                    return None;
                }
                let substitutions = match receiver_type {
                    Type::Named(_, class_args)
                        if class_info.decl.type_params.len() == class_args.len() =>
                    {
                        crate::sema::substitutions_from_decl_type_args(
                            &class_info.decl.type_params,
                            class_args,
                        )
                    }
                    _ => std::collections::HashMap::new(),
                };
                return Some(self.infer_callable_return_type(
                    &method.decl,
                    &method.signature,
                    args,
                    explicit_type_args,
                    scope,
                    substitutions,
                ));
            }
        }

        if let Some((_trait_impl, method, substitutions)) =
            self.trait_method_for_receiver(receiver_type, field)
        {
            if explicit_type_args
                .is_some_and(|type_args| type_args.len() != method.decl.type_params.len())
            {
                return None;
            }
            return Some(self.infer_callable_return_type(
                &method.decl,
                &method.signature,
                args,
                explicit_type_args,
                scope,
                substitutions,
            ));
        }

        if explicit_type_args.is_some() {
            return None;
        }
        self.resolve_member_expr(object, field, scope)
            .and_then(|member| member.ty)
            .map(|ty| match ty {
                Type::Function { return_type, .. } | Type::Closure { return_type, .. } => {
                    *return_type
                }
                ty => ty,
            })
    }

    fn infer_iterable_binding_type(
        &self,
        iterable: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        if matches!(
            &iterable.kind,
            ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(name) if name == "range")
        ) {
            return Some(Type::named("int64"));
        }

        if let ExprKind::Call { callee, args } = &iterable.kind {
            if let ExprKind::Name(name) = &callee.kind {
                let builtin_loop_form = !self.program.functions.contains_key(name)
                    && !self.program.classes.contains_key(name)
                    && !self.program.enums.contains_key(name);
                if builtin_loop_form && name == "enumerate" && matches!(args.len(), 1 | 2) {
                    let element_ty = self.infer_lockstep_element_type(&args[0].value, scope)?;
                    return Some(Type::Tuple(vec![Type::named("int64"), element_ty]));
                }
                if builtin_loop_form && name == "zip" && args.len() == 2 {
                    return Some(Type::Tuple(
                        args.iter()
                            .map(|arg| self.infer_lockstep_element_type(&arg.value, scope))
                            .collect::<Option<Vec<_>>>()?,
                    ));
                }
            }
        }

        let iterable_ty = self.infer_expr_type(iterable, scope)?;
        match base_type_name(&iterable_ty) {
            "fixed" => iterable_ty
                .as_fixed_array()
                .map(|(element, _)| element.clone()),
            "Queue" | "list" | "set" => iterable_ty.type_arguments().first().cloned(),
            _ => None,
        }
    }

    fn infer_lockstep_element_type(
        &self,
        iterable: &Expr,
        scope: &BTreeMap<String, BindingInfo>,
    ) -> Option<Type> {
        let iterable_ty = self.infer_expr_type(iterable, scope)?;
        matches!(base_type_name(&iterable_ty), "list" | "set")
            .then(|| iterable_ty.type_arguments().first().cloned())
            .flatten()
    }

    #[cfg(test)]
    fn match_binding_type(
        &self,
        scrutinee_type: Option<&Type>,
        enum_name: Option<&str>,
        variant_name: &str,
    ) -> Option<Type> {
        self.match_binding_types(scrutinee_type, enum_name, variant_name)
            .into_iter()
            .next()
    }

    fn match_binding_types(
        &self,
        scrutinee_type: Option<&Type>,
        enum_name: Option<&str>,
        variant_name: &str,
    ) -> Vec<Type> {
        if let Some(ty) = scrutinee_type {
            match (base_type_name(ty), variant_name) {
                ("Lookup", "Found") | ("Poll", "Ready") => {
                    return ty.type_arguments().first().cloned().into_iter().collect()
                }
                ("Result", "Ok") => {
                    return ty.type_arguments().first().cloned().into_iter().collect()
                }
                ("Result", "Err") => {
                    return ty.type_arguments().get(1).cloned().into_iter().collect()
                }
                ("SendError", "Closed" | "Cancelled") => {
                    return ty.type_arguments().first().cloned().into_iter().collect()
                }
                _ => {}
            }
        }

        let Some(enum_name) = enum_name.or_else(|| scrutinee_type.map(base_type_name)) else {
            return Vec::new();
        };
        let Some(info) = self.resolve_named_enum_info(enum_name) else {
            return Vec::new();
        };
        let Some(variant) = info.variants.get(variant_name) else {
            return Vec::new();
        };
        let substitutions = scrutinee_type
            .map(TypeExt::type_arguments)
            .unwrap_or_default()
            .iter()
            .cloned()
            .zip(info.decl.type_params.iter().cloned())
            .map(|(ty, name)| (name, ty))
            .collect();
        variant
            .payloads
            .iter()
            .map(|payload| crate::sema::substitute_type(&payload.ty, &substitutions))
            .collect()
    }

    /// Appends the checker's narrowing fact to a hover when this use reads a
    /// union place through an `is None` / `is not None` refinement.
    fn narrowed_hover(&self, expr: &Expr, hover: String) -> String {
        match self.program.narrowed_read(
            &self.program.module_name,
            expr.span,
            &crate::sema::narrowed_read_place(expr),
        ) {
            Some(read) => format!(
                "{hover}\n\nNarrowed to `{}` from `{}` at this use.",
                read.member_type, read.union_type
            ),
            None => hover,
        }
    }

    fn push_occurrence(
        &mut self,
        range: AnalysisRange,
        hover: String,
        definition: Option<AnalysisRange>,
    ) {
        // Derived implementations are compiler-written source with no place
        // in the editor's file.
        let generated =
            |range: &AnalysisRange| range.line + 1 >= crate::sema::GENERATED_LINE_OFFSET;
        // The declarations behind an `extern "C" union` take the place of
        // its `union` word, each at a column no written code reaches.
        let stride = crate::diag::GENERATED_COLUMN_STRIDE;
        if generated(&range) || range.start_character >= stride {
            return;
        }
        let definition =
            definition
                .filter(|definition| !generated(definition))
                .map(|mut definition| {
                    if definition.start_character >= stride {
                        definition.start_character %= stride;
                        definition.end_character = definition.start_character + "union".len();
                    }
                    definition
                });
        self.output.occurrences.push(AnalysisOccurrence {
            line: range.line,
            start_character: range.start_character,
            end_character: range.end_character,
            hover,
            definition,
        });
    }

    fn insert_scope_binding(
        &self,
        name: &str,
        ty: Type,
        line: usize,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        let definition = self
            .find_identifier_range(line, name)
            .unwrap_or(AnalysisRange {
                file_path: self.current_source_path(),
                line: line.saturating_sub(1),
                start_character: 0,
                end_character: name.len(),
            });
        let hover = format_value_hover(kind, name, &ty);
        scope.insert(
            name.to_string(),
            BindingInfo {
                ty,
                trait_bounds: Vec::new(),
                definition,
                hover,
            },
        );
    }

    fn insert_scope_target(
        &self,
        target: &crate::ast::BindingTarget,
        ty: &Type,
        line: usize,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        match (target, ty) {
            (crate::ast::BindingTarget::Name { name, .. }, ty) => {
                self.insert_scope_binding(name, ty.clone(), line, kind, scope)
            }
            (crate::ast::BindingTarget::Tuple { elements, .. }, Type::Tuple(element_types)) => {
                for (element, element_ty) in tuple_target_element_types(elements, element_types) {
                    self.insert_scope_target(&element, &element_ty, line, kind, scope);
                }
            }
            _ => {}
        }
    }

    fn insert_scope_target_exact(
        &self,
        target: &crate::ast::BindingTarget,
        ty: &Type,
        kind: &str,
        scope: &mut BTreeMap<String, BindingInfo>,
    ) {
        match (target, ty) {
            (crate::ast::BindingTarget::Name { name, span }, ty) => {
                let definition =
                    range_from_span_with_path(*span, name.len(), self.current_source_path());
                scope.insert(
                    name.clone(),
                    BindingInfo {
                        ty: ty.clone(),
                        trait_bounds: Vec::new(),
                        definition,
                        hover: format_value_hover(kind, name, ty),
                    },
                );
            }
            (crate::ast::BindingTarget::Tuple { elements, .. }, Type::Tuple(element_types)) => {
                for (element, element_ty) in tuple_target_element_types(elements, element_types) {
                    self.insert_scope_target_exact(&element, &element_ty, kind, scope);
                }
            }
            _ => {}
        }
    }

    fn find_identifier_range(&self, line_number: usize, name: &str) -> Option<AnalysisRange> {
        let line_index = line_number.checked_sub(1)?;
        let text = *self.source_lines.get(line_index)?;
        find_identifier_in_line(text, name).map(|(start, end)| AnalysisRange {
            file_path: self.current_source_path(),
            line: line_index,
            start_character: start,
            end_character: end,
        })
    }

    fn find_match_enum_range(&self, line_number: usize, enum_name: &str) -> Option<AnalysisRange> {
        let line_index = line_number.checked_sub(1)?;
        let text = *self.source_lines.get(line_index)?;
        text.find(enum_name).map(|start| AnalysisRange {
            file_path: self.current_source_path(),
            line: line_index,
            start_character: start,
            end_character: start + enum_name.len(),
        })
    }

    fn find_match_variant_range(
        &self,
        line_number: usize,
        variant: &VariantPattern,
    ) -> Option<AnalysisRange> {
        let line_index = line_number.checked_sub(1)?;
        let text = *self.source_lines.get(line_index)?;
        let token = variant
            .enum_name
            .as_ref()
            .map(|enum_name| format!("{}.{}", enum_name, variant.variant_name))
            .unwrap_or_else(|| variant.variant_name.clone());
        let start = text.find(&token)?;
        let variant_start = start + token.len().saturating_sub(variant.variant_name.len());
        Some(AnalysisRange {
            file_path: self.current_source_path(),
            line: line_index,
            start_character: variant_start,
            end_character: variant_start + variant.variant_name.len(),
        })
    }
}

fn infer_builtin_variant_call<F>(
    enum_name: &str,
    variant_name: &str,
    args: &[crate::ast::Argument],
    infer_arg: F,
) -> Option<Type>
where
    F: Fn(&Expr) -> Option<Type>,
{
    match (enum_name, variant_name) {
        ("Lookup", "Found") => Some(Type::Named(
            "Lookup".to_string(),
            vec![args
                .first()
                .and_then(|arg| infer_arg(&arg.value))
                .unwrap_or(Type::Unit)],
        )),
        ("Lookup", "Missing") => Some(Type::Named("Lookup".to_string(), vec![Type::Unit])),
        ("Poll", "Ready") => Some(Type::Named(
            "Poll".to_string(),
            vec![args
                .first()
                .and_then(|arg| infer_arg(&arg.value))
                .unwrap_or(Type::Unit)],
        )),
        ("Poll", "Unavailable") => Some(Type::Named("Poll".to_string(), vec![Type::Unit])),
        ("Result", "Ok") => Some(Type::Named(
            "Result".to_string(),
            vec![
                args.first()
                    .and_then(|arg| infer_arg(&arg.value))
                    .unwrap_or(Type::Unit),
                Type::Unit,
            ],
        )),
        ("Result", "Err") => Some(Type::Named(
            "Result".to_string(),
            vec![
                Type::Unit,
                args.first()
                    .and_then(|arg| infer_arg(&arg.value))
                    .unwrap_or(Type::Unit),
            ],
        )),
        ("SendError", "Closed" | "Cancelled") => Some(Type::Named(
            "SendError".to_string(),
            vec![args
                .first()
                .and_then(|arg| infer_arg(&arg.value))
                .unwrap_or(Type::Unit)],
        )),
        _ => None,
    }
}

fn storage_symbol_kind(decl: &crate::ast::ConstantDecl) -> &'static str {
    if decl.mutable {
        "variable"
    } else {
        "constant"
    }
}

fn symbols_from_module(module: &Module, source: &str) -> Vec<AnalysisSymbol> {
    let lines = source.lines().collect::<Vec<_>>();
    let symbol =
        |name: &str, kind: &str, detail: String, span: Span, children: Vec<AnalysisSymbol>| {
            let line = lines.get(span.line.saturating_sub(1)).copied();
            let range = declared_name_range(line, span, name, None);
            AnalysisSymbol {
                name: name.to_string(),
                kind: kind.to_string(),
                detail,
                line: range.line,
                start_character: range.start_character,
                end_character: range.end_character,
                children,
            }
        };
    let method_symbols = |methods: &[FunctionDecl], kind: fn(&FunctionDecl) -> &'static str| {
        methods
            .iter()
            .filter(|method| !method.name.ends_with(crate::ast::PROPERTY_SETTER_SUFFIX))
            .map(|method| {
                symbol(
                    &method.name,
                    kind(method),
                    format_decl_return(method),
                    method.span,
                    Vec::new(),
                )
            })
            .collect::<Vec<_>>()
    };
    let mut symbols = module
        .constants
        .iter()
        .map(|constant| {
            symbol(
                &constant.name,
                storage_symbol_kind(constant),
                constant
                    .annotation
                    .as_ref()
                    .map(|ty| lower_type_ref(ty).to_string())
                    .unwrap_or_else(|| "inferred".to_string()),
                constant.span,
                Vec::new(),
            )
        })
        .collect::<Vec<_>>();
    for item in &module.items {
        // The declarations the parser wrote for a union are not the
        // user's to see.
        let span = match item {
            Item::Class(class) => Some(class.span),
            Item::ExternFunction(function) => Some(function.span),
            _ => None,
        };
        let hidden = matches!(item, Item::Class(class) if crate::ast::c_union_of_members_class(&class.name).is_some());
        if hidden || span.is_some_and(|span| span.column >= crate::diag::GENERATED_COLUMN_STRIDE) {
            continue;
        }
        match item {
            Item::TypeAlias(alias) => symbols.push(symbol(
                &alias.name,
                "type",
                String::new(),
                alias.span,
                Vec::new(),
            )),
            Item::Class(class_decl) => {
                // A union lists its members, which another class holds.
                let members = class_decl.c_union.as_ref().and_then(|holder| {
                    module.items.iter().find_map(|item| match item {
                        Item::Class(class) if class.name == *holder => Some(class),
                        _ => None,
                    })
                });
                let mut children = members
                    .unwrap_or(class_decl)
                    .fields
                    .iter()
                    .map(|field| {
                        symbol(
                            &field.name,
                            "field",
                            lower_type_ref(&field.ty).to_string(),
                            field.span,
                            Vec::new(),
                        )
                    })
                    .collect::<Vec<_>>();
                if members.is_none() {
                    children.extend(method_symbols(&class_decl.methods, method_kind));
                }
                symbols.push(symbol(
                    &class_decl.name,
                    "class",
                    String::new(),
                    class_decl.span,
                    children,
                ));
            }
            Item::Enum(enum_decl) => {
                let children = enum_decl
                    .variants
                    .iter()
                    .map(|variant| {
                        symbol(
                            &variant.name,
                            "variant",
                            variant
                                .payloads
                                .iter()
                                .map(|payload| lower_type_ref(&payload.ty).to_string())
                                .collect::<Vec<_>>()
                                .join(", "),
                            variant.span,
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(symbol(
                    &enum_decl.name,
                    "enum",
                    String::new(),
                    enum_decl.span,
                    children,
                ));
            }
            Item::Function(function_decl) => symbols.push(symbol(
                &function_decl.name,
                "function",
                format_decl_return(function_decl),
                function_decl.span,
                Vec::new(),
            )),
            Item::ExternFunction(function_decl) => symbols.push(symbol(
                &function_decl.name,
                "function",
                format!(
                    "extern \"{}\" -> {}{}",
                    function_decl.abi,
                    lower_type_ref(&function_decl.return_type),
                    function_decl.blocking_suffix()
                ),
                function_decl.name_span,
                Vec::new(),
            )),
            Item::ExternOpaqueClass(class_decl) => symbols.push(symbol(
                &class_decl.name,
                "class",
                format!("extern \"{}\" opaque", class_decl.abi),
                class_decl.name_span,
                Vec::new(),
            )),
            Item::Trait(trait_decl) => symbols.push(symbol(
                &trait_decl.name,
                "trait",
                String::new(),
                trait_decl.span,
                method_symbols(&trait_decl.methods, |_| "method"),
            )),
            Item::Impl(_) => {}
        }
    }
    symbols
}

/// The range of a declared `name`. A declaration span starts at its keyword,
/// such as `def` or `class`, so the name is the first matching identifier
/// from there on the same line.
fn declared_name_range(
    line: Option<&str>,
    span: Span,
    name: &str,
    file_path: Option<String>,
) -> AnalysisRange {
    let mut range = range_from_span_with_path(span, name.len(), file_path);
    let keyword_start = range.start_character;
    if let Some((start, end)) = line
        .and_then(|line| line.get(keyword_start..))
        .and_then(|rest| find_identifier_in_line(rest, name))
    {
        range.start_character = keyword_start + start;
        range.end_character = keyword_start + end;
    }
    range
}

fn analysis_diagnostic(error: &Diagnostic) -> AnalysisDiagnostic {
    let (line, start_character) = error
        .span
        .map(|span| (span.line.saturating_sub(1), span.column.saturating_sub(1)))
        .unwrap_or((0, 0));
    AnalysisDiagnostic {
        file_path: error.render_path.clone(),
        code: error.code.clone(),
        line,
        start_character,
        end_character: start_character + 1,
        message: error.message.clone(),
        severity: match error.severity {
            crate::diag::DiagnosticSeverity::Error => 1,
            crate::diag::DiagnosticSeverity::Warning => 2,
            crate::diag::DiagnosticSeverity::Information => 3,
            crate::diag::DiagnosticSeverity::Hint => 4,
        },
        secondary_spans: error
            .secondary_spans
            .iter()
            .map(|secondary| AnalysisDiagnosticSpan {
                line: secondary.span.line.saturating_sub(1),
                start_character: secondary.span.column.saturating_sub(1),
                end_character: secondary.span.column,
                label: secondary.label.clone(),
            })
            .collect(),
        notes: error.notes.clone(),
        help: error.help.clone(),
        edits: error
            .edits
            .iter()
            .map(|edit| AnalysisDiagnosticEdit {
                end_line: (edit.start.line != edit.end.line)
                    .then(|| edit.end.line.saturating_sub(1)),
                line: edit.start.line.saturating_sub(1),
                start_character: edit.start.column.saturating_sub(1),
                end_character: edit.end.column.saturating_sub(1),
                replacement: edit.replacement.clone(),
                applicability: edit.applicability.clone(),
            })
            .collect(),
        call_frames: error
            .call_frames
            .iter()
            .map(|frame| AnalysisRuntimeCallFrame {
                function: frame.function.clone(),
                span: analysis_frame_span(&frame.span),
            })
            .collect(),
        task_ancestry: error
            .task_ancestry
            .iter()
            .map(|frame| AnalysisRuntimeTaskFrame {
                task_function: frame.task_function.clone(),
                task_entry_span: analysis_frame_span(&frame.task_entry_span),
                parent_function: frame.parent_function.clone(),
                spawn_span: analysis_frame_span(&frame.spawn_span),
            })
            .collect(),
    }
}

fn analysis_frame_span(span: &RuntimeSourceSpan) -> AnalysisFrameSpan {
    AnalysisFrameSpan {
        file_path: span.path.clone(),
        line: span.start.line.saturating_sub(1),
        start_character: span.start.column.saturating_sub(1),
        end_character: span.end.column.saturating_sub(1),
    }
}

fn range_from_span(span: Span, len: usize) -> AnalysisRange {
    AnalysisRange {
        file_path: None,
        line: span.line.saturating_sub(1),
        start_character: span.column.saturating_sub(1),
        end_character: span.column.saturating_sub(1) + len,
    }
}

/// Each tuple pattern element with the type it matches. A rest element
/// matches the tuple of the positions it covers.
fn tuple_pattern_element_types<'a>(
    elements: &'a [Pattern],
    expected_type: Option<&Type>,
) -> Vec<(&'a Pattern, Option<Type>)> {
    let element_types = match expected_type {
        Some(Type::Tuple(types)) => types.as_slice(),
        _ => &[],
    };
    let is_rest = elements.iter().map(Pattern::is_rest).collect::<Vec<_>>();
    match crate::ast::rest_element_ranges(&is_rest, element_types.len()) {
        Some(ranges) => elements
            .iter()
            .zip(ranges)
            .map(|(element, range)| {
                let ty = if element.is_rest() {
                    Type::Tuple(element_types[range].to_vec())
                } else {
                    element_types[range.start].clone()
                };
                (element, Some(ty))
            })
            .collect(),
        None => elements.iter().map(|element| (element, None)).collect(),
    }
}

/// Each tuple target element with the type it binds. A named rest target
/// becomes a plain name bound to the tuple of the positions it covers; `*_`
/// binds nothing.
fn tuple_target_element_types(
    elements: &[crate::ast::BindingTarget],
    element_types: &[Type],
) -> Vec<(crate::ast::BindingTarget, Type)> {
    let is_rest = elements
        .iter()
        .map(crate::ast::BindingTarget::is_rest)
        .collect::<Vec<_>>();
    let Some(ranges) = crate::ast::rest_element_ranges(&is_rest, element_types.len()) else {
        return Vec::new();
    };
    elements
        .iter()
        .zip(ranges)
        .filter_map(|(element, range)| match element {
            crate::ast::BindingTarget::Rest { name, .. } if name == "_" => None,
            crate::ast::BindingTarget::Rest { name, span } => Some((
                crate::ast::BindingTarget::Name {
                    name: name.clone(),
                    span: Span::new(span.line, span.column + 1),
                },
                Type::Tuple(element_types[range].to_vec()),
            )),
            element => Some((element.clone(), element_types[range.start].clone())),
        })
        .collect()
}

fn range_from_span_with_path(span: Span, len: usize, file_path: Option<String>) -> AnalysisRange {
    AnalysisRange {
        file_path,
        line: span.line.saturating_sub(1),
        start_character: span.column.saturating_sub(1),
        end_character: span.column.saturating_sub(1) + len,
    }
}

/// Finds `name` as the binding of the `with` item that starts `item`: the
/// identifier after `as`, or a leading `name =`.
fn find_with_item_binding(item: &str, name: &str) -> Option<(usize, usize)> {
    let head = item.strip_prefix("with").unwrap_or(item);
    let leading = item.len() - head.trim_start().len();
    if head.trim_start().starts_with(name) {
        let rest = head.trim_start()[name.len()..].trim_start();
        if rest.starts_with('=') && !rest.starts_with("==") {
            return Some((leading, leading + name.len()));
        }
    }
    let mut search_from = 0;
    while let Some((start, end)) = find_identifier_in_line(&item[search_from..], name) {
        let (start, end) = (search_from + start, search_from + end);
        if item[..start].trim_end().ends_with(" as") {
            return Some((start, end));
        }
        search_from = end;
    }
    None
}

fn find_identifier_in_line(line: &str, name: &str) -> Option<(usize, usize)> {
    let mut search_from = 0;
    while let Some(offset) = line[search_from..].find(name) {
        let start = search_from + offset;
        let end = start + name.len();
        let before_ok = start == 0
            || !line[..start]
                .chars()
                .next_back()
                .map(is_identifier_continue)
                .unwrap_or(false);
        let after_ok = end == line.len()
            || !line[end..]
                .chars()
                .next()
                .map(is_identifier_continue)
                .unwrap_or(false);
        if before_ok && after_ok {
            return Some((start, end));
        }
        search_from = end;
    }
    None
}

fn is_identifier_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn lower_type_ref(ty: &TypeRef) -> Type {
    match &ty.kind {
        crate::ast::TypeRefKind::Union(members) => Type::normalize_union(
            members.iter().map(lower_type_ref).collect(),
            "<main>",
            &BTreeMap::new(),
        )
        .unwrap_or_else(|_| Type::named("Unknown")),
        crate::ast::TypeRefKind::Callable {
            task,
            call_kind,
            signature,
        } => lower_callable_type_ref(*task, *call_kind, lower_type_ref(signature)),
        crate::ast::TypeRefKind::Tuple(elements) => {
            Type::Tuple(elements.iter().map(lower_type_ref).collect())
        }
        crate::ast::TypeRefKind::Function {
            params,
            return_type,
            view_return,
        } => {
            let params = params
                .iter()
                .map(|param| FunctionParamContract {
                    keyword_only: param.keyword_only,
                    name: param.name.clone().unwrap_or_default(),
                    ty: lower_type_ref(&param.ty),
                    passing: resolve_param_passing(param.mode),
                    has_default: param.has_default,
                })
                .collect::<Vec<_>>();
            let return_type = crate::sema::wrap_returned_view(
                &params,
                lower_type_ref(return_type),
                view_return.as_ref(),
            );
            Type::Function {
                params,
                return_type: Box::new(return_type),
            }
        }
        crate::ast::TypeRefKind::Named { name, args } if name == "None" => Type::Unit,
        crate::ast::TypeRefKind::Named { name, args } => {
            let name = match name.as_str() {
                "str" => "str",
                "int" => "int64",
                name => name,
            };
            Type::Named(name.to_string(), args.iter().map(lower_type_ref).collect())
        }
    }
}

fn base_type_name(ty: &Type) -> &str {
    match ty {
        Type::Union(_) => "union",
        Type::Unit => "None",
        Type::ReturnedView(_) => "view",
        Type::Module(name) => name.as_str(),
        Type::TypeParam(name) => name.as_str(),
        Type::Tuple(_) => "tuple",
        Type::Function { .. } => "function",
        Type::Closure { .. } => "closure",
        Type::Callable(callable) => {
            if callable.task {
                "TaskCallable"
            } else {
                "Callable"
            }
        }
        Type::Named(name, _) => name.as_str(),
    }
}

pub(crate) fn expression_start_span(expr: &Expr) -> Span {
    let leftmost_child = match &expr.kind {
        ExprKind::Membership { value, .. } => Some(value.as_ref()),
        ExprKind::CompareChain { first, .. } => Some(first.as_ref()),
        ExprKind::Member { object, .. }
        | ExprKind::Specialize { expr: object, .. }
        | ExprKind::Cast { expr: object, .. }
        | ExprKind::Try(object)
        | ExprKind::Group(object)
        | ExprKind::Unary { expr: object, .. }
        | ExprKind::IsNone { value: object, .. } => Some(object.as_ref()),
        ExprKind::Call { callee, .. } => Some(callee.as_ref()),
        ExprKind::Binary { left, .. } => Some(left.as_ref()),
        ExprKind::Conditional { then_expr, .. } => Some(then_expr.as_ref()),
        ExprKind::Index { object, .. } | ExprKind::Slice { object, .. } => Some(object.as_ref()),
        _ => None,
    };
    leftmost_child
        .map(|child| span_min(expr.span, expression_start_span(child)))
        .unwrap_or(expr.span)
}

fn span_min(left: Span, right: Span) -> Span {
    if (right.line, right.column) < (left.line, left.column) {
        right
    } else {
        left
    }
}

fn expression_contains_position(expr: &Expr, line: usize, character: usize) -> bool {
    let starts_before_position =
        expr.span.line < line || (expr.span.line == line && expr.span.column <= character + 1);
    starts_before_position && line <= expression_end_line(expr)
}

fn position_is_before_span(line: usize, character: usize, span: Span) -> bool {
    line < span.line || (line == span.line && character + 1 < span.column)
}

fn expression_end_line(expr: &Expr) -> usize {
    let child_end = match &expr.kind {
        ExprKind::Membership {
            value, container, ..
        } => expression_end_line(value).max(expression_end_line(container)),
        ExprKind::CompareChain { first, links } => links
            .iter()
            .map(|link| expression_end_line(&link.operand))
            .fold(expression_end_line(first), usize::max),
        ExprKind::Member { object, .. }
        | ExprKind::Specialize { expr: object, .. }
        | ExprKind::Cast { expr: object, .. }
        | ExprKind::Unary { expr: object, .. }
        | ExprKind::IsNone { value: object, .. }
        | ExprKind::Try(object)
        | ExprKind::Group(object) => expression_end_line(object),
        ExprKind::Lambda { body, .. } => match body {
            crate::ast::ClosureBody::Expression(value) => expression_end_line(value),
            crate::ast::ClosureBody::Function { statements, .. } => statements
                .last()
                .map(stmt_end_line)
                .unwrap_or(expr.span.line),
        },
        ExprKind::Call { callee, args } => args
            .iter()
            .map(|arg| expression_end_line(&arg.value))
            .fold(expression_end_line(callee), usize::max),
        ExprKind::FString(parts) => parts
            .iter()
            .filter_map(|part| match part {
                crate::ast::FormatPart::Expr(part_expr)
                | crate::ast::FormatPart::Formatted {
                    expr: part_expr, ..
                } => Some(expression_end_line(part_expr)),
                crate::ast::FormatPart::Literal(_) => None,
            })
            .fold(expr.span.line, usize::max),
        ExprKind::Binary { left, right, .. } => {
            expression_end_line(left).max(expression_end_line(right))
        }
        ExprKind::Conditional {
            then_expr,
            condition,
            else_expr,
        } => expression_end_line(then_expr)
            .max(expression_end_line(condition))
            .max(expression_end_line(else_expr)),
        ExprKind::Tuple(elements) | ExprKind::List(elements) | ExprKind::Set(elements) => elements
            .iter()
            .map(expression_end_line)
            .fold(expr.span.line, usize::max),
        ExprKind::Map(entries) => entries
            .iter()
            .map(|entry| expression_end_line(&entry.key).max(expression_end_line(&entry.value)))
            .fold(expr.span.line, usize::max),
        ExprKind::Comprehension { output, clauses } => {
            let output_end = match output {
                ComprehensionOutput::List(value)
                | ComprehensionOutput::Set(value)
                | ComprehensionOutput::Generator(value) => expression_end_line(value),
                ComprehensionOutput::Map { key, value } => {
                    expression_end_line(key).max(expression_end_line(value))
                }
            };
            clauses.iter().fold(output_end, |end, clause| {
                clause
                    .filters
                    .iter()
                    .map(expression_end_line)
                    .fold(end.max(expression_end_line(&clause.iterable)), usize::max)
            })
        }
        ExprKind::Index { object, index } => {
            expression_end_line(object).max(expression_end_line(index))
        }
        ExprKind::Slice {
            object,
            start,
            end,
            colon_span,
        } => {
            let mut end_line = expression_end_line(object).max(colon_span.line);
            if let Some(start) = start {
                end_line = end_line.max(expression_end_line(start));
            }
            if let Some(end) = end {
                end_line = end_line.max(expression_end_line(end));
            }
            end_line
        }
        ExprKind::Match {
            scrutinee, arms, ..
        } => arms
            .iter()
            .map(|arm| {
                arm.guard
                    .as_ref()
                    .map(expression_end_line)
                    .unwrap_or(arm.span.line)
                    .max(expression_end_line(&arm.value))
            })
            .fold(expression_end_line(scrutinee), usize::max),
        ExprKind::Name(_)
        | ExprKind::Int(_)
        | ExprKind::DurationNanos(_)
        | ExprKind::BuiltinOmitted
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_) => expr.span.line,
    };
    expr.span.line.max(child_end)
}

fn analysis_is_integer_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Group(inner) => analysis_is_integer_literal(inner),
        ExprKind::Unary {
            op: crate::ast::UnaryOp::Neg,
            expr: inner,
        } => matches!(inner.kind, ExprKind::Int(_)),
        _ => false,
    }
}

fn analysis_is_float_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Float(_) => true,
        ExprKind::Group(inner) => analysis_is_float_literal(inner),
        _ => false,
    }
}

fn analysis_type_contains_unknown(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if name == "Unknown")
        || matches!(ty, Type::Named(_, args) if args.iter().any(analysis_type_contains_unknown))
        || matches!(ty, Type::Tuple(elements) if elements.iter().any(analysis_type_contains_unknown))
        || matches!(
            ty,
            Type::Function {
                params,
                return_type,
                ..
            } if params
                .iter()
                .any(|param| analysis_type_contains_unknown(&param.ty))
                || analysis_type_contains_unknown(return_type)
        )
        || matches!(
            ty,
            Type::Closure {
                params,
                return_type,
                captures,
                ..
            } if params
                .iter()
                .any(|param| analysis_type_contains_unknown(&param.ty))
                || analysis_type_contains_unknown(return_type)
                || captures
                    .iter()
                    .any(|capture| analysis_type_contains_unknown(&capture.ty))
        )
}

fn analysis_is_numeric_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Named(name, args)
            if args.is_empty()
                && matches!(
                    name.as_str(),
                    "int8"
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

fn analysis_is_float_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Named(name, args)
            if args.is_empty() && matches!(name.as_str(), "float32" | "float64")
    )
}

trait TypeExt {
    fn type_arguments(&self) -> &[Type];
}

impl TypeExt for Type {
    fn type_arguments(&self) -> &[Type] {
        match self {
            Type::Union(_) => &[],
            Type::Unit => &[],
            Type::ReturnedView(_) => &[],
            Type::Module(_) => &[],
            Type::TypeParam(_) => &[],
            Type::Tuple(elements) => elements.as_slice(),
            Type::Function { .. } => &[],
            Type::Closure { .. } | Type::Callable(_) => &[],
            Type::Named(_, args) => args.as_slice(),
        }
    }
}

fn format_value_hover(kind: &str, name: &str, ty: &Type) -> String {
    format!("```aura\n{} {}: {}\n```", kind, name, ty)
}

fn view_source_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        ExprKind::Group(inner)
        | ExprKind::Member { object: inner, .. }
        | ExprKind::Index { object: inner, .. }
        | ExprKind::Slice { object: inner, .. } => view_source_root(inner),
        _ => None,
    }
}

/// A slice endpoint as written, when it is a literal or a name.
fn render_slice_endpoint(endpoint: Option<&Expr>) -> Option<String> {
    let Some(endpoint) = endpoint else {
        return Some(String::new());
    };
    match &endpoint.kind {
        ExprKind::Int(value) => Some(value.to_string()),
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Unary {
            op: crate::ast::UnaryOp::Neg,
            expr,
        } => render_slice_endpoint(Some(expr)).map(|inner| format!("-{inner}")),
        _ => None,
    }
}

fn render_view_source(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Group(inner) => render_view_source(inner),
        ExprKind::Member { object, field } => {
            Some(format!("{}.{}", render_view_source(object)?, field))
        }
        ExprKind::Index { object, index } => {
            let ExprKind::Int(index) = index.kind else {
                return None;
            };
            Some(format!("{}[{index}]", render_view_source(object)?))
        }
        ExprKind::Slice {
            object, start, end, ..
        } => {
            let object = render_view_source(object)?;
            match (
                render_slice_endpoint(start.as_deref()),
                render_slice_endpoint(end.as_deref()),
            ) {
                (Some(start), Some(end)) => Some(format!("{object}[{start}:{end}]")),
                _ => Some(format!("{object}[..]")),
            }
        }
        _ => None,
    }
}

fn format_decl_return(function_decl: &FunctionDecl) -> String {
    let ty = lower_type_ref(&function_decl.return_type);
    match &function_decl.view_return {
        Some(view_return) => format!(
            "view {}{} from {}",
            if view_return.mutable { "mut " } else { "" },
            ty,
            view_return.origin
        ),
        None => ty.to_string(),
    }
}

fn format_param_hover(param: &Param, ty: &Type) -> String {
    let mode = match param.mode {
        ParamMode::Default => "",
        ParamMode::Own => "own ",
        ParamMode::BorrowMut => "mut ",
    };
    format!("```aura\nparam {}: {}{}\n```", param.name, mode, ty)
}

fn format_lambda_param_hover(param: &LambdaParam, ty: &Type) -> String {
    let mode = match param.mode {
        ParamMode::Default => "",
        ParamMode::Own => "own ",
        ParamMode::BorrowMut => "mut ",
    };
    format!("```aura\nparam {}: {}{}\n```", param.name, mode, ty)
}

fn format_param_decl(param: &Param) -> String {
    let mode = match param.mode {
        ParamMode::Default => String::new(),
        ParamMode::Own => "own ".to_string(),
        ParamMode::BorrowMut => "mut ".to_string(),
    };
    let default = if param.default.is_some() {
        " = ..."
    } else {
        ""
    };
    format!(
        "{}: {}{}{}",
        param.name,
        mode,
        lower_type_ref(&param.ty),
        default
    )
}

fn append_alias_target(
    hover: String,
    local_name: &str,
    module_name: &str,
    target_name: &str,
) -> String {
    if local_name == target_name {
        hover
    } else {
        format!("{hover}\n\nAlias `{local_name}` for `{module_name}.{target_name}`.")
    }
}

fn is_decorator_generated(name: &str) -> bool {
    name.starts_with(crate::sema::UNDECORATED_PREFIX)
        || name.starts_with(crate::sema::DECORATED_PREFIX)
}

fn is_generated_binding(name: &str) -> bool {
    name.contains(' ') || is_decorator_generated(name)
}

fn format_function_hover(function_decl: &FunctionDecl) -> String {
    let params = function_decl
        .params
        .iter()
        .map(format_param_decl)
        .collect::<Vec<_>>()
        .join(", ");
    // A decorated function shows its decorators above its signature.
    let decorators = function_decl
        .decorators
        .iter()
        .map(|decorator| format!("{}\n", decorator.text))
        .collect::<String>();
    with_doc(
        format!(
            "```aura\n{decorators}function {}({}) -> {}\n```",
            function_decl.name,
            params,
            format_decl_return(function_decl)
        ),
        function_decl.doc.as_ref(),
    )
}

fn format_extern_function_hover(function_decl: &crate::ast::ExternFunctionDecl) -> String {
    let params = function_decl
        .params
        .iter()
        .map(format_param_decl)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "```aura\nextern \"{}\" function {}({}) -> {}{}\n```",
        function_decl.abi,
        function_decl.name,
        params,
        lower_type_ref(&function_decl.return_type),
        function_decl.blocking_suffix()
    )
}

fn format_extern_opaque_hover(handle_decl: &crate::ast::ExternOpaqueClassDecl) -> String {
    let drop = handle_decl
        .drop
        .as_ref()
        .map(|(function, _)| format!(" drop {function}"))
        .unwrap_or_default();
    format!(
        "```aura\nextern \"{}\" opaque class {}{drop}\n```",
        handle_decl.abi, handle_decl.name
    )
}

fn format_method_hover(method_decl: &FunctionDecl) -> String {
    format_method_hover_with_doc(method_decl, method_decl.doc.as_ref())
}

fn format_method_hover_with_doc(method_decl: &FunctionDecl, doc: Option<&DocString>) -> String {
    if method_decl.property.is_some() {
        return with_doc(
            format!(
                "```aura\nproperty {}: {}\n```",
                method_decl.name,
                format_decl_return(method_decl)
            ),
            doc,
        );
    }
    let params = method_decl
        .receiver
        .map(canonical_receiver_spelling)
        .into_iter()
        .map(str::to_string)
        .chain(method_decl.params.iter().map(format_param_decl))
        .collect::<Vec<_>>()
        .join(", ");
    let name = method_source_name(&method_decl.name);
    let signature = format!(
        "method {name}({params}) -> {}",
        format_decl_return(method_decl)
    );
    let signature = if name != method_decl.name {
        format!("@{name}.setter\n{signature}")
    } else {
        api_docs::decorated_signature(method_decl, &signature)
    };
    with_doc(format!("```aura\n{signature}\n```"), doc)
}

/// `Name[T: Bound, U] = target` for an alias declaration; the target is the
/// checker's expanded type rather than the written spelling (Q12).
fn format_alias_signature(alias: &AliasInfo) -> String {
    let mut signature = alias.decl.name.clone();
    if !alias.decl.type_params.is_empty() {
        let params = alias
            .decl
            .type_params
            .iter()
            .map(|param| match alias.decl.type_param_bounds.get(param) {
                Some(bounds) if !bounds.is_empty() => format!(
                    "{param}: {}",
                    bounds
                        .iter()
                        .map(|bound| lower_type_ref(bound).to_string())
                        .collect::<Vec<_>>()
                        .join(" + ")
                ),
                _ => param.clone(),
            })
            .collect::<Vec<_>>();
        signature.push('[');
        signature.push_str(&params.join(", "));
        signature.push(']');
    }
    format!("{signature} = {}", alias.target)
}

fn format_alias_hover(alias: &AliasInfo) -> String {
    format!("```aura\ntype {}\n```", format_alias_signature(alias))
}

fn format_alias_detail(alias: &AliasInfo) -> String {
    format!("type {}", format_alias_signature(alias))
}

fn format_class_hover(class_info: &ClassInfo) -> String {
    if !class_info.decl.layout_controls.is_default() {
        return systems_data::layout_hover(&class_info.decl);
    }
    if let Some(constructor) = class_info.builtin_constructor() {
        return match constructor {
            BuiltinClassConstructor::RandomRng => format!(
                "```aura\nclass Rng(seed: int64)\n```\n{}",
                constructor.docs()
            ),
        };
    }
    let mut fields = class_info
        .fields
        .iter()
        .map(|(name, field)| format!("{}: {}", name, field.ty))
        .collect::<Vec<_>>();
    fields.sort();
    if let Some(params) = initializer_params_text(class_info) {
        let receiver = if params.is_empty() { "self" } else { "self, " };
        fields.push(format!("def __init__({receiver}{params})"));
    }
    let signature = if fields.is_empty() {
        format!("```aura\nclass {}\n```", class_info.decl.name)
    } else {
        format!(
            "```aura\nclass {}\n{}\n```",
            class_info.decl.name,
            fields.join("\n")
        )
    };
    with_doc(signature, class_info.decl.doc.as_ref())
}

/// The parameter list a class call takes from `__init__`, spelled as a
/// function contract spells it.
fn initializer_params_text(class_info: &ClassInfo) -> Option<String> {
    let initializer = class_info.initializer()?;
    let contract = Type::Function {
        params: initializer
            .decl
            .params
            .iter()
            .zip(&initializer.signature.params)
            .zip(&initializer.signature.param_passings)
            .map(
                |((param, ty), passing)| crate::sema::FunctionParamContract {
                    name: param.name.clone(),
                    keyword_only: param.keyword_only,
                    has_default: param.default.is_some(),
                    passing: *passing,
                    ty: ty.clone(),
                },
            )
            .collect(),
        return_type: Box::new(Type::Unit),
    }
    .to_string();
    Some(
        contract
            .strip_prefix("def(")
            .and_then(|text| text.strip_suffix(") -> None"))
            .unwrap_or(&contract)
            .to_owned(),
    )
}

fn format_class_detail(class_info: &ClassInfo) -> String {
    if let Some(constructor) = class_info.builtin_constructor() {
        return match constructor {
            BuiltinClassConstructor::RandomRng => "Rng(seed: int64)".to_string(),
        };
    }
    if let Some(params) = initializer_params_text(class_info) {
        return format!("{}({params})", class_info.decl.name);
    }
    let fields = class_info
        .decl
        .fields
        .iter()
        .map(|field| {
            let default = if field.default.is_some() {
                " = ..."
            } else {
                ""
            };
            format!(
                "{}: own {}{}",
                field.name,
                lower_type_ref(&field.ty),
                default
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}({})", class_info.decl.name, fields)
}

fn format_enum_hover_named(enum_name: &str, doc: Option<&DocString>) -> String {
    with_doc(format!("```aura\nenum {enum_name}\n```"), doc)
}

fn field_doc<'b>(class_info: &'b ClassInfo, field: &str) -> Option<&'b DocString> {
    class_info
        .decl
        .fields
        .iter()
        .find(|declaration| declaration.name == field)
        .and_then(|declaration| declaration.doc.as_ref())
}

fn format_trait_hover(trait_info: &crate::sema::TraitInfo) -> String {
    with_doc(
        format!("```aura\ntrait {}\n```", trait_info.decl.name),
        trait_info.decl.doc.as_ref(),
    )
}

/// Appends a declaration's presentation docstring after its signature.
fn with_doc(hover: String, doc: Option<&DocString>) -> String {
    match doc.and_then(|doc| presentation_docstring(&doc.text)) {
        Some(text) => format!("{hover}\n\n{text}"),
        None => hover,
    }
}

/// The normalized, sanitized Markdown of a docstring, or `None` when it has
/// no visible text.
pub(crate) fn presentation_docstring(text: &str) -> Option<String> {
    let normalized = crate::ast::normalize_docstring(text);
    if normalized.trim().is_empty() {
        return None;
    }
    Some(sanitize_doc_markdown(&normalized))
}

/// The completion summary of a docstring: its first non-empty line, truncated
/// at 160 Unicode scalar values.
fn doc_summary(doc: Option<&DocString>) -> Option<String> {
    doc.and_then(|doc| crate::ast::docstring_summary(&doc.text, 160))
        .map(|summary| sanitize_doc_markdown(&summary))
}

/// Escapes control characters other than tab and newline, and escapes `<`
/// and `&` outside code so raw HTML is shown as text. Fenced code blocks and
/// inline code spans are kept byte for byte.
pub(crate) fn sanitize_doc_markdown(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut fence: Option<String> = None;
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            output.push('\n');
        }
        let trimmed = line.trim_start_matches(' ');
        let marker = trimmed
            .chars()
            .take_while(|ch| *ch == '`' || *ch == '~')
            .collect::<String>();
        let is_fence_marker = marker.len() >= 3
            && marker
                .chars()
                .all(|ch| ch == marker.chars().next().unwrap_or('`'));
        if let Some(open) = &fence {
            if is_fence_marker && marker.starts_with(open.as_str()) {
                fence = None;
            }
            push_escaped_controls(&mut output, line);
            continue;
        }
        if is_fence_marker {
            fence = Some(marker);
            push_escaped_controls(&mut output, line);
            continue;
        }
        let mut code_ticks = 0usize;
        let chars = line.chars().collect::<Vec<_>>();
        let mut position = 0;
        while position < chars.len() {
            let ch = chars[position];
            if ch == '`' {
                let run = chars[position..]
                    .iter()
                    .take_while(|next| **next == '`')
                    .count();
                if code_ticks == 0 {
                    code_ticks = run;
                } else if code_ticks == run {
                    code_ticks = 0;
                }
                output.extend(std::iter::repeat_n('`', run));
                position += run;
                continue;
            }
            match ch {
                '<' if code_ticks == 0 => output.push_str("&lt;"),
                '&' if code_ticks == 0 => output.push_str("&amp;"),
                _ => push_escaped_controls(&mut output, &ch.to_string()),
            }
            position += 1;
        }
    }
    output
}

fn push_escaped_controls(output: &mut String, text: &str) {
    for ch in text.chars() {
        if ch.is_control() && ch != '\t' {
            output.push_str(&format!("\\u{{{:x}}}", ch as u32));
        } else {
            output.push(ch);
        }
    }
}

fn builtin_enum_hover(detail: &str, docs: &str) -> String {
    format!("```aura\nenum {}\n```\n{}", detail, docs)
}

fn builtin_type_hover(detail: &str, docs: &str) -> String {
    format!("```aura\ntype {}\n```\n{}", detail, docs)
}

fn builtin_function_hover(detail: &str, docs: &str) -> String {
    format!("```aura\n{}\n```\n{}", detail, docs)
}

fn format_variant_hover(enum_name: &str, variant_name: &str, payload: Option<&Type>) -> String {
    format_variant_hover_payloads(
        enum_name,
        variant_name,
        payload.into_iter().map(|payload| format!("own {payload}")),
    )
}

fn format_variant_hover_payloads(
    enum_name: &str,
    variant_name: &str,
    payloads: impl IntoIterator<Item = String>,
) -> String {
    let payloads = payloads.into_iter().collect::<Vec<_>>();
    if payloads.is_empty() {
        format!("```aura\nvariant {} -> {}\n```", variant_name, enum_name)
    } else {
        format!(
            "```aura\nvariant {}({}) -> {}\n```",
            variant_name,
            payloads.join(", "),
            enum_name
        )
    }
}

fn format_enum_variant_payload(payload: &crate::sema::EnumPayloadFieldInfo) -> String {
    match payload.name.as_deref() {
        Some(name) => format!("{name}: own {}", payload.ty),
        None => format!("own {}", payload.ty),
    }
}

const KEYWORDS: &[&str] = &[
    "class", "enum", "trait", "def", "if", "elif", "else", "while", "for", "in", "match", "case",
    "with", "return", "assert", "try", "lambda", "public", "mut", "own", "indirect", "copy",
    "break", "continue", "pass", "yield", "const",
];

struct CompletionMeta {
    name: &'static str,
    detail: &'static str,
}

const BUILTIN_ENUM_COMPLETIONS: &[CompletionMeta] = &[
    CompletionMeta {
        name: "Lookup",
        detail: "enum Lookup[T]",
    },
    CompletionMeta {
        name: "Poll",
        detail: "enum Poll[T]",
    },
    CompletionMeta {
        name: "Result",
        detail: "enum Result[T, E]",
    },
    CompletionMeta {
        name: "SendError",
        detail: "enum SendError[T]",
    },
    CompletionMeta {
        name: "QueueReceive",
        detail: "enum QueueReceive[T]",
    },
    CompletionMeta {
        name: "TaskResult",
        detail: "enum TaskResult[T]",
    },
    CompletionMeta {
        name: "WaitAny",
        detail: "enum WaitAny[T]",
    },
    CompletionMeta {
        name: "WaitAll",
        detail: "enum WaitAll[T]",
    },
    CompletionMeta {
        name: "SelectOutcome",
        detail: "enum SelectOutcome[Q, T]",
    },
];

fn builtin_enum_variant_completions(base_name: &str) -> Vec<AnalysisCompletion> {
    match base_name {
        "Lookup" => vec![
            AnalysisCompletion {
                name: "Found".to_string(),
                kind: "variant".to_string(),
                detail: "Found(own T) -> Lookup".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Missing".to_string(),
                kind: "variant".to_string(),
                detail: "Missing -> Lookup".to_string(),
                documentation: None,
            },
        ],
        "Poll" => vec![
            AnalysisCompletion {
                name: "Ready".to_string(),
                kind: "variant".to_string(),
                detail: "Ready(own T) -> Poll".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Unavailable".to_string(),
                kind: "variant".to_string(),
                detail: "Unavailable -> Poll".to_string(),
                documentation: None,
            },
        ],
        "Result" => vec![
            AnalysisCompletion {
                name: "Ok".to_string(),
                kind: "variant".to_string(),
                detail: "Ok(own T) -> Result".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Err".to_string(),
                kind: "variant".to_string(),
                detail: "Err(own E) -> Result".to_string(),
                documentation: None,
            },
        ],
        "SendError" => vec![
            AnalysisCompletion {
                name: "Closed".to_string(),
                kind: "variant".to_string(),
                detail: "Closed(own T) -> SendError".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Cancelled".to_string(),
                kind: "variant".to_string(),
                detail: "Cancelled(own T) -> SendError".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "TimedOut".to_string(),
                kind: "variant".to_string(),
                detail: "TimedOut(own T) -> SendError".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Full".to_string(),
                kind: "variant".to_string(),
                detail: "Full(own T) -> SendError".to_string(),
                documentation: None,
            },
        ],
        "QueueReceive" => vec![
            AnalysisCompletion {
                name: "Item".to_string(),
                kind: "variant".to_string(),
                detail: "Item(own T) -> QueueReceive".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Closed".to_string(),
                kind: "variant".to_string(),
                detail: "Closed -> QueueReceive".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "TimedOut".to_string(),
                kind: "variant".to_string(),
                detail: "TimedOut -> QueueReceive".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Cancelled".to_string(),
                kind: "variant".to_string(),
                detail: "Cancelled -> QueueReceive".to_string(),
                documentation: None,
            },
        ],
        "TaskResult" => vec![
            AnalysisCompletion {
                name: "Ready".to_string(),
                kind: "variant".to_string(),
                detail: "Ready(own T) -> TaskResult".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Error".to_string(),
                kind: "variant".to_string(),
                detail: "Error(own str) -> TaskResult".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "TimedOut".to_string(),
                kind: "variant".to_string(),
                detail: "TimedOut -> TaskResult".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Cancelled".to_string(),
                kind: "variant".to_string(),
                detail: "Cancelled -> TaskResult".to_string(),
                documentation: None,
            },
        ],
        "WaitAny" => vec![
            AnalysisCompletion {
                name: "Ready".to_string(),
                kind: "variant".to_string(),
                detail: "Ready(own int64, own T) -> WaitAny".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Error".to_string(),
                kind: "variant".to_string(),
                detail: "Error(own int64, own str) -> WaitAny".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "TimedOut".to_string(),
                kind: "variant".to_string(),
                detail: "TimedOut -> WaitAny".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Cancelled".to_string(),
                kind: "variant".to_string(),
                detail: "Cancelled -> WaitAny".to_string(),
                documentation: None,
            },
        ],
        "WaitAll" => vec![
            AnalysisCompletion {
                name: "Ready".to_string(),
                kind: "variant".to_string(),
                detail: "Ready(own list[T]) -> WaitAll".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Error".to_string(),
                kind: "variant".to_string(),
                detail: "Error(own int64, own str) -> WaitAll".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "TimedOut".to_string(),
                kind: "variant".to_string(),
                detail: "TimedOut -> WaitAll".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Cancelled".to_string(),
                kind: "variant".to_string(),
                detail: "Cancelled -> WaitAll".to_string(),
                documentation: None,
            },
        ],
        "SelectOutcome" => vec![
            AnalysisCompletion {
                name: "Queue".to_string(),
                kind: "variant".to_string(),
                detail: "Queue(own int64, own QueueReceive[Q]) -> SelectOutcome".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Task".to_string(),
                kind: "variant".to_string(),
                detail: "Task(own int64, own TaskResult[T]) -> SelectOutcome".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Deadline".to_string(),
                kind: "variant".to_string(),
                detail: "Deadline(own int64) -> SelectOutcome".to_string(),
                documentation: None,
            },
            AnalysisCompletion {
                name: "Cancelled".to_string(),
                kind: "variant".to_string(),
                detail: "Cancelled -> SelectOutcome".to_string(),
                documentation: None,
            },
        ],
        _ => Vec::new(),
    }
}

fn builtin_member_completions(receiver_type: &Type) -> Vec<AnalysisCompletion> {
    if let Some(element) = receiver_type.as_raw_pointer() {
        return ["read", "write", "volatile_read", "volatile_write", "offset"]
            .into_iter()
            .filter_map(|name| {
                let (detail, _) = systems_data::raw_pointer_signature(element, name)?;
                Some(AnalysisCompletion {
                    name: name.into(),
                    kind: "method".into(),
                    detail,
                    documentation: None,
                })
            })
            .collect();
    }
    let mut completions = Vec::new();
    match base_type_name(receiver_type) {
        "Span" => {
            completions.extend(
                [
                    ("len", "len() -> int64"),
                    ("index", "index(value: T) -> int64"),
                    ("count", "count(value: T) -> int64"),
                    ("reverse", "reverse() -> None"),
                    ("swap", "swap(first: int64, second: int64) -> None"),
                    ("sort", "sort(reverse: bool = false) -> None"),
                    ("fill", "fill(value: T) -> None"),
                    ("to_list", "to_list() -> list[T]"),
                ]
                .into_iter()
                .map(|(name, detail)| AnalysisCompletion {
                    name: name.to_string(),
                    kind: "method".to_string(),
                    detail: detail.to_string(),
                    documentation: None,
                }),
            );
        }
        "list" => {
            completions.extend([
                AnalysisCompletion {
                    name: "len".to_string(),
                    kind: "method".to_string(),
                    detail: "len() -> int64".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "is_empty".to_string(),
                    kind: "method".to_string(),
                    detail: "is_empty() -> bool".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "copy".to_string(),
                    kind: "method".to_string(),
                    detail: "copy() -> list[T]".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "append".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecPush.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "pop".to_string(),
                    kind: "method".to_string(),
                    detail: "pop(index: int64 = -1) -> T".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "get".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecGet.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "lookup".to_string(),
                    kind: "method".to_string(),
                    detail: "lookup(index: int64) -> Lookup[view T] (match subject only)"
                        .to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "set".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecSet.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "remove".to_string(),
                    kind: "method".to_string(),
                    detail: "remove(value: T) -> None".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "swap".to_string(),
                    kind: "method".to_string(),
                    detail: "swap(first: int64, second: int64) -> None".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "insert".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecInsert.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "clear".to_string(),
                    kind: "method".to_string(),
                    detail: "clear() -> None".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "reverse".to_string(),
                    kind: "method".to_string(),
                    detail: "reverse() -> None".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "extend".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecExtend.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "sort".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecSort.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "map".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecMap.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "filter".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::VecFilter.detail().to_string(),
                    documentation: None,
                },
            ]);
        }
        "dict" => {
            completions.extend([
                AnalysisCompletion {
                    name: "items".to_string(),
                    kind: "method".to_string(),
                    detail: "items() -> list[(K, V)]".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "lookup".to_string(),
                    kind: "method".to_string(),
                    detail: "lookup(key: K) -> Lookup[view V] (match subject only)".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "clear".to_string(),
                    kind: "method".to_string(),
                    detail: "clear() -> None".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "update".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::MapExtend.detail().to_string(),
                    documentation: None,
                },
            ]);
        }
        "set" => {
            completions.extend([
                AnalysisCompletion {
                    name: "is_empty".to_string(),
                    kind: "method".to_string(),
                    detail: "is_empty() -> bool".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "copy".to_string(),
                    kind: "method".to_string(),
                    detail: "copy() -> set[T]".to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "add".to_string(),
                    kind: "method".to_string(),
                    detail: BuiltinMember::SetInsert.detail().to_string(),
                    documentation: None,
                },
                AnalysisCompletion {
                    name: "remove".to_string(),
                    kind: "method".to_string(),
                    detail: "remove(value: T) -> None".to_string(),
                    documentation: None,
                },
            ]);
        }
        _ => {}
    }

    for builtin in [
        BuiltinMember::IntegerWrappingAdd,
        BuiltinMember::IntegerWrappingSub,
        BuiltinMember::IntegerWrappingMul,
        BuiltinMember::IntegerSaturatingAdd,
        BuiltinMember::IntegerSaturatingSub,
        BuiltinMember::IntegerSaturatingMul,
        BuiltinMember::IntegerWrappingShl,
        BuiltinMember::IntegerWrappingShr,
        BuiltinMember::IntegerSaturatingShl,
        BuiltinMember::IntegerSaturatingShr,
        BuiltinMember::ArrayShape,
        BuiltinMember::ArrayLen,
        BuiltinMember::ArrayClone,
        BuiltinMember::ArrayGet,
        BuiltinMember::ArraySet,
        BuiltinMember::ArrayFill,
        BuiltinMember::ArrayMap,
        BuiltinMember::ArraySum,
        BuiltinMember::ArrayMin,
        BuiltinMember::ArrayMax,
        BuiltinMember::ArrayMean,
        BuiltinMember::ArrayFastSum,
        BuiltinMember::ArrayFastMean,
        BuiltinMember::ArrayDot,
        BuiltinMember::ArrayMatmul,
        BuiltinMember::ArrayReshape,
        BuiltinMember::ArrayFlatten,
        BuiltinMember::ArrayTranspose,
        BuiltinMember::ArrayPermute,
        BuiltinMember::ArrayWrappingAdd,
        BuiltinMember::ArrayWrappingSub,
        BuiltinMember::ArrayWrappingMul,
        BuiltinMember::ArraySaturatingAdd,
        BuiltinMember::ArraySaturatingSub,
        BuiltinMember::ArraySaturatingMul,
        BuiltinMember::ArrayAbs,
        BuiltinMember::ArrayMinimum,
        BuiltinMember::ArrayMaximum,
        BuiltinMember::ArraySqrt,
        BuiltinMember::ArrayExp,
        BuiltinMember::ArrayLog,
        BuiltinMember::ArrayLog2,
        BuiltinMember::ArrayLog10,
        BuiltinMember::ArraySin,
        BuiltinMember::ArrayCos,
        BuiltinMember::ArrayTan,
        BuiltinMember::ArrayPow,
        BuiltinMember::ArrayFloor,
        BuiltinMember::ArrayCeil,
        BuiltinMember::ArrayTrunc,
        BuiltinMember::ArrayToFloat,
        BuiltinMember::ArrayLess,
        BuiltinMember::ArrayLessEqual,
        BuiltinMember::ArrayGreater,
        BuiltinMember::ArrayGreaterEqual,
        BuiltinMember::ArrayEqual,
        BuiltinMember::ArrayNotEqual,
        BuiltinMember::ArrayAny,
        BuiltinMember::ArrayAll,
        BuiltinMember::ArrayCount,
        BuiltinMember::ArrayLogicalAnd,
        BuiltinMember::ArrayLogicalOr,
        BuiltinMember::ArrayLogicalNot,
        BuiltinMember::ArrayChoose,
        BuiltinMember::FileReadAll,
        BuiltinMember::FileReadBytes,
        BuiltinMember::FileReadLine,
        BuiltinMember::FileReadLines,
        BuiltinMember::FileReadChunk,
        BuiltinMember::FileWriteAll,
        BuiltinMember::FileWriteBytes,
        BuiltinMember::FileFlush,
        BuiltinMember::FileSync,
        BuiltinMember::FileSeek,
        BuiltinMember::FileSeekRelative,
        BuiltinMember::FileSeekFromEnd,
        BuiltinMember::FileTell,
        BuiltinMember::FileTruncate,
        BuiltinMember::FileClose,
        BuiltinMember::TcpListenerAccept,
        BuiltinMember::TcpListenerLocalAddr,
        BuiltinMember::TcpListenerClose,
        BuiltinMember::TcpStreamReadAll,
        BuiltinMember::TcpStreamReadLine,
        BuiltinMember::TcpStreamReadBytes,
        BuiltinMember::TcpStreamReadExact,
        BuiltinMember::TcpStreamWriteAll,
        BuiltinMember::TcpStreamWriteBytes,
        BuiltinMember::TcpStreamFlush,
        BuiltinMember::TcpStreamLocalAddr,
        BuiltinMember::TcpStreamPeerAddr,
        BuiltinMember::TcpStreamShutdownRead,
        BuiltinMember::TcpStreamShutdownWrite,
        BuiltinMember::TcpStreamShutdownBoth,
        BuiltinMember::TcpStreamClose,
        BuiltinMember::UdpSocketSendText,
        BuiltinMember::UdpSocketSendBytes,
        BuiltinMember::UdpSocketRecv,
        BuiltinMember::UdpSocketRecvFrom,
        BuiltinMember::UdpSocketLocalAddr,
        BuiltinMember::UdpSocketPeerAddr,
        BuiltinMember::UdpSocketClose,
        BuiltinMember::UdpDatagramAddress,
        BuiltinMember::UdpDatagramBytes,
        BuiltinMember::UdpDatagramText,
        BuiltinMember::HttpListenerAccept,
        BuiltinMember::HttpListenerLocalAddr,
        BuiltinMember::HttpListenerClose,
        BuiltinMember::HttpExchangeMethod,
        BuiltinMember::HttpExchangePath,
        BuiltinMember::HttpExchangeHeaders,
        BuiltinMember::HttpExchangeBodyText,
        BuiltinMember::HttpExchangeBodyBytes,
        BuiltinMember::HttpExchangeRespondText,
        BuiltinMember::HttpExchangeRespondBytes,
        BuiltinMember::HttpExchangeHeaderItems,
        BuiltinMember::HttpExchangeStartResponse,
        BuiltinMember::HttpExchangeWriteChunk,
        BuiltinMember::HttpExchangeFinishResponse,
        BuiltinMember::WebSocketListenerAccept,
        BuiltinMember::WebSocketListenerLocalAddr,
        BuiltinMember::WebSocketSendText,
        BuiltinMember::WebSocketSendBytes,
        BuiltinMember::WebSocketRecvText,
        BuiltinMember::WebSocketRecvBytes,
        BuiltinMember::WebSocketClose,
        BuiltinMember::UnixListenerAccept,
        BuiltinMember::UnixListenerClose,
        BuiltinMember::UnixStreamReadLine,
        BuiltinMember::UnixStreamReadExact,
        BuiltinMember::UnixStreamWriteAll,
        BuiltinMember::UnixStreamClose,
        BuiltinMember::TlsListenerAccept,
        BuiltinMember::TlsListenerLocalAddr,
        BuiltinMember::TlsListenerClose,
        BuiltinMember::TlsStreamReadLine,
        BuiltinMember::TlsStreamReadExact,
        BuiltinMember::TlsStreamWriteAll,
        BuiltinMember::TlsStreamClose,
        BuiltinMember::ProcessChildStdin,
        BuiltinMember::ProcessChildStdout,
        BuiltinMember::ProcessChildStderr,
        BuiltinMember::ProcessChildWait,
        BuiltinMember::ProcessChildWaitOrNone,
        BuiltinMember::ProcessChildWaitOk,
        BuiltinMember::ProcessChildKill,
        BuiltinMember::ProcessChildTerminate,
        BuiltinMember::ProcessChildClose,
        BuiltinMember::ProcessPipeReadAll,
        BuiltinMember::ProcessPipeReadLine,
        BuiltinMember::ProcessPipeReadBytes,
        BuiltinMember::ProcessPipeWriteAll,
        BuiltinMember::ProcessPipeWriteBytes,
        BuiltinMember::ProcessPipeFlush,
        BuiltinMember::ProcessPipeClose,
        BuiltinMember::ProcessCompletedStatus,
        BuiltinMember::ProcessCompletedSuccess,
        BuiltinMember::ProcessCompletedStdout,
        BuiltinMember::ProcessCompletedStdoutBytes,
        BuiltinMember::ProcessCompletedStderr,
        BuiltinMember::ProcessCompletedStderrBytes,
        BuiltinMember::ProcessCompletedCheck,
        BuiltinMember::FloatSqrt,
        BuiltinMember::IntegerToFloat,
        BuiltinMember::DurationToMilliseconds,
        BuiltinMember::DurationToSeconds,
        BuiltinMember::StringLen,
        BuiltinMember::StringByteLen,
        BuiltinMember::StringContains,
        BuiltinMember::StringStartsWith,
        BuiltinMember::StringEndsWith,
        BuiltinMember::StringSplit,
        BuiltinMember::StringReplace,
        BuiltinMember::StringToLower,
        BuiltinMember::StringToUpper,
        BuiltinMember::StringJoin,
        BuiltinMember::StringStripPrefix,
        BuiltinMember::StringStripSuffix,
        BuiltinMember::StringTrim,
        BuiltinMember::StringTrimStart,
        BuiltinMember::StringTrimEnd,
        BuiltinMember::StringSplitOnce,
        BuiltinMember::StringRsplitOnce,
        BuiltinMember::StringLines,
        BuiltinMember::StringChars,
        BuiltinMember::StringSplitWhitespace,
        BuiltinMember::StringFind,
        BuiltinMember::StringCount,
        BuiltinMember::StringRepeat,
        BuiltinMember::StringCharAt,
        BuiltinMember::StringToBytes,
        BuiltinMember::StringClone,
        BuiltinMember::ScalarToString,
        BuiltinMember::VecInsert,
        BuiltinMember::VecIndex,
        BuiltinMember::VecCount,
        BuiltinMember::VecReserve,
        BuiltinMember::VecClear,
        BuiltinMember::VecReverse,
        BuiltinMember::VecSort,
        BuiltinMember::VecMap,
        BuiltinMember::VecFilter,
        BuiltinMember::MapLen,
        BuiltinMember::MapIsEmpty,
        BuiltinMember::MapClone,
        BuiltinMember::MapGet,
        BuiltinMember::MapSet,
        BuiltinMember::MapRemove,
        BuiltinMember::MapContainsKey,
        BuiltinMember::MapKeys,
        BuiltinMember::MapValues,
        BuiltinMember::MapItems,
        BuiltinMember::MapClear,
        BuiltinMember::MapExtend,
        BuiltinMember::MapReserve,
        BuiltinMember::SetLen,
        BuiltinMember::SetIsEmpty,
        BuiltinMember::SetClone,
        BuiltinMember::SetContains,
        BuiltinMember::SetInsert,
        BuiltinMember::SetRemove,
        BuiltinMember::SetDiscard,
        BuiltinMember::SetUnion,
        BuiltinMember::SetIntersection,
        BuiltinMember::SetDifference,
        BuiltinMember::SetSymmetricDifference,
        BuiltinMember::SetIsSubset,
        BuiltinMember::SetIsSuperset,
        BuiltinMember::SetIsDisjoint,
        BuiltinMember::SetUpdate,
        BuiltinMember::SetClear,
        BuiltinMember::SetReserve,
        BuiltinMember::QueuePut,
        BuiltinMember::QueueTryPut,
        BuiltinMember::QueueGet,
        BuiltinMember::QueuePoll,
        BuiltinMember::QueueGetOr,
        BuiltinMember::QueueClose,
        BuiltinMember::TaskResult,
        BuiltinMember::TaskPoll,
        BuiltinMember::TaskResultOr,
        BuiltinMember::TaskGroupStart,
        BuiltinMember::TaskGroupStartSoon,
        BuiltinMember::TaskGroupStartWithStack,
        BuiltinMember::TaskGroupStartSoonWithStack,
        BuiltinMember::TaskGroupCancel,
        BuiltinMember::RngNextInt,
        BuiltinMember::RngNextFloat,
        BuiltinMember::RngShuffle,
    ]
    .into_iter()
    .chain(
        aura_core::integer_bits::BitMethod::ALL
            .iter()
            .copied()
            .map(BuiltinMember::IntegerBits),
    ) {
        if is_array_integer_arithmetic_member(builtin)
            && !matches!(
                receiver_type,
                Type::Named(name, args)
                    if name == "Array"
                        && args.len() == 1
                        && matches!(
                            &args[0],
                            Type::Named(dtype, dtype_args)
                                if dtype_args.is_empty()
                                    && matches!(dtype.as_str(), "int32" | "int64")
                        )
            )
        {
            continue;
        }
        if BuiltinMember::resolve(base_type_name(receiver_type), builtin.name()) == Some(builtin)
            && !completions
                .iter()
                .any(|completion| completion.name == builtin.name())
        {
            completions.push(AnalysisCompletion {
                name: builtin.name().to_string(),
                kind: "method".to_string(),
                detail: builtin.detail().to_string(),
                documentation: None,
            });
        }
    }

    completions
}

fn is_array_integer_arithmetic_member(member: BuiltinMember) -> bool {
    matches!(
        member,
        BuiltinMember::ArrayWrappingAdd
            | BuiltinMember::ArrayWrappingSub
            | BuiltinMember::ArrayWrappingMul
            | BuiltinMember::ArraySaturatingAdd
            | BuiltinMember::ArraySaturatingSub
            | BuiltinMember::ArraySaturatingMul
    )
}

fn builtin_associated_function_completions(type_name: &str) -> Vec<AnalysisCompletion> {
    ALL_BUILTIN_ASSOCIATED_FUNCTIONS
        .iter()
        .copied()
        .filter(|function| {
            BuiltinAssociatedFunction::resolve(type_name, function.name()) == Some(*function)
        })
        .map(|function| AnalysisCompletion {
            name: function.name().to_string(),
            kind: "function".to_string(),
            detail: function.detail().to_string(),
            documentation: None,
        })
        .collect()
}

fn builtin_specialized_associated_function_completions(
    type_name: &str,
    specialized_type: &str,
) -> Vec<AnalysisCompletion> {
    builtin_associated_function_completions(type_name)
        .into_iter()
        .map(|completion| {
            if completion.name == "with_capacity" {
                AnalysisCompletion {
                    detail: format!(
                        "with_capacity(minimum: int64) -> {}",
                        specialized_type.trim()
                    ),
                    ..completion
                }
            } else {
                completion
            }
        })
        .collect()
}

/// The element type `sum`, `min`, and `max` return for a collection.
fn reduction_element_type(ty: &Type) -> Option<Type> {
    match ty {
        Type::Named(name, args) if name == "Range" && args.is_empty() => Some(Type::named("int64")),
        Type::Named(name, args)
            if matches!(name.as_str(), "list" | "set" | "Array" | "Span") && args.len() == 1 =>
        {
            Some(args[0].clone())
        }
        _ => None,
    }
}

fn builtin_function_return_type(name: &str) -> Option<Type> {
    match BuiltinFunction::from_name(name)? {
        BuiltinFunction::Print | BuiltinFunction::Eprint => Some(Type::Unit),
        BuiltinFunction::Range => Some(Type::named("Range")),
        BuiltinFunction::Cancelled => Some(Type::named("bool")),
        BuiltinFunction::YieldNow => Some(Type::Unit),
        BuiltinFunction::Sleep => Some(Type::Unit),
        BuiltinFunction::Select => None,
        BuiltinFunction::WaitAny => None,
        BuiltinFunction::WaitAll => None,
        BuiltinFunction::Len => Some(Type::named("int64")),
        BuiltinFunction::Str => Some(Type::named("str")),
        BuiltinFunction::Sum => None,
        BuiltinFunction::Any | BuiltinFunction::All => Some(Type::named("bool")),
        BuiltinFunction::Sorted
        | BuiltinFunction::Reversed
        | BuiltinFunction::List
        | BuiltinFunction::SliceStep => None,
        BuiltinFunction::Abs => None,
        BuiltinFunction::Min => None,
        BuiltinFunction::Max => None,
        BuiltinFunction::Sqrt => None,
        BuiltinFunction::Round => None,
        BuiltinFunction::Divmod => None,
        BuiltinFunction::ParseInt32 => Some(Type::Named(
            "Result".to_string(),
            vec![Type::named("int32"), Type::named("str")],
        )),
        BuiltinFunction::ParseInt64 => Some(Type::Named(
            "Result".to_string(),
            vec![Type::named("int64"), Type::named("str")],
        )),
        BuiltinFunction::ParseFloat64 => Some(Type::Named(
            "Result".to_string(),
            vec![Type::named("float64"), Type::named("str")],
        )),
        BuiltinFunction::Ord => Some(Type::named("int64")),
        BuiltinFunction::Chr => Some(Type::named("str")),
    }
}

/// The analysis kind of a class member function: `property` for an
/// `@property` getter, otherwise `method`.
fn method_kind(method_decl: &FunctionDecl) -> &'static str {
    if method_decl.property.is_some() {
        "property"
    } else {
        "method"
    }
}

/// A completion for a class method or property. A property completes as its
/// result type because it is read without parentheses.
fn member_completion(name: &str, method_decl: &FunctionDecl) -> AnalysisCompletion {
    AnalysisCompletion {
        name: name.to_string(),
        kind: method_kind(method_decl).to_string(),
        detail: if method_decl.property.is_some() {
            format_decl_return(method_decl)
        } else {
            format_function_detail(method_decl)
        },
        documentation: doc_summary(method_decl.doc.as_ref()),
    }
}

fn format_function_detail(function_decl: &FunctionDecl) -> String {
    let params = function_decl
        .receiver
        .map(canonical_receiver_spelling)
        .into_iter()
        .map(str::to_string)
        .chain(function_decl.params.iter().map(format_param_decl))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{}({}) -> {}",
        function_decl.name,
        params,
        format_decl_return(function_decl)
    )
}

fn format_extern_function_detail(function_decl: &crate::ast::ExternFunctionDecl) -> String {
    let params = function_decl
        .params
        .iter()
        .map(format_param_decl)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "extern \"{}\" {}({}) -> {}{}",
        function_decl.abi,
        function_decl.name,
        params,
        lower_type_ref(&function_decl.return_type),
        function_decl.blocking_suffix()
    )
}

fn format_extern_opaque_detail(handle_decl: &crate::ast::ExternOpaqueClassDecl) -> String {
    format!("extern \"{}\" opaque class", handle_decl.abi)
}

fn canonical_receiver_spelling(receiver: ReceiverKind) -> &'static str {
    match receiver {
        ReceiverKind::Value => "own self",
        ReceiverKind::Borrow => "self",
        ReceiverKind::BorrowMut => "mut self",
    }
}

fn callable_contains_line(stmts: &[Stmt], line: usize) -> bool {
    block_contains_line(stmts, line)
}

fn block_contains_line(stmts: &[Stmt], line: usize) -> bool {
    if stmts.is_empty() {
        return false;
    }
    let start = stmt_start_line(&stmts[0]);
    let end = stmts.iter().map(stmt_end_line).max().unwrap_or(start);
    start <= line && line <= end
}

fn stmt_start_line(stmt: &Stmt) -> usize {
    match stmt {
        Stmt::Assign(assign) => assign.span.line,
        Stmt::View(view) => view.span.line,
        Stmt::Destructure(destructure) => destructure.span.line,
        Stmt::Assert(assert_stmt) => assert_stmt.span.line,
        Stmt::Return(ret) => ret.span.line,
        Stmt::If(if_stmt) => if_stmt.span.line,
        Stmt::Match(match_stmt) => match_stmt.span.line,
        Stmt::For(for_stmt) => for_stmt.span.line,
        Stmt::With(with_stmt) => with_stmt.span.line,
        Stmt::While(while_stmt) => while_stmt.span.line,
        Stmt::Break(stmt) => stmt.span.line,
        Stmt::Continue(stmt) => stmt.span.line,
        Stmt::Pass(stmt) => stmt.span.line,
        Stmt::Expr(stmt) => stmt.span.line,
    }
}

fn stmt_end_line(stmt: &Stmt) -> usize {
    match stmt {
        Stmt::Assign(assign) => {
            let target_end = match &assign.target {
                AssignTarget::Name(_) => assign.span.line,
                AssignTarget::Member { object, .. } => expression_end_line(object),
                AssignTarget::Index { object, index } => {
                    expression_end_line(object).max(expression_end_line(index))
                }
            };
            assign
                .span
                .line
                .max(target_end)
                .max(expression_end_line(&assign.value))
        }
        Stmt::View(view) => view.span.line.max(expression_end_line(&view.source)),
        Stmt::Destructure(destructure) => destructure
            .span
            .line
            .max(expression_end_line(&destructure.value)),
        Stmt::Assert(assert_stmt) => assert_stmt
            .message
            .as_ref()
            .map(expression_end_line)
            .unwrap_or(assert_stmt.span.line)
            .max(assert_stmt.span.line)
            .max(expression_end_line(&assert_stmt.condition)),
        Stmt::Return(ret) => ret
            .value
            .as_ref()
            .map(expression_end_line)
            .unwrap_or(ret.span.line)
            .max(ret.span.line),
        Stmt::If(if_stmt) => {
            let mut end = if_stmt.span.line;
            for branch in &if_stmt.branches {
                end = end
                    .max(branch.span.line)
                    .max(expression_end_line(&branch.condition))
                    .max(
                        branch
                            .body
                            .iter()
                            .map(stmt_end_line)
                            .max()
                            .unwrap_or(branch.span.line),
                    );
            }
            if let Some(body) = &if_stmt.else_body {
                end = end.max(
                    body.iter()
                        .map(stmt_end_line)
                        .max()
                        .unwrap_or(if_stmt.span.line),
                );
            }
            end
        }
        Stmt::Match(match_stmt) => match_stmt
            .arms
            .iter()
            .map(|arm| {
                arm.body
                    .iter()
                    .map(stmt_end_line)
                    .max()
                    .unwrap_or(arm.span.line)
                    .max(arm.span.line)
            })
            .max()
            .unwrap_or(match_stmt.span.line)
            .max(match_stmt.span.line)
            .max(expression_end_line(&match_stmt.scrutinee)),
        Stmt::For(for_stmt) => for_stmt
            .body
            .iter()
            .map(stmt_end_line)
            .max()
            .unwrap_or(for_stmt.span.line)
            .max(for_stmt.span.line)
            .max(expression_end_line(&for_stmt.iterable)),
        Stmt::With(with_stmt) => with_stmt
            .body
            .iter()
            .map(stmt_end_line)
            .max()
            .unwrap_or(with_stmt.span.line)
            .max(with_stmt.span.line)
            .max(expression_end_line(&with_stmt.value)),
        Stmt::While(while_stmt) => while_stmt
            .body
            .iter()
            .map(stmt_end_line)
            .max()
            .unwrap_or(while_stmt.span.line)
            .max(while_stmt.span.line)
            .max(expression_end_line(&while_stmt.condition)),
        Stmt::Break(stmt) => stmt.span.line,
        Stmt::Continue(stmt) => stmt.span.line,
        Stmt::Pass(stmt) => stmt.span.line,
        Stmt::Expr(stmt) => stmt.span.line.max(expression_end_line(&stmt.expr)),
    }
}

fn extract_receiver_before_dot(line_text: &str, character: usize) -> Option<String> {
    extract_receiver_ending_before(line_text, character).map(|value| value.trim().to_string())
}

fn recover_checked_program_after_parse_error_with<F>(
    source: &str,
    error: &Diagnostic,
    check_program: &mut F,
) -> Option<Program>
where
    F: FnMut(&str) -> Result<Program>,
{
    if error.message.starts_with("unclosed delimiter") {
        return recover_checked_program_after_member_errors(source, check_program);
    }
    if !error.message.starts_with("expected member name") {
        return None;
    }
    let span = error.span?;
    recover_checked_program_after_position(
        source,
        span.line.saturating_sub(1),
        span.column.saturating_sub(1),
        check_program,
    )
}

#[derive(Clone, Copy)]
struct LambdaCaptureOpener {
    line: usize,
    character: usize,
}

fn lambda_capture_opener_before_position(
    source: &str,
    line: usize,
    character: usize,
) -> Option<LambdaCaptureOpener> {
    let source_lines = source.split('\n').collect::<Vec<_>>();
    source_lines.get(line)?;

    let mut delimiters = Vec::<(char, Option<LambdaCaptureOpener>)>::new();
    let mut pending_lambda = false;
    for (line_index, text) in source_lines.iter().enumerate().take(line + 1) {
        // `character` is a UTF-8 byte column; scan the characters before it.
        let chars = text
            .char_indices()
            .take_while(|(offset, _)| line_index < line || *offset < character)
            .map(|(_, ch)| ch)
            .collect::<Vec<_>>();
        let mut index = 0usize;
        while index < chars.len() {
            let ch = chars[index];
            if ch == '#' {
                break;
            }
            if ch == '"' || ch == '\'' {
                pending_lambda = false;
                let quote = ch;
                index += 1;
                let mut escaped = false;
                while index < chars.len() {
                    let current = chars[index];
                    index += 1;
                    if escaped {
                        escaped = false;
                    } else if current == '\\' {
                        escaped = true;
                    } else if current == quote {
                        break;
                    }
                }
                continue;
            }
            if ch == '_' || ch.is_alphabetic() {
                let start = index;
                index += 1;
                while index < chars.len() && (chars[index] == '_' || chars[index].is_alphanumeric())
                {
                    index += 1;
                }
                pending_lambda = chars[start..index].iter().collect::<String>() == "lambda";
                continue;
            }
            if ch.is_whitespace() {
                index += 1;
                continue;
            }

            let capture = (pending_lambda && ch == '[').then_some(LambdaCaptureOpener {
                line: line_index,
                character: index,
            });
            pending_lambda = false;
            match ch {
                '(' | '[' | '{' => delimiters.push((ch, capture)),
                ')' | ']' | '}' => {
                    let expected = match ch {
                        ')' => '(',
                        ']' => '[',
                        '}' => '{',
                        _ => unreachable!(),
                    };
                    if matches!(delimiters.last(), Some((opener, _)) if *opener == expected) {
                        delimiters.pop();
                    }
                }
                _ => {}
            }
            index += 1;
        }
    }

    delimiters.iter().rev().find_map(|(_, capture)| *capture)
}

fn replace_lambda_capture_statement_with_recovery_stmt(
    source: &str,
    opener: LambdaCaptureOpener,
) -> String {
    let mut lines = source.split('\n').map(str::to_string).collect::<Vec<_>>();
    let start_line =
        unmatched_delimiter_statement_start_line(source, opener.line).unwrap_or(opener.line);
    let Some(line_text) = lines.get(start_line) else {
        return source.to_string();
    };
    let indent = line_text
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .collect::<String>();
    let replacement = format!("{indent}pass");

    let mut depth = 0usize;
    let mut opened = false;
    let mut end_line = opener.line;
    'lines: for (candidate, text) in source.split('\n').enumerate().skip(opener.line) {
        let mut quote = None;
        let mut escaped = false;
        let start_character = if candidate == opener.line {
            opener.character
        } else {
            0
        };
        for ch in text.chars().skip(start_character) {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' && quote.is_some() {
                escaped = true;
                continue;
            }
            match quote {
                Some(active) if ch == active => quote = None,
                Some(_) => {}
                None if ch == '"' || ch == '\'' => quote = Some(ch),
                None if ch == '#' => break,
                None if matches!(ch, '(' | '[' | '{') => {
                    opened = true;
                    depth += 1;
                }
                None if matches!(ch, ')' | ']' | '}') => {
                    depth = depth.saturating_sub(1);
                    if opened && depth == 0 {
                        end_line = candidate;
                        break 'lines;
                    }
                }
                None => {}
            }
        }
        end_line = candidate;
    }
    for text in lines.iter_mut().take(end_line).skip(start_line) {
        text.clear();
    }
    lines[end_line] = replacement;
    lines.join("\n")
}

fn recover_checked_program_after_position<F>(
    source: &str,
    line: usize,
    character: usize,
    check_program: &mut F,
) -> Option<Program>
where
    F: FnMut(&str) -> Result<Program>,
{
    let sanitized = sanitize_member_completion_source(source, line, character);
    if let Some(program) = recover_checked_program_after_member_errors(&sanitized, check_program) {
        return Some(program);
    }

    let fallback = replace_dangling_member_stmt_with_recovery_stmt(source, line);
    recover_checked_program_after_member_errors(&fallback, check_program)
}

fn recover_checked_program_after_member_errors<F>(
    source: &str,
    check_program: &mut F,
) -> Option<Program>
where
    F: FnMut(&str) -> Result<Program>,
{
    recover_checked_program_after_member_errors_with(
        source,
        check_program,
        replace_dangling_member_stmt_with_recovery_stmt,
    )
}

fn recover_checked_program_after_member_errors_with(
    source: &str,
    check_program: &mut dyn FnMut(&str) -> Result<Program>,
    replace_member_stmt: fn(&str, usize) -> String,
) -> Option<Program> {
    let mut candidate = source.to_string();
    for _ in 0..8 {
        if let Some(line) = first_dangling_member_line(&candidate) {
            let next = replace_member_stmt(&candidate, line);
            if next == candidate {
                return None;
            }
            candidate = next;
            continue;
        }

        match profile::parse(&candidate) {
            Ok(_) => match check_program(&candidate) {
                Ok(program) => return Some(program),
                Err(error) => {
                    let line = error.span.map(|span| span.line.saturating_sub(1))?;
                    let next = replace_member_stmt(&candidate, line);
                    if next == candidate {
                        return None;
                    }
                    candidate = next;
                }
            },
            Err(error) if error.message.starts_with("expected member name") => {
                let line = error.span.map(|span| span.line.saturating_sub(1))?;
                let next = replace_member_stmt(&candidate, line);
                if next == candidate {
                    return None;
                }
                candidate = next;
            }
            Err(_) => return None,
        }
    }
    None
}

fn first_dangling_member_line(source: &str) -> Option<usize> {
    source
        .lines()
        .enumerate()
        .find_map(|(line, text)| line_ends_with_dangling_member_dot(text).then_some(line))
}

fn line_ends_with_dangling_member_dot(line: &str) -> bool {
    if !line.trim_end().ends_with('.') {
        return false;
    }

    let mut quote = None;
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '#' => return false,
            None => {}
        }
    }
    quote.is_none()
}

fn sanitize_member_completion_source(source: &str, line: usize, character: usize) -> String {
    let mut lines = source.lines().map(str::to_string).collect::<Vec<_>>();
    let Some(line_text) = lines.get_mut(line) else {
        return source.to_string();
    };
    // `character` is a UTF-8 byte column; use the boundary at or before it.
    let byte_index = line_text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(line_text.len()))
        .take_while(|index| *index <= character)
        .last()
        .unwrap_or_default();
    if byte_index == 0 || byte_index > line_text.len() {
        return source.to_string();
    }

    let dot_index = line_text[..byte_index]
        .char_indices()
        .rev()
        .find_map(|(index, ch)| (ch == '.').then_some(index));
    let Some(dot_index) = dot_index else {
        return source.to_string();
    };

    line_text.remove(dot_index);
    lines.join("\n")
}

fn replace_dangling_member_stmt_with_recovery_stmt(source: &str, line: usize) -> String {
    replace_statement_with_recovery_stmt(source, line, true)
}

/// Replaces the statement ending on `line` with `pass`, or with a `return` of
/// a placeholder value when `return_placeholder` asks for one and the
/// enclosing function returns a value.
fn replace_statement_with_recovery_stmt(
    source: &str,
    line: usize,
    return_placeholder: bool,
) -> String {
    let mut lines = source.lines().map(str::to_string).collect::<Vec<_>>();
    let start_line = unmatched_delimiter_statement_start_line(source, line).unwrap_or(line);
    let Some(line_text) = lines.get(start_line) else {
        return source.to_string();
    };
    let indent = line_text
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .collect::<String>();
    let replacement = return_placeholder
        .then(|| enclosing_function_return_placeholder(source, start_line))
        .flatten()
        .map(|value| format!("{}{}", indent, value))
        .unwrap_or_else(|| format!("{}pass", indent));
    if start_line == line {
        lines[start_line] = replacement;
    } else {
        for line_text in lines.iter_mut().take(line).skip(start_line) {
            line_text.clear();
        }
        let Some(line_text) = lines.get_mut(line) else {
            return source.to_string();
        };
        *line_text = replacement;
    }
    lines.join("\n")
}

/// Takes the statement under the cursor out of the program, then replaces
/// each other failing statement until the program checks. A `case X.` header
/// still being written becomes `case _:`, or goes away with its `match`.
fn recover_around_cursor<L, F>(
    source: &str,
    line: usize,
    is_local: &L,
    check_program: &mut F,
) -> Option<Program>
where
    L: Fn(&Diagnostic) -> bool,
    F: FnMut(&str) -> Result<Program>,
{
    let mut candidates = Vec::new();
    let lines = source.lines().collect::<Vec<_>>();
    let text = lines.get(line).copied().unwrap_or("");
    let indent = text.len() - text.trim_start().len();
    if text.trim_start().starts_with("case ") {
        let mut edited = lines
            .iter()
            .map(|text| text.to_string())
            .collect::<Vec<_>>();
        edited[line] = format!("{}case _:", &text[..indent]);
        candidates.push(edited.join("\n"));
        edited[line].clear();
        candidates.push(edited.join("\n"));
        // The only arm of its `match`: drop the whole statement.
        if let Some(header) = (0..line).rev().find(|candidate| {
            let other = lines[*candidate];
            other.len() - other.trim_start().len() < indent && !other.trim().is_empty()
        }) {
            let header_indent = lines[header].len() - lines[header].trim_start().len();
            edited[header] = format!("{}pass", &lines[header][..header_indent]);
            for (index, other) in lines.iter().enumerate().skip(header + 1) {
                let other_indent = other.len() - other.trim_start().len();
                if index > line && !other.trim().is_empty() && other_indent <= header_indent {
                    break;
                }
                edited[index].clear();
            }
            candidates.push(edited.join("\n"));
        }
    } else if !cursor_statement_is_block_header(source, line) {
        candidates.push(replace_statement_with_recovery_stmt(source, line, false));
        candidates.push(replace_dangling_member_stmt_with_recovery_stmt(
            source, line,
        ));
    }
    for candidate in candidates {
        let result = match profile::parse(&candidate) {
            Ok(_) => check_program(&candidate),
            Err(error) => Err(error),
        };
        match result {
            Ok(program) => return Some(program),
            Err(error) => {
                if let Some((program, _)) =
                    recover_program_for_analysis(&candidate, &error, is_local, check_program)
                {
                    return Some(program);
                }
            }
        }
    }
    None
}

/// The byte index of the `.` that begins the member name being typed at
/// `character`, as in `text.up` or `Array[int32].from_`. Dots inside strings
/// and comments, and the dot of a float literal such as `1.5`, do not count.
fn member_dot_before(line_text: &str, character: usize) -> Option<usize> {
    let prefix = line_text.get(..character)?;
    let name_start = prefix.trim_end_matches(is_identifier_continue).len();
    let dot = name_start.checked_sub(1)?;
    if prefix.as_bytes()[dot] != b'.' || !line_ends_with_dangling_member_dot(&prefix[..=dot]) {
        return None;
    }
    let before = &prefix[..dot];
    let receiver_word = &before[before.trim_end_matches(is_identifier_continue).len()..];
    let receiver_ends =
        before.ends_with(|ch: char| is_identifier_continue(ch) || ")]".contains(ch));
    if !receiver_ends
        || (!receiver_word.is_empty() && receiver_word.chars().all(|ch| ch.is_ascii_digit()))
    {
        return None;
    }
    Some(dot)
}

/// Module names after `import ` or `from `: the builtin modules, and the `.au`
/// files and folders beside the file being edited.
fn import_completions(
    path: Option<&Path>,
    source: &str,
    line: usize,
    character: usize,
) -> Option<Vec<AnalysisCompletion>> {
    let prefix = source.lines().nth(line)?.get(..character)?.trim_start();
    let typed = prefix
        .strip_prefix("import ")
        .or_else(|| prefix.strip_prefix("from "))?
        .trim_start();
    if !typed
        .chars()
        .all(|ch| is_identifier_continue(ch) || ch == '.')
    {
        return None;
    }
    let parents = typed
        .rsplit_once('.')
        .map(|(parents, _)| parents.split('.').collect::<Vec<_>>())
        .unwrap_or_default();
    let mut names = BTreeMap::new();
    if parents.is_empty() {
        for name in crate::builtin_modules::builtin_module_registry().into_keys() {
            names.insert(name, "builtin module".to_string());
        }
    }
    if let Some(directory) = path.and_then(Path::parent) {
        let directory = parents
            .iter()
            .fold(directory.to_path_buf(), |path, part| path.join(part));
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let entry_path = entry.path();
            let Some(stem) = entry_path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let is_module = entry_path
                .extension()
                .is_some_and(|extension| extension == "au");
            let is_package = entry_path.is_dir() && !stem.starts_with('.');
            let current = path.and_then(|path| path.file_stem()) == Some(stem.as_ref());
            if (is_module || is_package) && !current && stem.chars().all(is_identifier_continue) {
                names
                    .entry(stem.to_string())
                    .or_insert_with(|| if is_module { "module" } else { "package" }.to_string());
            }
        }
    }
    Some(
        names
            .into_iter()
            .map(|(name, detail)| AnalysisCompletion {
                name,
                kind: "module".to_string(),
                detail,
                documentation: None,
            })
            .collect(),
    )
}

/// Replaces each failing statement of this file with a recovery statement
/// until the program checks, so analysis covers everything else. Returns the
/// errors found after `first`, leaving out the ones that name, or sit on a
/// line that uses, a binding a replaced statement used to introduce.
fn recover_program_for_analysis<L, F>(
    source: &str,
    first: &Diagnostic,
    is_local: &L,
    check_program: &mut F,
) -> Option<(Program, Vec<Diagnostic>)>
where
    L: Fn(&Diagnostic) -> bool,
    F: FnMut(&str) -> Result<Program>,
{
    let mut error = first.clone();
    let mut candidate = source.to_string();
    let mut later = Vec::new();
    let mut lost_bindings = BTreeSet::new();
    let check = |candidate: &str, check_program: &mut F| match profile::parse(candidate) {
        Ok(_) => check_program(candidate),
        Err(error) => Err(error),
    };
    for _ in 0..32 {
        if !is_local(&error) {
            return None;
        }
        let line = error.span?.line.checked_sub(1)?;
        let mut result = None;
        if cursor_statement_is_block_header(&candidate, line) {
            // `if ready` missing its colon is the one header fixed in place.
            if !error.message.starts_with("expected Colon") {
                return None;
            }
            let mut lines = candidate.lines().map(str::to_string).collect::<Vec<_>>();
            let text = lines.get_mut(line)?;
            if text.trim_end().ends_with(':') {
                return None;
            }
            text.truncate(text.trim_end().len());
            text.push(':');
            candidate = lines.join("\n");
        } else {
            let start = unmatched_delimiter_statement_start_line(&candidate, line).unwrap_or(line);
            for text in source.lines().take(line + 1).skip(start) {
                if let Some(name) = statement_binding_name(text) {
                    lost_bindings.insert(name.to_string());
                }
            }
            // `pass` keeps the statements after this one reachable, so their
            // errors still show; a function left without a return needs one.
            let passed = replace_statement_with_recovery_stmt(&candidate, line, false);
            if passed == candidate {
                return None;
            }
            let passed_result = check(&passed, check_program);
            let header_error = passed_result.as_ref().err().is_some_and(|next| {
                next.span.is_some_and(|span| {
                    cursor_statement_is_block_header(&passed, span.line.saturating_sub(1))
                })
            });
            if header_error {
                candidate = replace_statement_with_recovery_stmt(&candidate, line, true);
            } else {
                candidate = passed;
                result = Some(passed_result);
            }
        }
        match result.unwrap_or_else(|| check(&candidate, check_program)) {
            Ok(program) => return Some((program, later)),
            Err(next_error) => {
                let error_line = next_error
                    .span
                    .and_then(|span| source.lines().nth(span.line.saturating_sub(1)))
                    .unwrap_or("");
                let cascade = lost_bindings.iter().any(|name| {
                    next_error.message.contains(&format!("`{name}`"))
                        || find_identifier_in_line(error_line, name).is_some()
                });
                if !cascade {
                    later.push(next_error.clone());
                }
                error = next_error;
            }
        }
    }
    None
}

/// The name a simple `name = ...`, `mut name: T = ...`, or `for name in ...`
/// statement binds.
fn statement_binding_name(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let text = text
        .strip_prefix("for ")
        .or_else(|| text.strip_prefix("mut "))
        .unwrap_or(text)
        .trim_start();
    let end = text
        .find(|ch: char| !is_identifier_continue(ch))
        .unwrap_or(text.len());
    let (name, rest) = text.split_at(end);
    let rest = rest.trim_start();
    let binds = rest.starts_with(':')
        || rest.starts_with(" in")
        || rest.starts_with("in ")
        || (rest.starts_with('=') && !rest.starts_with("=="));
    (!name.is_empty() && binds).then_some(name)
}

fn cursor_statement_is_block_header(source: &str, line: usize) -> bool {
    let start_line = unmatched_delimiter_statement_start_line(source, line).unwrap_or(line);
    let Some(text) = source.lines().nth(start_line) else {
        return false;
    };
    let text = text.trim_start();
    if text.starts_with('@') {
        return true;
    }
    let first_word = text
        .split(|ch: char| !is_identifier_continue(ch))
        .next()
        .unwrap_or("");
    matches!(
        first_word,
        "def"
            | "class"
            | "enum"
            | "trait"
            | "impl"
            | "extern"
            | "public"
            | "copy"
            | "if"
            | "elif"
            | "else"
            | "while"
            | "for"
            | "match"
            | "case"
            | "with"
    )
}

fn unmatched_delimiter_statement_start_line(source: &str, through_line: usize) -> Option<usize> {
    let mut delimiters = Vec::<(char, usize)>::new();
    for (line, text) in source.lines().enumerate().take(through_line + 1) {
        let mut quote = None;
        let mut escaped = false;
        for ch in text.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' && quote.is_some() {
                escaped = true;
                continue;
            }
            match quote {
                Some(active) if ch == active => quote = None,
                Some(_) => {}
                None if ch == '"' || ch == '\'' => quote = Some(ch),
                None if ch == '#' => break,
                None if matches!(ch, '(' | '[' | '{') => delimiters.push((ch, line)),
                None if matches!(ch, ')' | ']' | '}') => {
                    let expected = match ch {
                        ')' => '(',
                        ']' => '[',
                        '}' => '{',
                        _ => unreachable!(),
                    };
                    if matches!(delimiters.last(), Some((opener, _)) if *opener == expected) {
                        delimiters.pop();
                    }
                }
                None => {}
            }
        }
    }
    delimiters.first().map(|(_, line)| *line)
}

fn enclosing_function_return_placeholder(source: &str, line: usize) -> Option<String> {
    let lines = source.lines().collect::<Vec<_>>();
    let target_indent = lines
        .get(line)?
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .count();

    for candidate in (0..line).rev() {
        let text = lines[candidate];
        let indent = text.chars().take_while(|ch| ch.is_whitespace()).count();
        if indent >= target_indent {
            continue;
        }
        let trimmed = text.trim_start();
        if !trimmed.starts_with("def ") && !trimmed.starts_with("public def ") {
            continue;
        }
        let return_type = trimmed
            .split_once("->")
            .and_then(|(_, rest)| rest.split_once(':').map(|(ty, _)| ty.trim()))
            .unwrap_or("None");
        return placeholder_stmt_for_return_type(return_type);
    }

    None
}

fn placeholder_stmt_for_return_type(return_type: &str) -> Option<String> {
    match return_type {
        "None" => Some("return".to_string()),
        "bool" => Some("return false".to_string()),
        "float32" | "float64" => Some("return 0.0".to_string()),
        "str" => Some("return \"\"".to_string()),
        "Duration" => Some("return 0ms".to_string()),
        "int" | "int8" | "int16" | "int32" | "int64" | "int128" | "intsize" | "uint8"
        | "uint16" | "uint32" | "uint64" | "uint128" | "uintsize" => Some("return 0".to_string()),
        ty if ty.trim_end().ends_with("| None") => Some("return None".to_string()),
        _ => None,
    }
}

fn extract_receiver_ending_before(line_text: &str, end_index_exclusive: usize) -> Option<&str> {
    if line_text.is_empty() {
        return None;
    }

    let mut index = end_index_exclusive.min(line_text.len()).saturating_sub(1);
    let bytes = line_text.as_bytes();
    while index > 0
        && bytes
            .get(index)
            .copied()
            .unwrap_or_default()
            .is_ascii_whitespace()
    {
        index -= 1;
    }
    if bytes.get(index).copied() != Some(b'.') {
        return None;
    }

    if index == 0 {
        return None;
    }
    index -= 1;
    while index > 0
        && bytes
            .get(index)
            .copied()
            .unwrap_or_default()
            .is_ascii_whitespace()
    {
        index -= 1;
    }

    let end = index + 1;
    let start = find_receiver_start(line_text, index)?;
    Some(&line_text[start..end])
}

fn find_receiver_start(line_text: &str, index: usize) -> Option<usize> {
    let bytes = line_text.as_bytes();
    if bytes.get(index).copied() == Some(b']') {
        let opening = find_matching_open_delimiter(line_text, index)?;
        let base_end = previous_non_whitespace_index(bytes, opening);
        return base_end
            .and_then(|base_end| find_receiver_start(line_text, base_end))
            .or(Some(opening));
    }

    if bytes.get(index).copied() == Some(b')') {
        let opening = find_matching_open_delimiter(line_text, index)?;
        if let Some(base_end) = previous_non_whitespace_index(bytes, opening) {
            if receiver_token_can_precede_call(bytes[base_end]) {
                return find_receiver_start(line_text, base_end).or(Some(opening));
            }
        }
        return Some(opening);
    }

    if is_identifier_char(bytes.get(index).copied()? as char) {
        let mut cursor = index as isize;
        while cursor >= 0 {
            let ch = bytes[cursor as usize] as char;
            if is_identifier_char(ch) || ch == '.' {
                cursor -= 1;
                continue;
            }
            break;
        }
        let start = (cursor + 1) as usize;
        if bytes.get(start).copied() == Some(b'.') && cursor >= 0 {
            return find_receiver_start(line_text, cursor as usize).or(Some(start + 1));
        }
        return Some(start);
    }

    None
}

fn previous_non_whitespace_index(bytes: &[u8], before: usize) -> Option<usize> {
    (0..before)
        .rev()
        .find(|index| !bytes[*index].is_ascii_whitespace())
}

fn receiver_token_can_precede_call(byte: u8) -> bool {
    is_identifier_char(byte as char) || matches!(byte, b')' | b']')
}

fn find_matching_open_delimiter(line_text: &str, close_index: usize) -> Option<usize> {
    let bytes = line_text.as_bytes();
    let close = *bytes.get(close_index)?;
    let expected_open = match close {
        b')' => b'(',
        b']' => b'[',
        _ => return None,
    };
    let mut delimiters = Vec::new();
    let mut in_string = false;
    let mut escaped = false;

    for (index, byte) in bytes.iter().copied().enumerate().take(close_index + 1) {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }

        match byte {
            b'"' => in_string = true,
            b'(' | b'[' | b'{' => delimiters.push((byte, index)),
            b')' | b']' | b'}' => {
                let (open, opening_index) = delimiters.pop()?;
                if !matches!((open, byte), (b'(', b')') | (b'[', b']') | (b'{', b'}')) {
                    return None;
                }
                if index == close_index {
                    return (open == expected_open).then_some(opening_index);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
mod tests;

/// Lowers a written `Callable[...]`/`TaskCallable[...]` reference around an
/// already lowered `def(...)` signature; any other signature stays unknown.
fn lower_callable_type_ref(
    task: bool,
    call_kind: crate::ast::ReceiverKind,
    signature: Type,
) -> Type {
    match signature {
        Type::Function {
            params,
            return_type,
        } => Type::Callable(Box::new(crate::sema::CallableType {
            task,
            call_kind: crate::sema::closure_call_kind_for(call_kind),
            params,
            return_type: *return_type,
        })),
        _ => Type::named("Unknown"),
    }
}

/// A hidden `S.Iter` type parameter of an associated-type bound
/// `S: IntoIterator[T]`, which the implementation for `S` fixes.
fn is_hidden_assoc_param(name: &str) -> bool {
    name.contains('.')
}

/// The binding target a pattern of names and tuples spells, as a generator
/// expression's target becomes; `None` for any other pattern.
fn pattern_binding_target(pattern: &Pattern) -> Option<crate::ast::BindingTarget> {
    match pattern {
        Pattern::Binding(binding) => Some(crate::ast::BindingTarget::Name {
            name: binding.name.clone(),
            span: binding.span,
        }),
        Pattern::Wildcard(span) => Some(crate::ast::BindingTarget::Name {
            name: "_".to_string(),
            span: *span,
        }),
        Pattern::Tuple(tuple) => Some(crate::ast::BindingTarget::Tuple {
            elements: tuple
                .elements
                .iter()
                .map(pattern_binding_target)
                .collect::<Option<Vec<_>>>()?,
            span: tuple.span,
        }),
        _ => None,
    }
}
