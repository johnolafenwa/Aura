//! Checked declarations, module inventory, and program checking.

use super::TypeSourceRef;
use super::{
    collect_type_ref_type_params, lower_supertraits, lower_trait_bounds,
    lower_trait_bounds_with_self, lower_type, lower_type_with_self, merge_trait_bounds,
    merged_type_param_scope, recursive_field_message, reject_builtin_trait_method_collisions,
    reject_reserved_type_name, resolve_param_passings,
    rng_clone_obligation_params_in_context_with_modules, rng_clone_safety_in_context_with_modules,
    self_type_substitutions, substitute_trait_bounds, substitute_type, type_contains_named,
    type_is_copy_in_context_with_modules, type_param_scope,
    type_reaches_class_through_non_indirect_fields, validate_ffi_signature, validate_params,
    validate_type_params, view_return_contract_key, AssignStmt, AssignTarget, BTreeMap, BTreeSet,
    BuiltinClassConstructor, BuiltinFunction, ClassDecl, ClosureId, ClosureInfo, ComprehensionId,
    ComprehensionInfo, Diagnostic, EnumDecl, Expr, ExprKind, FunctionChecker, FunctionDecl,
    HashMap, ImplDecl, Item, Module, Rc, ReceiverKind, RefCell, Result, RngCloneSafety, Stmt,
    TraitBound, TraitDecl, Type, TypeDefinitions,
};

#[derive(Clone, Debug)]
pub struct Program {
    pub(crate) machine_target: Option<crate::FreestandingTarget>,
    pub module: Module,
    pub module_name: String,
    pub source_path: Option<String>,
    pub aliases: BTreeMap<String, AliasInfo>,
    pub type_definitions: TypeDefinitions,
    pub classes: BTreeMap<String, ClassInfo>,
    pub enums: BTreeMap<String, EnumInfo>,
    pub functions: BTreeMap<String, FunctionInfo>,
    /// Module constants visible by their source-level local names. Imported
    /// aliases retain the defining module and storage identity in ConstantInfo.
    pub constants: BTreeMap<String, ConstantInfo>,
    /// Dependency-first, import-source-order plan for eager module constant
    /// initialization. The file loader replaces the local-only seed with the
    /// complete transitive plan for an entry program.
    pub constant_init_plan: Vec<ConstantInfo>,
    pub frozen_constants: BTreeMap<String, crate::const_eval::FrozenValue>,
    /// The native libraries the program's packages name under `[ffi]`. The
    /// file loader fills it in for an entry program in a package.
    pub foreign_link: crate::package::ForeignLinkPlan,
    pub extern_functions: BTreeMap<String, ExternFunctionInfo>,
    pub opaque_handles: BTreeMap<String, OpaqueHandleInfo>,
    pub traits: BTreeMap<String, TraitInfo>,
    pub trait_impls: Vec<TraitImplInfo>,
    pub imported_modules: BTreeMap<String, ModuleNamespace>,
    pub module_registry: BTreeMap<String, ModuleNamespace>,
    /// Canonical nominal identities for names visible in the checked module.
    /// Imported aliases map to their defining module, while local names map
    /// to themselves. Tooling uses this to mirror checker type identity.
    pub canonical_type_names: BTreeMap<String, String>,
    /// Closure-conversion metadata for lambdas defined by this module.
    ///
    /// The key carries the defining module and callable owner so identical
    /// source positions in different files or bodies cannot collide.
    pub closures: BTreeMap<ClosureId, ClosureInfo>,
    /// Checked result and clause-binding types for comprehensions defined by
    /// this module. MIR lowering consumes these rather than reimplementing
    /// progressively scoped iterable inference.
    pub comprehensions: BTreeMap<ComprehensionId, ComprehensionInfo>,
    pub top_level_stmts: Vec<Stmt>,
    /// Source positions of property reads, each rewritten into a call of
    /// its getter (line and column of the property name).
    pub property_reads: BTreeSet<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct AliasInfo {
    pub module_name: String,
    pub decl: crate::ast::TypeAliasDecl,
    pub target: Type,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    /// A callable alias's contract as a bodyless function over the
    /// callable's parameters, which the checker and `aura verify` read like
    /// any other contract.
    pub contract: Option<FunctionInfo>,
}

impl AliasInfo {
    /// The alias target with its type parameters replaced by `args`.
    pub(crate) fn specialized_target(
        &self,
        args: &[Type],
        span: crate::diag::Span,
        module_name: &str,
        canonical_names: &BTreeMap<String, String>,
        budget: &super::type_budget::ExpansionBudget,
    ) -> Result<Type> {
        if args.len() != self.decl.type_params.len() {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "type alias `{}` expects {} type arguments, found {}",
                    self.decl.name,
                    self.decl.type_params.len(),
                    args.len()
                ),
            ));
        }
        let substitutions = super::substitutions_from_decl_type_args(&self.decl.type_params, args);
        budget.check_substitution(&self.target, &substitutions, span)?;
        budget.check_substitution_key(
            &self.target,
            &substitutions,
            module_name,
            canonical_names,
            span,
        )?;
        Ok(super::substitute_alias_type(
            &self.target,
            &substitutions,
            module_name,
            canonical_names,
        ))
    }

    /// A constructor alias reuses the expanded nominal constructor. No scalar
    /// or union constructor is synthesized by this adapter.
    pub(crate) fn constructor_callee(
        &self,
        type_args: Option<&[Type]>,
        span: crate::diag::Span,
        module_name: &str,
        canonical_names: &BTreeMap<String, String>,
        budget: &super::type_budget::ExpansionBudget,
    ) -> Result<Option<Expr>> {
        let target = match type_args {
            Some(args) => {
                self.specialized_target(args, span, module_name, canonical_names, budget)?
            }
            None => {
                budget.check_substitution(&self.target, &HashMap::new(), span)?;
                self.target.clone()
            }
        };
        let Type::Named(name, args) = target else {
            return Ok(None);
        };
        let base = Expr {
            kind: ExprKind::Name(name),
            span,
        };
        if args.is_empty()
            || (type_args.is_none() && args.iter().any(super::has_unresolved_type_params))
        {
            return Ok(Some(base));
        }
        let type_args = args
            .iter()
            .map(|arg| arg.source_type_ref(span))
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(Expr {
            kind: ExprKind::Specialize {
                expr: Box::new(base),
                type_args,
            },
            span,
        }))
    }
}

#[derive(Clone, Debug)]
pub struct ConstantInfo {
    pub state: Option<std::sync::Arc<super::StateImage>>,
    pub module_name: String,
    pub decl: crate::ast::ConstantDecl,
    pub ty: Type,
}

impl Program {
    pub(crate) fn aliases_in_scope(&self) -> impl Iterator<Item = (&String, &AliasInfo)> {
        self.type_definitions
            .imported_aliases
            .iter()
            .chain(self.aliases.iter())
    }

    pub(crate) fn alias_info(&self, name: &str, module_name: &str) -> Option<&AliasInfo> {
        if module_name == self.module_name {
            self.aliases
                .get(name)
                .or_else(|| self.type_definitions.imported_aliases.get(name))
        } else {
            self.module_registry
                .get(module_name)
                .and_then(|namespace| namespace.all_aliases.get(name))
        }
    }
    /// The nominal constructor an `Alias(...)` or `Alias[T](...)` call expands
    /// to, for tooling that mirrors the checker's call resolution. A fresh
    /// default budget applies; capacity failures and non-constructor targets
    /// yield `None`.
    pub(crate) fn expand_alias_constructor(
        &self,
        alias: &AliasInfo,
        type_args: Option<&[Type]>,
        span: crate::diag::Span,
    ) -> Option<Expr> {
        alias
            .constructor_callee(
                type_args,
                span,
                &self.module_name,
                &self.canonical_type_names,
                &super::type_budget::ExpansionBudget::default(),
            )
            .ok()
            .flatten()
    }

    pub(crate) fn resolve_alias_type(
        &self,
        name: &str,
        args: &[Type],
        module_name: &str,
    ) -> Option<Type> {
        let alias = self.alias_info(name, module_name)?;
        if alias.decl.type_params.len() != args.len() {
            return None;
        }
        let substitutions = super::substitutions_from_decl_type_args(&alias.decl.type_params, args);
        Some(super::substitute_alias_type(
            &alias.target,
            &substitutions,
            module_name,
            &self.canonical_type_names,
        ))
    }
    pub fn closure_info(&self, id: &ClosureId) -> Option<&ClosureInfo> {
        self.closures.get(id)
    }
}

#[derive(Clone, Debug)]
pub struct ClassInfo {
    pub module_name: String,
    /// True only for classes synthesized by a builtin module namespace.
    /// A user module may have the same logical name without acquiring builtin behavior.
    pub is_builtin: bool,
    /// True for classes defined in the standard library source bundled in the compiler.
    pub is_builtin_source: bool,
    pub decl: ClassDecl,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    pub fields: BTreeMap<String, FieldInfo>,
    pub methods: BTreeMap<String, MethodInfo>,
}

impl ClassInfo {
    pub(crate) fn is_deque(&self) -> bool {
        self.is_builtin_source && self.module_name == "collections" && self.decl.name == "Deque"
    }

    pub(crate) fn builtin_constructor(&self) -> Option<BuiltinClassConstructor> {
        self.is_builtin
            .then(|| BuiltinClassConstructor::resolve(&self.module_name, &self.decl.name))
            .flatten()
    }

    /// The class's `__init__`, whose parameters define the class call
    /// (ADR-0059). Declaration checking has already validated its shape, so a
    /// method of this name is always an initializer.
    pub(crate) fn initializer(&self) -> Option<&MethodInfo> {
        self.methods.get(INITIALIZER_NAME)
    }
}

/// The reserved method name of a class initializer.
pub(crate) const INITIALIZER_NAME: &str = "__init__";

const INITIALIZER_SHAPE_HELP: &str = "write `def __init__(self, ...)`; the class call supplies the object, and the body assigns its fields";

/// Rejects every `__init__` declaration whose shape is not
/// `def __init__(self, ...)` with ordinary parameters (`AU2016`). The result
/// annotation is checked once its type is lowered.
/// The contract of a callable alias as a bodyless function: the alias must
/// name a plain callable type whose parameters all have names and none is
/// `mut`.
fn callable_contract_decl(alias: &crate::ast::TypeAliasDecl) -> Result<FunctionDecl> {
    let error = |message: &str| Diagnostic::coded_at("AU2048", alias.contracts[0].span, message);
    if !alias.type_params.is_empty() {
        return Err(error(
            "a contract on a generic type alias is not supported yet",
        ));
    }
    let signature = match &alias.target.kind {
        crate::ast::TypeRefKind::Callable { signature, .. } => signature.as_ref(),
        _ => &alias.target,
    };
    let crate::ast::TypeRefKind::Function {
        params,
        return_type,
        view_return: None,
    } = &signature.kind
    else {
        return Err(error(
            "only a callable type such as `Callable[def(n: int64) -> int64]` can have a contract",
        ));
    };
    let mut decl_params = Vec::new();
    for param in params {
        let Some(name) = &param.name else {
            return Err(error(
                "a callable type with a contract names each parameter, as in `def(n: int64)`",
            ));
        };
        if param.mode == crate::ast::ParamMode::BorrowMut {
            return Err(error(
                "a callable type with a contract cannot take a `mut` parameter yet",
            ));
        }
        decl_params.push(crate::ast::Param {
            name: name.clone(),
            mode: param.mode,
            ty: param.ty.clone(),
            default: None,
            keyword_only: param.keyword_only,
            span: param.span,
        });
    }
    Ok(FunctionDecl {
        public: alias.public,
        name: alias.name.clone(),
        type_params: Vec::new(),
        type_param_bounds: BTreeMap::new(),
        receiver: None,
        params: decl_params,
        return_type: return_type.as_ref().clone(),
        view_return: None,
        body: Vec::new(),
        span: alias.span,
        property: None,
        decorators: Vec::new(),
        proof: None,
        machine: None,
        doc: None,
        contracts: alias.contracts.clone(),
        spec: false,
        lemma: false,
        opaque: false,
        allowed_lints: Vec::new(),
        export: None,
    })
}

fn validate_initializer_declaration(method: &FunctionDecl) -> Result<()> {
    if method.receiver != Some(ReceiverKind::Borrow) {
        return Err(Diagnostic::coded_at(
            "AU2016",
            method.span,
            "initializer must be `def __init__(self, ...)` with a bare `self` receiver",
        )
        .with_help(INITIALIZER_SHAPE_HELP));
    }
    if !method.type_params.is_empty() {
        return Err(Diagnostic::coded_at(
            "AU2016",
            method.span,
            "initializer `__init__` cannot declare its own type parameters",
        )
        .with_help("declare the type parameters on the class; the class call infers them"));
    }
    if method.view_return.is_some() {
        return Err(initializer_result_annotation_error(method));
    }
    Ok(())
}

fn initializer_result_annotation_error(method: &FunctionDecl) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2016",
        method.return_type.span,
        "initializer `__init__` cannot declare a result type",
    )
    .with_help(
        "the class call returns the new object; use a named factory returning `Result[Class, Error]` for fallible construction",
    )
}

#[derive(Clone, Debug)]
pub struct FieldInfo {
    pub public: bool,
    pub ty: Type,
    pub span: crate::diag::Span,
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    pub module_name: String,
    pub decl: EnumDecl,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    pub variants: BTreeMap<String, EnumVariantInfo>,
}

#[derive(Clone, Debug)]
pub struct EnumVariantInfo {
    pub payloads: Vec<EnumPayloadFieldInfo>,
    pub named_payloads: bool,
    pub span: crate::diag::Span,
}

#[derive(Clone, Debug)]
pub struct EnumPayloadFieldInfo {
    pub name: Option<String>,
    pub ty: Type,
    pub span: crate::diag::Span,
}

#[derive(Clone, Debug)]
pub struct FunctionInfo {
    pub module_name: String,
    pub decl: FunctionDecl,
    pub signature: FunctionSignature,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
}

#[derive(Clone, Debug)]
pub struct ExternFunctionInfo {
    pub module_name: String,
    pub decl: crate::ast::ExternFunctionDecl,
    pub signature: FunctionSignature,
    /// The declaration's trusted contract as a bodyless function, which
    /// the checker and `aura verify` read like any other contract.
    pub contract_decl: Option<FunctionDecl>,
    /// One entry for each parameter: the C layout of an `extern "C" class`
    /// parameter, which crosses by value, or by pointer when it is `mut`.
    pub c_struct_params: Vec<Option<crate::c_layout::CStruct>>,
    /// The C layout of an `extern "C" class` result.
    pub c_struct_result: Option<crate::c_layout::CStruct>,
    /// For each opaque handle type the signature names that declares a
    /// `drop` function, the C symbol of that function.
    pub handle_drops: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct OpaqueHandleInfo {
    pub module_name: String,
    pub decl: crate::ast::ExternOpaqueClassDecl,
    /// The C symbol of the declaration's `drop` function.
    pub drop_symbol: Option<String>,
}

#[derive(Clone, Debug)]
pub struct MethodInfo {
    pub decl: FunctionDecl,
    pub signature: FunctionSignature,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
}

#[derive(Clone, Debug)]
pub struct TraitInfo {
    pub module_name: String,
    pub decl: TraitDecl,
    pub supertraits: Vec<TraitBound>,
    pub methods: BTreeMap<String, TraitMethodInfo>,
    /// The bounds of each associated type, by its hidden type parameter
    /// (`Self.Name`), in the trait's own module.
    pub assoc_bounds: Vec<(String, Vec<TraitBound>)>,
}

#[derive(Clone, Debug)]
pub struct TraitMethodInfo {
    pub decl: FunctionDecl,
    pub signature: FunctionSignature,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
}

#[derive(Clone, Debug)]
pub struct TraitImplInfo {
    pub module_name: String,
    pub decl: ImplDecl,
    pub type_params: Vec<String>,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    pub trait_name: String,
    pub trait_args: Vec<Type>,
    pub for_type: Type,
    pub methods: BTreeMap<String, TraitImplMethodInfo>,
    /// Whether this implements the prelude `Display` trait, so rendering
    /// dispatches to it.
    pub display: bool,
}

#[derive(Clone, Debug)]
pub struct TraitImplMethodInfo {
    pub decl: FunctionDecl,
    pub signature: FunctionSignature,
    pub type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
}

#[derive(Clone, Debug)]
pub enum ImportedBinding {
    Alias(AliasInfo),
    Function(FunctionInfo),
    ExternFunction(ExternFunctionInfo),
    OpaqueHandle(OpaqueHandleInfo),
    Class(ClassInfo),
    Enum(EnumInfo),
    Trait(TraitInfo),
    Constant(ConstantInfo),
    Module(ModuleNamespace),
}

#[derive(Clone, Debug)]
pub struct ModuleNamespace {
    pub union_injections: BTreeMap<super::UnionInjectionId, super::UnionInjection>,
    pub narrowed_reads: BTreeMap<super::NarrowedReadId, super::NarrowedRead>,
    pub type_param_calls: BTreeMap<super::TypeParamCallId, super::TypeParamCall>,
    pub all_aliases: BTreeMap<String, AliasInfo>,
    pub aliases: BTreeMap<String, AliasInfo>,
    pub name: String,
    pub path: String,
    pub source_path: Option<String>,
    pub modules: BTreeMap<String, ModuleNamespace>,
    pub functions: BTreeMap<String, FunctionInfo>,
    pub constants: BTreeMap<String, ConstantInfo>,
    pub extern_functions: BTreeMap<String, ExternFunctionInfo>,
    pub opaque_handles: BTreeMap<String, OpaqueHandleInfo>,
    pub classes: BTreeMap<String, ClassInfo>,
    pub enums: BTreeMap<String, EnumInfo>,
    pub traits: BTreeMap<String, TraitInfo>,
    pub trait_impls: Vec<TraitImplInfo>,
    pub all_functions: BTreeMap<String, FunctionInfo>,
    pub all_constants: BTreeMap<String, ConstantInfo>,
    /// Constants of other modules that `from` imports name here.
    pub imported_constants: BTreeMap<String, ConstantInfo>,
    pub all_extern_functions: BTreeMap<String, ExternFunctionInfo>,
    pub all_opaque_handles: BTreeMap<String, OpaqueHandleInfo>,
    pub all_classes: BTreeMap<String, ClassInfo>,
    pub all_enums: BTreeMap<String, EnumInfo>,
    pub all_traits: BTreeMap<String, TraitInfo>,
    pub imported_modules: BTreeMap<String, ModuleNamespace>,
    /// Closure metadata exported with this module's callable bodies.
    pub closures: BTreeMap<ClosureId, ClosureInfo>,
    /// Comprehension metadata exported with this module's callable bodies.
    pub comprehensions: BTreeMap<ComprehensionId, ComprehensionInfo>,
}

#[derive(Clone, Debug)]
pub struct ModuleContext {
    pub module_name: String,
    pub imported_bindings: BTreeMap<String, ImportedBinding>,
    pub module_registry: BTreeMap<String, ModuleNamespace>,
    pub is_entry_module: bool,
}

impl Default for ModuleContext {
    fn default() -> Self {
        Self {
            module_name: String::new(),
            imported_bindings: BTreeMap::new(),
            module_registry: BTreeMap::new(),
            is_entry_module: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FunctionSignature {
    pub params: Vec<Type>,
    /// Parameter conventions resolved from the declaration before any
    /// generic substitution is applied.
    pub param_passings: Vec<ReceiverKind>,
    pub return_type: Type,
    /// Generic type parameters that must not resolve to a type containing
    /// non-cloneable `random.Rng` state. These obligations are inferred from
    /// clone-producing operations in the callable body and propagated through
    /// generic calls.
    pub rng_clone_safe_type_params: BTreeSet<String>,
    /// Generic type parameters whose concrete substitutions must support
    /// equality. These obligations are inferred from equality-bearing
    /// operations in the callable body and propagated through generic calls.
    pub array_equality_safe_type_params: BTreeSet<String>,
}

// This checker accepts already-authorized module context and therefore stays
// crate-private. Public callers must use the source wrappers (which reject
// unmanifested FFI) or path APIs (which enforce package opt-in and reports).
pub(crate) fn check_with_context(module: Module, context: ModuleContext) -> Result<Program> {
    check_with_profile(module, context, false, CheckedFor::Build)
}

/// What a check is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CheckedFor {
    /// The program is built, run or verified, so its iteration has the forms
    /// that run fast.
    Build,
    /// Only the errors, warnings and types count. The module is checked as
    /// written, which takes fewer passes and finds the same.
    Errors,
}

pub(crate) fn check_with_profile(
    module: Module,
    context: ModuleContext,
    freestanding: bool,
    checked_for: CheckedFor,
) -> Result<Program> {
    if !freestanding {
        if let Some(cell) = module.constants.iter().find(|decl| decl.mutable) {
            return Err(Diagnostic::coded_at("AU3030", cell.span, "hosted module bindings are immutable")
                .with_help("share an immutable sync.AtomicInt or sync.Mutex binding, or keep the value local to its task"));
        }
    }
    if let Some(span) = module.asm_span {
        crate::inline_asm::target_at(span)?;
    }
    let mut module = module;
    if freestanding {
        module.use_freestanding_c_layout();
    }
    let mut context = context;
    // A prelude name is imported only into a module that needs it: a check
    // that fails for want of one (an unknown `Ord`, `Add`, or `From`, or a
    // `Result` method) is retried with that name imported from `prelude`.
    loop {
        let result = match checked_for {
            CheckedFor::Build => check_with_context_unprefaced(module.clone(), context.clone()),
            CheckedFor::Errors => {
                check_pipeline(module.clone(), context.clone(), None, checked_for)
            }
        };
        let error = match result {
            Ok(program) => return Ok(program),
            Err(error) => error,
        };
        let Some(name) = super::prelude::missing_name(&error, &module, &context) else {
            return Err(error);
        };
        super::prelude::import_name(&mut module, &mut context, name)?;
    }
}

#[cfg(test)]
thread_local! {
    /// Why each module whose fast iteration forms did not check fell back
    /// to the module as written, so tests can see that a form stays fast.
    pub(crate) static FAST_FALLBACKS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn check_with_context_unprefaced(module: Module, context: ModuleContext) -> Result<Program> {
    // Fast iteration forms are an optimization: when the module with them
    // added does not check, the module is checked as written, so its
    // diagnostics are the ones the author's code earns.
    let built = CheckedFor::Build;
    let facts = super::iterator_fast::Facts::default();
    let module_name = if context.module_name.is_empty() {
        "<main>".to_string()
    } else {
        context.module_name.clone()
    };
    for extended in [true, false] {
        // A generator whose form does not check is left as it is, and the
        // others are tried again.
        for _ in 0..FAST_ATTEMPTS {
            let mut fast = super::iterator_fast::expand(&module, &context, extended, &facts);
            // Some generators need types only a check can tell.
            // An answer can bring up the next question.
            for _ in 0..FACT_ROUNDS {
                if !facts.wanted() {
                    break;
                }
                let answer = || check_pipeline(module.clone(), context.clone(), None, built);
                facts.answer(&module_name, answer);
                fast = super::iterator_fast::expand(&module, &context, extended, &facts);
            }
            let Some((fast_module, fast_context)) = fast else {
                break;
            };
            match check_pipeline(fast_module, fast_context, None, built) {
                Ok(program) => return Ok(program),
                Err(error) => {
                    let again = extended && facts.refuse(&module, &error);
                    #[cfg(test)]
                    FAST_FALLBACKS.with(|fallbacks| fallbacks.borrow_mut().push(error.message));
                    if !again {
                        break;
                    }
                }
            }
        }
    }
    check_pipeline(module, context, None, built)
}

/// How often the module is checked as written for the types the fast forms
/// ask for.
const FACT_ROUNDS: usize = 3;

/// How often the module is checked with fast forms, each time without the
/// generator the last error was in.
const FAST_ATTEMPTS: usize = 4;

pub(super) fn check_pipeline(
    module: Module,
    context: ModuleContext,
    recovery: Option<&Rc<super::diagnostics::Recovery>>,
    checked_for: CheckedFor,
) -> Result<Program> {
    let mut module = module;
    let mut context = context;
    let generators = super::generators::expand(&mut module, &mut context)?;
    let decorated = super::decorators::expand(&mut module)?;
    let modules = super::tensor_derive::expand(&mut module, &mut context)?;
    let traits = super::std_derive::expand(&mut module, &mut context)?;
    let derived = super::json_derive::expand(&mut module, &mut context)?;
    super::assoc_bounds::expand(&mut module, &mut context);
    let result = super::iterator_loops::check_with_iterator_loops(
        module,
        context,
        checked_for,
        |module, context| {
            super::property_reads::check_with_property_reads(module, context, |module, context| {
                if let Some(recovery) = recovery {
                    recovery.reset();
                }
                check_with_context_once(module, context, recovery)
            })
        },
    );
    let map = |error| {
        generators.map_error(
            decorated.map_error(traits.map_error(derived.map_error(modules.map_error(error)))),
        )
    };
    if let Some(recovery) = recovery {
        recovery.map_errors(map);
    }
    result.map_err(map)
}

fn check_with_context_once(
    module: Module,
    context: ModuleContext,
    recovery: Option<&Rc<super::diagnostics::Recovery>>,
) -> Result<Program> {
    let module_name = if context.module_name.is_empty() {
        "<main>".to_string()
    } else {
        context.module_name.clone()
    };
    let mut type_names = TypeDefinitions::default();
    type_names.module_name = module_name.clone();
    let mut type_arities = BTreeMap::<String, usize>::new();
    let mut canonical_type_names = BTreeMap::<String, String>::new();
    let mut item_names = BTreeMap::<String, (&'static str, crate::diag::Span)>::new();
    let mut imported_modules = BTreeMap::new();

    let mut aliases = BTreeMap::new();
    let mut imported_functions = BTreeMap::new();
    let mut constants = BTreeMap::new();
    let mut imported_extern_functions = BTreeMap::new();
    let mut imported_opaque_handles = BTreeMap::new();
    let mut imported_classes = BTreeMap::new();
    let mut imported_enums = BTreeMap::new();
    let mut imported_traits = BTreeMap::new();

    for (name, binding) in &context.imported_bindings {
        match binding {
            ImportedBinding::Alias(alias) => {
                item_names.insert(name.clone(), ("type alias", alias.decl.span));
                type_names.insert(name.clone(), alias.decl.span);
                type_arities.insert(name.clone(), alias.decl.type_params.len());
                type_names
                    .imported_aliases
                    .insert(name.clone(), alias.clone());
                aliases.insert(name.clone(), alias.clone());
                if let Some(namespace) = context.module_registry.get(&alias.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
            }
            ImportedBinding::Function(function) => {
                item_names.insert(name.clone(), ("function", function.decl.span));
                if let Some(namespace) = context.module_registry.get(&function.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
                imported_functions.insert(name.clone(), function.clone());
            }
            ImportedBinding::ExternFunction(function) => {
                item_names.insert(name.clone(), ("extern function", function.decl.name_span));
                if let Some(namespace) = context.module_registry.get(&function.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
                imported_extern_functions.insert(name.clone(), function.clone());
            }
            ImportedBinding::OpaqueHandle(handle) => {
                canonical_type_names.insert(
                    name.clone(),
                    format!("{}.{}", handle.module_name, handle.decl.name),
                );
                type_names.insert(name.clone(), handle.decl.span);
                type_arities.insert(name.clone(), 0);
                item_names.insert(name.clone(), ("opaque class", handle.decl.name_span));
                if let Some(namespace) = context.module_registry.get(&handle.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
                imported_opaque_handles.insert(name.clone(), handle.clone());
            }
            ImportedBinding::Class(class_info) => {
                canonical_type_names.insert(
                    name.clone(),
                    format!("{}.{}", class_info.module_name, class_info.decl.name),
                );
                if class_info.decl.c_layout {
                    type_names.c_class_names.insert(format!(
                        "{}.{}",
                        class_info.module_name, class_info.decl.name
                    ));
                }
                type_names.insert(name.clone(), class_info.decl.span);
                type_arities.insert(name.clone(), class_info.decl.type_params.len());
                item_names.insert(name.clone(), ("class", class_info.decl.span));
                if let Some(namespace) = context.module_registry.get(&class_info.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
                imported_classes.insert(name.clone(), class_info.clone());
            }
            ImportedBinding::Enum(enum_info) => {
                canonical_type_names.insert(
                    name.clone(),
                    format!("{}.{}", enum_info.module_name, enum_info.decl.name),
                );
                type_names.insert(name.clone(), enum_info.decl.span);
                type_arities.insert(name.clone(), enum_info.decl.type_params.len());
                item_names.insert(name.clone(), ("enum", enum_info.decl.span));
                if let Some(namespace) = context.module_registry.get(&enum_info.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
                imported_enums.insert(name.clone(), enum_info.clone());
            }
            ImportedBinding::Trait(trait_info) => {
                type_names.non_value_names.insert(name.clone());
                type_names.register_imported_trait(name, trait_info);
                canonical_type_names.insert(
                    name.clone(),
                    format!("{}.{}", trait_info.module_name, trait_info.decl.name),
                );
                type_names.insert(name.clone(), trait_info.decl.span);
                type_arities.insert(name.clone(), trait_info.decl.type_params.len());
                item_names.insert(name.clone(), ("trait", trait_info.decl.span));
                if let Some(namespace) = context.module_registry.get(&trait_info.module_name) {
                    register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                }
                imported_traits.insert(name.clone(), trait_info.clone());
            }
            ImportedBinding::Constant(constant) => {
                item_names.insert(name.clone(), ("module constant", constant.decl.span));
                constants.insert(name.clone(), constant.clone());
            }
            ImportedBinding::Module(namespace) => {
                item_names.insert(name.clone(), ("module", crate::diag::Span::new(1, 1)));
                register_module_namespace_types(namespace, &mut type_names, &mut type_arities);
                register_visible_namespace_types(
                    namespace,
                    name,
                    &mut type_names,
                    &mut type_arities,
                    &mut canonical_type_names,
                );
                register_visible_namespace_traits(namespace, name, &mut imported_traits);
                imported_modules.insert(name.clone(), namespace.clone());
            }
        }
    }

    for item in &module.items {
        match item {
            Item::TypeAlias(alias) => {
                reject_reserved_type_name(&alias.name, alias.span)?;
                validate_type_params(&alias.type_params, alias.span, "type alias")?;
                if let Some((kind, existing)) =
                    item_names.insert(alias.name.clone(), ("type alias", alias.span))
                {
                    return Err(Diagnostic::at(
                        alias.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            alias.name, kind, existing
                        ),
                    ));
                }
                type_names.insert(alias.name.clone(), alias.span);
                type_arities.insert(alias.name.clone(), alias.type_params.len());
                type_names.aliases.insert(alias.name.clone(), alias.clone());
            }
            Item::Class(class_decl) => {
                reject_reserved_type_name(&class_decl.name, class_decl.span)?;
                if let Some((kind, existing)) =
                    item_names.insert(class_decl.name.clone(), ("class", class_decl.span))
                {
                    return Err(Diagnostic::at(
                        class_decl.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            class_decl.name, kind, existing
                        ),
                    ));
                }
                if class_decl.c_layout {
                    type_names.c_class_names.insert(class_decl.name.clone());
                }
                type_names.insert(class_decl.name.clone(), class_decl.span);
                type_arities.insert(class_decl.name.clone(), class_decl.type_params.len());
                canonical_type_names.insert(class_decl.name.clone(), class_decl.name.clone());
            }
            Item::Enum(enum_decl) => {
                reject_reserved_type_name(&enum_decl.name, enum_decl.span)?;
                if let Some((kind, existing)) =
                    item_names.insert(enum_decl.name.clone(), ("enum", enum_decl.span))
                {
                    return Err(Diagnostic::at(
                        enum_decl.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            enum_decl.name, kind, existing
                        ),
                    ));
                }
                type_names.insert(enum_decl.name.clone(), enum_decl.span);
                type_arities.insert(enum_decl.name.clone(), enum_decl.type_params.len());
                canonical_type_names.insert(enum_decl.name.clone(), enum_decl.name.clone());
            }
            Item::ExternOpaqueClass(class_decl) => {
                reject_reserved_type_name(&class_decl.name, class_decl.span)?;
                if let Some((kind, existing)) =
                    item_names.insert(class_decl.name.clone(), ("opaque class", class_decl.span))
                {
                    return Err(Diagnostic::at(
                        class_decl.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            class_decl.name, kind, existing
                        ),
                    ));
                }
                type_names.insert(class_decl.name.clone(), class_decl.span);
                type_arities.insert(class_decl.name.clone(), 0);
                canonical_type_names.insert(class_decl.name.clone(), class_decl.name.clone());
            }
            Item::ExternFunction(function_decl) => {
                if BuiltinFunction::from_name(&function_decl.name).is_some() {
                    return Err(Diagnostic::coded_at(
                        "AU2007",
                        function_decl.span,
                        format!(
                            "`{}` is a builtin function name and cannot be redefined",
                            function_decl.name
                        ),
                    ));
                }
                if let Some((kind, existing)) = item_names.insert(
                    function_decl.name.clone(),
                    ("extern function", function_decl.span),
                ) {
                    return Err(Diagnostic::at(
                        function_decl.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            function_decl.name, kind, existing
                        ),
                    ));
                }
            }
            Item::Function(function_decl) => {
                super::property_reads::reject_property_outside_class(
                    function_decl,
                    "a module-level function",
                )?;
                if BuiltinFunction::from_name(&function_decl.name).is_some() {
                    return Err(Diagnostic::coded_at(
                        "AU2007",
                        function_decl.span,
                        format!(
                            "`{}` is a builtin function name and cannot be redefined",
                            function_decl.name
                        ),
                    ));
                }
                if let Some((kind, existing)) =
                    item_names.insert(function_decl.name.clone(), ("function", function_decl.span))
                {
                    return Err(Diagnostic::at(
                        function_decl.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            function_decl.name, kind, existing
                        ),
                    ));
                }
            }
            Item::Trait(trait_decl) => {
                type_names.non_value_names.insert(trait_decl.name.clone());
                type_names.register_local_trait(trait_decl);
                reject_reserved_type_name(&trait_decl.name, trait_decl.span)?;
                if let Some((kind, existing)) =
                    item_names.insert(trait_decl.name.clone(), ("trait", trait_decl.span))
                {
                    return Err(Diagnostic::at(
                        trait_decl.span,
                        format!(
                            "duplicate item `{}` (previously declared as {} at {})",
                            trait_decl.name, kind, existing
                        ),
                    ));
                }
            }
            Item::Impl(_) => {}
        }
    }

    let alias_order = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeAlias(alias) => Some(alias.name.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    type_names.validate_alias_cycles(&alias_order)?;
    for name in &alias_order {
        let alias = &type_names.aliases[name];
        let target = lower_type(
            &alias.target,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &type_param_scope(&alias.type_params),
        )?;
        super::types::reject_span_type(&target, alias.target.span, "a type alias target")?;
        let contract = if alias.contracts.is_empty() {
            None
        } else {
            let decl = callable_contract_decl(alias)?;
            let lower = |ty: &crate::ast::TypeRef| {
                lower_type(
                    ty,
                    &type_names,
                    &type_arities,
                    &canonical_type_names,
                    &BTreeMap::new(),
                )
            };
            let params = decl
                .params
                .iter()
                .map(|param| lower(&param.ty))
                .collect::<Result<Vec<_>>>()?;
            let return_type = lower(&decl.return_type)?;
            Some(FunctionInfo {
                module_name: module_name.clone(),
                signature: FunctionSignature {
                    params,
                    param_passings: resolve_param_passings(&decl.params),
                    return_type,
                    rng_clone_safe_type_params: BTreeSet::new(),
                    array_equality_safe_type_params: BTreeSet::new(),
                },
                decl,
                type_param_bounds: BTreeMap::new(),
            })
        };
        aliases.insert(
            name.clone(),
            AliasInfo {
                module_name: module_name.clone(),
                decl: alias.clone(),
                target,
                type_param_bounds: BTreeMap::new(),
                contract,
            },
        );
    }

    let mut traits = imported_traits.clone();
    bind_imported_supertraits(&mut traits, &module_name, &context.module_registry);
    for item in &module.items {
        let Item::Trait(trait_decl) = item else {
            continue;
        };
        validate_type_params(&trait_decl.type_params, trait_decl.span, "trait")?;
        let trait_type_param_scope = type_param_scope(&trait_decl.type_params);
        let self_placeholder = Type::TypeParam("Self".to_string());
        let supertraits = lower_supertraits(
            &trait_decl.supertraits,
            &traits,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &trait_type_param_scope,
            Some(&self_placeholder),
        )?;
        let mut assoc_bounds = Vec::new();
        for assoc in &trait_decl.assoc_types {
            let bounds = lower_supertraits(
                &assoc.bounds,
                &traits,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &trait_type_param_scope,
                Some(&self_placeholder),
            )?;
            assoc_bounds.push((crate::ast::assoc_type_param_name(&assoc.name), bounds));
        }
        let mut methods = BTreeMap::new();
        for method in &trait_decl.methods {
            if method.name == super::DROP_HOOK {
                return Err(Diagnostic::coded_at(
                    "AU2065",
                    method.span,
                    "drop hook must be an inherent class method",
                ));
            }
            if method.name == INITIALIZER_NAME {
                return Err(Diagnostic::coded_at(
                    "AU2016",
                    method.span,
                    "`__init__` cannot be a trait member",
                )
                .with_help("declare `def __init__(self, ...)` on each class instead"));
            }
            super::property_reads::reject_property_outside_class(
                method,
                &format!("a method of trait `{}`", trait_decl.name),
            )?;
            validate_type_params(&method.type_params, method.span, "trait method")?;
            validate_params(
                method.receiver,
                &method.params,
                &format!("trait method `{}`", method.name),
            )?;
            let method_type_param_scope =
                merged_type_param_scope(&trait_type_param_scope, &method.type_params);
            let params = method
                .params
                .iter()
                .map(|param| {
                    lower_type_with_self(
                        &param.ty,
                        &type_names,
                        &type_arities,
                        &canonical_type_names,
                        &method_type_param_scope,
                        Some(&self_placeholder),
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let return_type = lower_type_with_self(
                &method.return_type,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &method_type_param_scope,
                Some(&self_placeholder),
            )?;
            reject_signature_span_positions(
                &method.params,
                &params,
                &method.return_type,
                &return_type,
                method.view_return.is_some(),
            )?;
            let type_param_bounds = lower_trait_bounds_with_self(
                &method.type_param_bounds,
                &traits,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &method_type_param_scope,
                Some(&self_placeholder),
            )?;
            if methods
                .insert(
                    method.name.clone(),
                    TraitMethodInfo {
                        decl: method.clone(),
                        signature: FunctionSignature {
                            params,
                            param_passings: Vec::new(),
                            return_type,
                            rng_clone_safe_type_params: BTreeSet::new(),
                            array_equality_safe_type_params: BTreeSet::new(),
                        },
                        type_param_bounds,
                    },
                )
                .is_some()
            {
                return Err(Diagnostic::at(
                    method.span,
                    format!(
                        "duplicate method `{}` in trait `{}`",
                        method.name, trait_decl.name
                    ),
                ));
            }
        }
        traits.insert(
            trait_decl.name.clone(),
            TraitInfo {
                module_name: module_name.clone(),
                decl: trait_decl.clone(),
                supertraits,
                methods,
                assoc_bounds,
            },
        );
    }

    if !traits.contains_key(super::DISPLAY_TRAIT) && !item_names.contains_key(super::DISPLAY_TRAIT)
    {
        traits.insert(
            super::DISPLAY_TRAIT.to_string(),
            super::display::prelude_display_trait(),
        );
    }

    let mut enums = imported_enums.clone();
    for item in &module.items {
        let Item::Enum(enum_decl) = item else {
            continue;
        };
        validate_type_params(&enum_decl.type_params, enum_decl.span, "enum")?;
        let enum_type_param_scope = type_param_scope(&enum_decl.type_params);
        let mut enum_bound_params = enum_decl.type_params.clone();
        enum_bound_params.extend(super::assoc_bounds::hidden_bound_params(
            &enum_decl.type_params,
            &enum_decl.type_param_bounds,
        ));
        let type_param_bounds = lower_trait_bounds(
            &enum_decl.type_param_bounds,
            &traits,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &type_param_scope(&enum_bound_params),
        )?;
        let mut variants = BTreeMap::new();
        for variant in &enum_decl.variants {
            let payloads = variant
                .payloads
                .iter()
                .map(|payload| {
                    Ok(EnumPayloadFieldInfo {
                        name: payload.name.clone(),
                        ty: {
                            let lowered = lower_type(
                                &payload.ty,
                                &type_names,
                                &type_arities,
                                &canonical_type_names,
                                &enum_type_param_scope,
                            )?;
                            super::types::reject_span_type(
                                &lowered,
                                payload.ty.span,
                                "an enum payload type",
                            )?;
                            lowered
                        },
                        span: payload.span,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            if variants
                .insert(
                    variant.name.clone(),
                    EnumVariantInfo {
                        payloads,
                        named_payloads: variant.named_payloads,
                        span: variant.span,
                    },
                )
                .is_some()
            {
                return Err(Diagnostic::at(
                    variant.span,
                    format!(
                        "duplicate variant `{}` in enum `{}`",
                        variant.name, enum_decl.name
                    ),
                ));
            }
        }
        enums.insert(
            enum_decl.name.clone(),
            EnumInfo {
                module_name: module_name.clone(),
                decl: enum_decl.clone(),
                type_param_bounds,
                variants,
            },
        );
    }

    for alias in aliases
        .values_mut()
        .filter(|alias| alias.module_name == module_name)
    {
        alias.type_param_bounds = lower_trait_bounds(
            &alias.decl.type_param_bounds,
            &traits,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &type_param_scope(&alias.decl.type_params),
        )?;
    }

    type_names.checked_aliases = aliases.clone();
    let mut classes = imported_classes.clone();
    for item in &module.items {
        let Item::Class(class_decl) = item else {
            continue;
        };
        validate_type_params(&class_decl.type_params, class_decl.span, "class")?;
        let class_type_param_scope = type_param_scope(&class_decl.type_params);
        let class_self_type = Type::Named(
            class_decl.name.clone(),
            class_decl
                .type_params
                .iter()
                .cloned()
                .map(Type::TypeParam)
                .collect(),
        );
        let mut class_bound_params = class_decl.type_params.clone();
        class_bound_params.extend(super::assoc_bounds::hidden_bound_params(
            &class_decl.type_params,
            &class_decl.type_param_bounds,
        ));
        let type_param_bounds = lower_trait_bounds(
            &class_decl.type_param_bounds,
            &traits,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &type_param_scope(&class_bound_params),
        )?;
        let mut fields = BTreeMap::new();
        let mut methods = BTreeMap::new();
        for field in &class_decl.fields {
            let lowered = lower_type(
                &field.ty,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &class_type_param_scope,
            )?;
            super::types::reject_span_type(&lowered, field.ty.span, "a field type").map_err(
                |error| {
                    super::delegation::view_field_error(&module, &class_decl.name, &field.name)
                        .unwrap_or(error)
                },
            )?;
            if !field.ty.indirect && type_contains_named(&lowered, &class_decl.name) {
                return Err(Diagnostic::at(
                    field.span,
                    recursive_field_message(&class_decl.name, &field.name, &field.ty),
                ));
            }
            if fields
                .insert(
                    field.name.clone(),
                    FieldInfo {
                        public: field.public,
                        ty: lowered,
                        span: field.span,
                    },
                )
                .is_some()
            {
                return Err(Diagnostic::at(
                    field.span,
                    format!(
                        "duplicate field `{}` in class `{}`",
                        field.name, class_decl.name
                    ),
                ));
            }
        }

        for method in &class_decl.methods {
            if method.name == INITIALIZER_NAME {
                validate_initializer_declaration(method)?;
            }
            validate_type_params(&method.type_params, method.span, "method")?;
            validate_params(
                method.receiver,
                &method.params,
                &format!("method `{}`", method.name),
            )?;
            let method_type_param_scope =
                merged_type_param_scope(&class_type_param_scope, &method.type_params);
            let type_param_bounds = merge_trait_bounds(
                &type_param_bounds,
                &lower_trait_bounds_with_self(
                    &method.type_param_bounds,
                    &traits,
                    &type_names,
                    &type_arities,
                    &canonical_type_names,
                    &method_type_param_scope,
                    Some(&class_self_type),
                )?,
            );
            let params = method
                .params
                .iter()
                .map(|param| {
                    lower_type_with_self(
                        &param.ty,
                        &type_names,
                        &type_arities,
                        &canonical_type_names,
                        &method_type_param_scope,
                        Some(&class_self_type),
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let return_type = lower_type_with_self(
                &method.return_type,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &method_type_param_scope,
                Some(&class_self_type),
            )?;
            super::drop_hooks::validate(class_decl, method, &return_type)?;
            if method.name == INITIALIZER_NAME && return_type != Type::Unit {
                return Err(initializer_result_annotation_error(method));
            }
            reject_signature_span_positions(
                &method.params,
                &params,
                &method.return_type,
                &return_type,
                method.view_return.is_some(),
            )?;
            if methods
                .insert(
                    method.name.clone(),
                    MethodInfo {
                        decl: method.clone(),
                        signature: FunctionSignature {
                            params,
                            param_passings: Vec::new(),
                            return_type,
                            rng_clone_safe_type_params: BTreeSet::new(),
                            array_equality_safe_type_params: BTreeSet::new(),
                        },
                        type_param_bounds,
                    },
                )
                .is_some()
            {
                return Err(Diagnostic::at(
                    method.span,
                    format!(
                        "duplicate method `{}` in class `{}`",
                        method.name, class_decl.name
                    ),
                ));
            }
        }

        super::property_reads::validate_class_properties(class_decl, &methods)?;
        classes.insert(
            class_decl.name.clone(),
            ClassInfo {
                module_name: module_name.clone(),
                is_builtin: false,
                is_builtin_source: false,
                decl: class_decl.clone(),
                type_param_bounds,
                fields,
                methods,
            },
        );
    }

    for item in &module.items {
        let Item::Class(class_decl) = item else {
            continue;
        };
        // This pass walks the same declarations that populated `classes`
        // above, so absence here is a compiler invariant rather than a source
        // diagnostic.
        let class_info = &classes[&class_decl.name];
        for field_decl in &class_decl.fields {
            if field_decl.ty.indirect {
                continue;
            }
            let field_ty = &class_info.fields[&field_decl.name].ty;
            if type_reaches_class_through_non_indirect_fields(
                field_ty,
                &class_decl.name,
                &classes,
                &mut BTreeSet::new(),
            ) {
                return Err(Diagnostic::at(
                    field_decl.span,
                    recursive_field_message(&class_decl.name, &field_decl.name, &field_decl.ty),
                ));
            }
        }
    }

    // An `extern "C"` class is Copy unless it holds an array field, which
    // is a list, or a class that does. The parser saw only the arrays.
    loop {
        let holder = classes.iter().find_map(|(name, class)| {
            let holds_list = class.decl.c_layout
                && class.decl.copy
                && class.decl.fields.iter().any(|field| {
                    super::ffi_struct(&class.fields[&field.name].ty, &classes)
                        .is_some_and(|held| !held.decl.copy)
                });
            holds_list.then(|| name.clone())
        });
        let Some(holder) = holder else {
            break;
        };
        if let Some(class) = classes.get_mut(&holder) {
            class.decl.copy = false;
        }
    }

    // A union's class holds as many bytes as the C union has. The parser
    // wrote the default of that field for a length it could not know.
    super::c_union_writes::complete_lengths(&mut classes);
    let union_sizes = classes
        .iter()
        .filter(|(_, class)| class.decl.c_union.is_some())
        .filter_map(|(name, _)| {
            let layout = super::ffi_struct_layout(&Type::named(name), &classes)?;
            Some((name.clone(), layout.size()))
        })
        .collect::<Vec<_>>();
    for (name, size) in union_sizes {
        let default = classes
            .get_mut(&name)
            .and_then(|class| class.decl.fields.first_mut())
            .and_then(|field| field.default.as_mut());
        if let Some(Expr {
            kind: ExprKind::Comprehension { clauses, .. },
            ..
        }) = default
        {
            if let ExprKind::Call { args, .. } = &mut clauses[0].iterable.kind {
                args[0].value.kind = ExprKind::Int(size as u128);
            }
        }
    }

    for class in classes.values() {
        // The fields of an `extern "C"` class get their own, narrower check.
        if !class.decl.copy || class.decl.c_layout {
            continue;
        }
        for field_decl in &class.decl.fields {
            let field_ty = &class.fields[&field_decl.name].ty;
            if !type_is_copy_in_context_with_modules(
                field_ty,
                &classes,
                &enums,
                &imported_modules,
                &context.module_registry,
            ) {
                return Err(Diagnostic::at(
                    field_decl.span,
                    format!(
                        "field `{}` on `copy class {}` must be a copy type, found `{}`",
                        field_decl.name, class.decl.name, field_ty
                    ),
                ));
            }
        }
    }

    // Class and enum copy-ness is now complete, so source-level default
    // parameter modes can be resolved without accidentally treating a user
    // `copy class` as a move type. Trait and class signatures were collected
    // earlier to support forward references; finalize their declaration ABI
    // here, before any generic substitution or body checking occurs.
    let mut trait_signature_updates = Vec::new();
    for item in &module.items {
        let Item::Trait(trait_decl) = item else {
            continue;
        };
        let trait_info = traits
            .get(&trait_decl.name)
            .expect("collected trait should remain available during signature finalization");
        for method in trait_info.methods.values() {
            let param_passings = resolve_param_passings(&method.decl.params);
            trait_signature_updates.push((
                trait_decl.name.clone(),
                method.decl.name.clone(),
                param_passings,
            ));
        }
    }
    for (trait_name, method_name, param_passings) in trait_signature_updates {
        let signature = &mut traits
            .get_mut(&trait_name)
            .expect("finalized trait should exist")
            .methods
            .get_mut(&method_name)
            .expect("finalized trait method should exist")
            .signature;
        signature.param_passings = param_passings;
    }

    let mut class_signature_updates = Vec::new();
    for item in &module.items {
        let Item::Class(class_decl) = item else {
            continue;
        };
        let class_info = classes
            .get(&class_decl.name)
            .expect("collected class should remain available during signature finalization");
        for method in class_info.methods.values() {
            let param_passings = resolve_param_passings(&method.decl.params);
            class_signature_updates.push((
                class_decl.name.clone(),
                method.decl.name.clone(),
                param_passings,
            ));
        }
    }
    for (class_name, method_name, param_passings) in class_signature_updates {
        let signature = &mut classes
            .get_mut(&class_name)
            .expect("finalized class should exist")
            .methods
            .get_mut(&method_name)
            .expect("finalized class method should exist")
            .signature;
        signature.param_passings = param_passings;
    }

    let empty_functions = BTreeMap::new();
    let empty_trait_impls = Vec::new();
    let default_checker = FunctionChecker::new(
        &module_name,
        &type_names,
        &type_arities,
        &canonical_type_names,
        &classes,
        &enums,
        &empty_functions,
        &constants,
        &traits,
        &empty_trait_impls,
        &imported_modules,
        &context.module_registry,
    );
    for class in classes.values() {
        let class_type_param_scope = type_param_scope(&class.decl.type_params);
        for field in &class.decl.fields {
            let Some(default) = &field.default else {
                continue;
            };
            // Field lowering and default checking consume the same collected
            // declaration, so missing metadata is not recoverable user input.
            let lowered = class.fields[&field.name].ty.clone();
            let default_ty = default_checker
                .with_type_params(class_type_param_scope.clone(), BTreeMap::new())
                .type_of_expr_hint(default, &mut HashMap::new(), Some(&lowered))
                .map_err(|diagnostic| {
                    if diagnostic.code == "AU2001"
                        && matches!(
                            &default.kind,
                            ExprKind::Call { callee, .. }
                                if matches!(callee.kind, ExprKind::Name(_))
                        )
                    {
                        // Class defaults are checked before this module's
                        // function bodies enter the callable registry. Keep
                        // the established boundary diagnostic instead of
                        // exposing the implementation-order "unknown name".
                        Diagnostic::at(default.span, "unsupported call target")
                    } else {
                        diagnostic
                    }
                })?;
            if default_ty != lowered {
                return Err(Diagnostic::at(
                    field.span,
                    format!(
                        "default value for field `{}` has type `{}`, expected `{}`",
                        field.name, default_ty, lowered
                    ),
                ));
            }
        }
    }
    let field_default_comprehensions = default_checker.comprehension_infos.borrow().clone();

    let mut functions = imported_functions.clone();
    for item in &module.items {
        let Item::Function(function_decl) = item else {
            continue;
        };
        validate_type_params(&function_decl.type_params, function_decl.span, "function")?;
        validate_params(
            function_decl.receiver,
            &function_decl.params,
            &format!("function `{}`", function_decl.name),
        )?;
        let function_type_param_scope = type_param_scope(&function_decl.type_params);
        let type_param_bounds = lower_trait_bounds(
            &function_decl.type_param_bounds,
            &traits,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &type_param_scope(&function_decl.type_params),
        )?;
        let params = function_decl
            .params
            .iter()
            .map(|param| {
                lower_type(
                    &param.ty,
                    &type_names,
                    &type_arities,
                    &canonical_type_names,
                    &function_type_param_scope,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let return_type = lower_type(
            &function_decl.return_type,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &function_type_param_scope,
        )?;
        reject_signature_span_positions(
            &function_decl.params,
            &params,
            &function_decl.return_type,
            &return_type,
            function_decl.view_return.is_some(),
        )?;
        let param_passings = resolve_param_passings(&function_decl.params);
        functions.insert(
            function_decl.name.clone(),
            FunctionInfo {
                module_name: module_name.clone(),
                decl: function_decl.clone(),
                signature: FunctionSignature {
                    params,
                    param_passings,
                    return_type,
                    rng_clone_safe_type_params: BTreeSet::new(),
                    array_equality_safe_type_params: BTreeSet::new(),
                },
                type_param_bounds,
            },
        );
    }

    let mut opaque_handles = imported_opaque_handles;
    for item in &module.items {
        let Item::ExternOpaqueClass(extern_decl) = item else {
            continue;
        };
        opaque_handles.insert(
            extern_decl.name.clone(),
            OpaqueHandleInfo {
                module_name: module_name.clone(),
                decl: extern_decl.clone(),
                drop_symbol: super::ffi_drop_symbol(extern_decl, &module.items)?,
            },
        );
    }
    let mut ffi_signature_opaque_handles = opaque_handles.clone();
    for namespace in imported_modules.values() {
        register_public_namespace_opaque_handles(namespace, &mut ffi_signature_opaque_handles);
    }

    // The members of a union are checked before the classes the parser
    // declared for each of them, so a member is reported as a member.
    for members_first in [true, false] {
        for item in &module.items {
            if let Item::Class(class_decl) = item {
                let members = crate::ast::c_union_of_members_class(&class_decl.name).is_some();
                if class_decl.c_layout && members == members_first {
                    super::validate_ffi_struct_fields(&classes[&class_decl.name], &classes)?;
                }
            }
        }
    }

    let mut extern_functions = imported_extern_functions;
    for item in &module.items {
        let Item::ExternFunction(extern_decl) = item else {
            continue;
        };
        validate_ffi_signature(
            extern_decl,
            &ffi_signature_opaque_handles,
            &classes,
            &type_names,
            &type_arities,
            &canonical_type_names,
        )?;
        let params = extern_decl
            .params
            .iter()
            .map(|param| {
                lower_type(
                    &param.ty,
                    &type_names,
                    &type_arities,
                    &canonical_type_names,
                    &BTreeMap::new(),
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let return_type = lower_type(
            &extern_decl.return_type,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &BTreeMap::new(),
        )?;
        reject_signature_span_positions(
            &extern_decl.params,
            &params,
            &extern_decl.return_type,
            &return_type,
            false,
        )?;
        extern_functions.insert(
            extern_decl.name.clone(),
            ExternFunctionInfo {
                c_struct_params: params
                    .iter()
                    .enumerate()
                    .map(|(index, param)| match extern_decl.pointer_param(index) {
                        true => super::ffi_struct_elements_layout(param, &classes),
                        false => super::ffi_struct_layout(param, &classes),
                    })
                    .collect(),
                c_struct_result: super::ffi_struct_layout(&return_type, &classes),
                handle_drops: super::ffi_handle_drops(
                    params.iter().chain([&return_type]),
                    &ffi_signature_opaque_handles,
                ),
                module_name: module_name.clone(),
                decl: extern_decl.clone(),
                contract_decl: (!extern_decl.contracts.is_empty()).then(|| FunctionDecl {
                    public: extern_decl.public,
                    name: extern_decl.name.clone(),
                    type_params: Vec::new(),
                    type_param_bounds: BTreeMap::new(),
                    receiver: None,
                    params: extern_decl.params.clone(),
                    return_type: extern_decl.return_type.clone(),
                    view_return: None,
                    body: Vec::new(),
                    span: extern_decl.span,
                    property: None,
                    decorators: Vec::new(),
                    proof: None,
                    machine: None,
                    doc: None,
                    contracts: extern_decl.contracts.clone(),
                    spec: false,
                    lemma: false,
                    opaque: false,
                    allowed_lints: Vec::new(),
                    export: None,
                }),
                signature: FunctionSignature {
                    params,
                    param_passings: resolve_param_passings(&extern_decl.params),
                    return_type,
                    rng_clone_safe_type_params: BTreeSet::new(),
                    array_equality_safe_type_params: BTreeSet::new(),
                },
            },
        );
    }

    let mut module = module;
    super::delegation::expand_parents(&mut module, &traits, &module_name, |ty, decl| {
        let mut params = BTreeSet::new();
        collect_type_ref_type_params(ty, &type_names, &mut params, false);
        params.extend(decl.type_params.iter().cloned());
        lower_type(
            ty,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &params.into_iter().map(|name| (name, ())).collect(),
        )
    })?;
    inherit_trait_contracts(&mut module, &traits)?;
    let module = module;
    let mut trait_impls = Vec::new();
    // An implementation that takes an associated type from a supertrait's
    // implementation is lowered after the ones it reads.
    let mut impl_decls = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Impl(impl_decl) => Some(impl_decl),
            _ => None,
        })
        .collect::<Vec<_>>();
    impl_decls.sort_by_key(|impl_decl| inherited_assoc_depth(&impl_decl.trait_name, &traits, 16));
    super::delegation::order_after_field_impls(&mut impl_decls, &classes, &traits);
    let mut forwarded_span = 0;
    for impl_decl in impl_decls {
        validate_type_params(&impl_decl.type_params, impl_decl.span, "impl")?;
        for method in &impl_decl.methods {
            super::property_reads::reject_property_outside_class(
                method,
                &format!("a method of an `impl {}` block", impl_decl.trait_name),
            )?;
        }
        let trait_info = traits.get(&impl_decl.trait_name).ok_or_else(|| {
            Diagnostic::at(
                impl_decl.span,
                format!("unknown trait `{}`", impl_decl.trait_name),
            )
        })?;
        let (mut impl_decl, open_assoc_types) =
            impl_with_assoc_type_args(impl_decl, trait_info, &traits)?;
        let mut implicit_type_params = BTreeSet::new();
        collect_type_ref_type_params(
            &impl_decl.for_type,
            &type_names,
            &mut implicit_type_params,
            false,
        );
        for trait_arg in &impl_decl.trait_args {
            collect_type_ref_type_params(trait_arg, &type_names, &mut implicit_type_params, true);
        }
        let mut impl_type_params = impl_decl.type_params.clone();
        for type_param in implicit_type_params {
            if !impl_type_params.contains(&type_param) {
                impl_type_params.push(type_param);
            }
        }
        let impl_type_param_scope = type_param_scope(&impl_type_params);
        let impl_type_param_bounds = lower_trait_bounds(
            &impl_decl.type_param_bounds,
            &traits,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &type_param_scope(&impl_decl.type_params),
        )?;
        if impl_decl.trait_args.len() != trait_info.decl.type_params.len() {
            return Err(Diagnostic::at(
                impl_decl.span,
                format!(
                    "trait `{}` expects exactly {} type argument{}, found {}",
                    impl_decl.trait_name,
                    trait_info.decl.type_params.len(),
                    if trait_info.decl.type_params.len() == 1 {
                        ""
                    } else {
                        "s"
                    },
                    impl_decl.trait_args.len()
                ),
            ));
        }
        let trait_args = impl_decl
            .trait_args
            .iter()
            .map(|arg| {
                lower_type(
                    arg,
                    &type_names,
                    &type_arities,
                    &canonical_type_names,
                    &impl_type_param_scope,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let for_type = lower_type(
            &impl_decl.for_type,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &impl_type_param_scope,
        )?;
        let (trait_args, impl_type_params) = if impl_decl.delegation.is_none()
            && open_assoc_types.is_empty()
        {
            (trait_args, impl_type_params)
        } else {
            let checker = FunctionChecker::new(
                &module_name,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &classes,
                &enums,
                &functions,
                &constants,
                &traits,
                &trait_impls,
                &imported_modules,
                &context.module_registry,
            );
            let found = if impl_decl.delegation.is_some() {
                super::delegation::elaborate(
                    &checker.with_type_params(
                        impl_type_param_scope.clone(),
                        impl_type_param_bounds.clone(),
                    ),
                    &mut impl_decl,
                    trait_info,
                    &for_type,
                    &trait_args,
                    &open_assoc_types,
                    &mut forwarded_span,
                )?
            } else {
                checker.inherited_assoc_types(trait_info, &trait_args, &for_type, &open_assoc_types)
            };
            if let Some(missing) = open_assoc_types
                .iter()
                .find(|open| !found.contains_key(*open))
            {
                let name = missing.strip_prefix("Self.").unwrap_or(missing);
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    impl_decl.span,
                    format!(
                        "this implementation of `{}` must fix its associated type `{}`",
                        trait_info.decl.name, name
                    ),
                )
                .with_help(format!(
                    "implement the supertrait that declares `{name}` for `{for_type}`, or add `type {name} = ...` before the methods"
                )));
            }
            (
                trait_args
                    .iter()
                    .map(|arg| substitute_type(arg, &found))
                    .collect::<Vec<_>>(),
                impl_type_params
                    .into_iter()
                    .filter(|param| !open_assoc_types.contains(param))
                    .collect::<Vec<_>>(),
            )
        };
        let impl_decl = &impl_decl;
        let display = super::is_prelude_display(trait_info);
        if display {
            super::display::validate_display_target(
                impl_decl,
                &for_type,
                &impl_type_params,
                &module_name,
                &classes,
                &enums,
                &trait_impls,
            )?;
            super::display::validate_display_methods(impl_decl)?;
        }
        // `Transfer` is a property of a type's structure. An `impl` could
        // only claim it for a type that does not have it.
        if super::trait_objects::is_transfer_marker(trait_info) {
            return Err(Diagnostic::coded_at(
                "AU3008",
                impl_decl.span,
                format!("`Transfer` cannot be implemented for `{for_type}`: a type is Transfer when every part of it is"),
            )
            .with_help(
                "remove this `impl`; a class or enum made only from Transfer components is Transfer already",
            ));
        }
        // The target must be a named outer type (`Box[T]`): a bare type
        // parameter has no nominal identity, and a bare tuple has no nominal
        // dispatch table on the direct backend.
        if matches!(for_type, Type::TypeParam(_) | Type::Tuple(_)) {
            return Err(Diagnostic::at(
                impl_decl.span,
                "trait impl target must name a concrete or generic outer type",
            ));
        }
        // A trait object already answers for its own trait and supertraits
        // by calling the value it holds. A second impl for the object itself
        // would give one call two answers.
        if for_type.is_trait_object() {
            return Err(Diagnostic::coded_at(
                "AU2050",
                impl_decl.span,
                format!(
                    "trait `{}` cannot be implemented for the trait object type `{for_type}`",
                    impl_decl.trait_name
                ),
            )
            .with_help(
                "implement the trait for each type the trait object holds, or make it a supertrait of the object's trait",
            ));
        }
        if trait_impls.iter().any(|existing: &TraitImplInfo| {
            existing.trait_name == impl_decl.trait_name
                && existing.trait_args == trait_args
                && existing.for_type == for_type
        }) {
            return Err(Diagnostic::at(
                impl_decl.span,
                format!(
                    "duplicate impl of trait `{}` for `{}`",
                    impl_decl.trait_name, for_type
                ),
            ));
        }
        // `list[T]` turns into an iterator through the `iter` module's own
        // implementation, which a second one would overlap.
        if module_name != super::iterator_loops::ITER_MODULE
            && trait_info.module_name == super::iterator_loops::ITER_MODULE
            && trait_info.decl.name == super::iterator_loops::INTO_ITERATOR_TRAIT
            && matches!(&for_type, Type::Named(name, _) if name == "list")
        {
            return Err(Diagnostic::at(
                impl_decl.span,
                format!(
                    "duplicate impl of trait `{}` for `{}`",
                    impl_decl.trait_name, for_type
                ),
            )
            .with_help("every `list[T]` implements `iter.IntoIterator[T]` already"));
        }

        let mut methods = BTreeMap::new();
        for method in &impl_decl.methods {
            let Some(trait_method) = trait_info.methods.get(&method.name) else {
                return Err(Diagnostic::at(
                    method.span,
                    format!(
                        "method `{}` is not part of trait `{}`",
                        method.name, impl_decl.trait_name
                    ),
                ));
            };
            if method.receiver != trait_method.decl.receiver {
                return Err(Diagnostic::at(
                    method.span,
                    format!(
                        "method `{}` receiver does not match trait `{}`",
                        method.name, impl_decl.trait_name
                    ),
                ));
            }
            validate_type_params(&method.type_params, method.span, "impl method")?;
            validate_params(
                method.receiver,
                &method.params,
                &format!("impl method `{}`", method.name),
            )?;
            let method_type_param_scope =
                merged_type_param_scope(&impl_type_param_scope, &method.type_params);
            let type_param_bounds = lower_trait_bounds_with_self(
                &method.type_param_bounds,
                &traits,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &method_type_param_scope,
                Some(&for_type),
            )?;
            let params = method
                .params
                .iter()
                .map(|param| {
                    lower_type_with_self(
                        &param.ty,
                        &type_names,
                        &type_arities,
                        &canonical_type_names,
                        &method_type_param_scope,
                        Some(&for_type),
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let return_type = lower_type_with_self(
                &method.return_type,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &method_type_param_scope,
                Some(&for_type),
            )?;
            reject_signature_span_positions(
                &method.params,
                &params,
                &method.return_type,
                &return_type,
                method.view_return.is_some(),
            )?;
            let param_passings = resolve_param_passings(&method.params);
            let trait_substitutions =
                self_type_substitutions(&trait_info.decl, &trait_args, for_type.clone());
            let expected_params = trait_method
                .signature
                .params
                .iter()
                .map(|param| substitute_type(param, &trait_substitutions))
                .collect::<Vec<_>>();
            let expected_return_type =
                substitute_type(&trait_method.signature.return_type, &trait_substitutions);
            let params_have_matching_passing =
                param_passings == trait_method.signature.param_passings;
            let keyword_boundaries_match =
                method
                    .params
                    .iter()
                    .map(|param| param.keyword_only)
                    .eq(trait_method
                        .decl
                        .params
                        .iter()
                        .map(|param| param.keyword_only));
            if params != expected_params
                || !params_have_matching_passing
                || !keyword_boundaries_match
                || return_type != expected_return_type
                || view_return_contract_key(method) != view_return_contract_key(&trait_method.decl)
            {
                return Err(Diagnostic::at(
                    method.span,
                    format!(
                        "method `{}` in impl of `{}` does not match the trait signature",
                        method.name, impl_decl.trait_name
                    ),
                ));
            }
            methods.insert(
                method.name.clone(),
                TraitImplMethodInfo {
                    decl: method.clone(),
                    signature: FunctionSignature {
                        params,
                        param_passings,
                        return_type,
                        rng_clone_safe_type_params: BTreeSet::new(),
                        array_equality_safe_type_params: BTreeSet::new(),
                    },
                    type_param_bounds,
                },
            );
        }
        for (trait_method_name, trait_method) in &trait_info.methods {
            if methods.contains_key(trait_method_name) {
                continue;
            }
            if trait_method.decl.body.is_empty() {
                return Err(Diagnostic::at(
                    impl_decl.span,
                    format!(
                        "impl of `{}` for `{}` is missing method `{}`",
                        impl_decl.trait_name, for_type, trait_method_name
                    ),
                ));
            }
            let trait_substitutions =
                self_type_substitutions(&trait_info.decl, &trait_args, for_type.clone());
            methods.insert(
                trait_method_name.clone(),
                TraitImplMethodInfo {
                    decl: trait_method.decl.clone(),
                    signature: FunctionSignature {
                        params: trait_method
                            .signature
                            .params
                            .iter()
                            .map(|param| substitute_type(param, &trait_substitutions))
                            .collect(),
                        param_passings: trait_method.signature.param_passings.clone(),
                        return_type: substitute_type(
                            &trait_method.signature.return_type,
                            &trait_substitutions,
                        ),
                        rng_clone_safe_type_params: trait_method
                            .signature
                            .rng_clone_safe_type_params
                            .clone(),
                        array_equality_safe_type_params: trait_method
                            .signature
                            .array_equality_safe_type_params
                            .clone(),
                    },
                    type_param_bounds: substitute_trait_bounds(
                        &trait_method.type_param_bounds,
                        &trait_substitutions,
                    ),
                },
            );
        }
        reject_builtin_trait_method_collisions(impl_decl, &for_type, &methods)?;
        trait_impls.push(TraitImplInfo {
            module_name: module_name.clone(),
            decl: impl_decl.clone(),
            type_params: impl_type_params,
            type_param_bounds: impl_type_param_bounds,
            trait_name: impl_decl.trait_name.clone(),
            trait_args,
            for_type,
            methods,
            display,
        });
    }

    // Constants become visible strictly in declaration order. Items were
    // collected above, so initializers may call functions and constructors
    // regardless of textual position without exposing a later constant.
    let declared_constant_spans = module
        .constants
        .iter()
        .map(|constant| (constant.name.clone(), constant.span))
        .collect::<BTreeMap<_, _>>();
    let declared_top_level_local_spans = module
        .top_level_stmts
        .iter()
        .filter_map(|statement| match statement {
            Stmt::Assign(AssignStmt {
                mutable: true,
                target: AssignTarget::Name(name),
                span,
                ..
            }) => Some((name.clone(), *span)),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    let mut constant_closure_infos = BTreeMap::new();
    let mut constant_comprehension_infos = BTreeMap::new();
    for constant in &module.constants {
        if let Some((kind, existing)) =
            item_names.insert(constant.name.clone(), ("module constant", constant.span))
        {
            return Err(Diagnostic::coded_at(
                "AU2999",
                constant.span,
                format!(
                    "module constant `{}` collides with an existing {}",
                    constant.name, kind
                ),
            )
            .with_secondary(existing, format!("the existing {kind} is declared here")));
        }
        let expected = constant
            .annotation
            .as_ref()
            .map(|annotation| {
                lower_type(
                    annotation,
                    &type_names,
                    &type_arities,
                    &canonical_type_names,
                    &BTreeMap::new(),
                )
            })
            .transpose()?;
        let checker = FunctionChecker::new(
            &module_name,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &classes,
            &enums,
            &functions,
            &constants,
            &traits,
            &trait_impls,
            &imported_modules,
            &context.module_registry,
        )
        .with_ffi(&extern_functions, &opaque_handles);
        let mut scope = HashMap::new();
        checker.seed_module_scope(&mut scope);
        let inferred = match checker.type_of_expr_hint(
            &constant.value,
            &mut scope,
            expected.as_ref(),
        ) {
            Ok(ty) => ty,
            Err(error) => {
                let blocked = declared_constant_spans.iter().find(|(name, span)| {
                    (**span == constant.span || span.line > constant.span.line)
                        && error.message.contains(&format!("unknown name `{name}`"))
                });
                if let Some((name, declaration)) = blocked {
                    return Err(Diagnostic::coded_at(
                        "AU2001",
                        constant.value.span,
                        format!("module constant `{name}` is used before initialization"),
                    )
                    .with_secondary(*declaration, format!("`{name}` is declared here")));
                }
                let script_local = declared_top_level_local_spans
                    .iter()
                    .find(|(name, _)| error.message.contains(&format!("unknown name `{name}`")));
                if let Some((name, declaration)) = script_local {
                    return Err(Diagnostic::coded_at(
                            "AU2001",
                            error.span.unwrap_or(constant.value.span),
                            format!(
                                "module constant `{}` cannot read top-level script local `{name}`",
                                constant.name
                            ),
                        )
                        .with_secondary(
                            *declaration,
                            format!(
                                "`{name}` is initialized when top-level entry statements run"
                            ),
                        )
                        .with_help(format!(
                            "move `{}` below the first top-level statement to make it a script local, or move this work into `main`",
                            constant.name
                        )));
                }
                return Err(error);
            }
        };
        if let Some(expected) = &expected {
            if &inferred != expected {
                if constant.name == crate::parser::CONDITION_RESULT {
                    return Err(Diagnostic::coded_at(
                        "AU2071",
                        constant.span,
                        "a compile-time condition must have type bool",
                    ));
                }
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    constant.value.span,
                    format!(
                        "initializer for module constant `{}` has type `{}`, expected `{}`",
                        constant.name, inferred, expected
                    ),
                ));
            }
        }
        checker.consume_value_expr(&constant.value, &mut scope)?;
        constant_closure_infos.extend(checker.closure_infos.borrow().clone());
        constant_comprehension_infos.extend(checker.comprehension_infos.borrow().clone());
        let folded = super::c_layout_queries::folded_binding(constant, &imported_modules, &classes);
        constants.insert(
            constant.name.clone(),
            ConstantInfo {
                module_name: module_name.clone(),
                state: constant
                    .mutable
                    .then(|| {
                        checker.state_image(expected.as_ref().unwrap_or(&inferred), &folded.value)
                    })
                    .transpose()?
                    .map(std::sync::Arc::new),
                decl: folded,
                ty: expected.unwrap_or(inferred),
            },
        );
    }

    let mut constant_init_plan = Vec::new();
    let mut planned_constants = BTreeSet::new();
    for constant in imported_modules
        .values()
        .flat_map(|namespace| namespace.all_constants.values())
        .chain(
            constants
                .values()
                .filter(|constant| constant.module_name != module_name),
        )
    {
        let key = (constant.module_name.clone(), constant.decl.name.clone());
        if planned_constants.insert(key) {
            constant_init_plan.push(constant.clone());
        }
    }
    let mut local_constants = constants
        .values()
        .filter(|constant| constant.module_name == module_name)
        .cloned()
        .collect::<Vec<_>>();
    local_constants.sort_by_key(|constant| (constant.decl.span.line, constant.decl.span.column));
    constant_init_plan.extend(local_constants);
    for constant in &constant_init_plan {
        crate::machine_data::check(constant)?;
    }
    let mut program = Program {
        machine_target: crate::freestanding_check_target(),
        aliases,
        type_definitions: type_names.clone(),
        module: module.clone(),
        module_name,
        source_path: None,
        classes,
        enums,
        functions,
        constants,
        constant_init_plan,
        frozen_constants: BTreeMap::new(),
        foreign_link: Default::default(),
        extern_functions,
        opaque_handles,
        traits,
        trait_impls,
        imported_modules,
        module_registry: context.module_registry,
        canonical_type_names: canonical_type_names.clone(),
        closures: BTreeMap::new(),
        comprehensions: field_default_comprehensions.clone(),
        top_level_stmts: module.top_level_stmts.clone(),
        property_reads: BTreeSet::new(),
    };

    let local_main = program
        .functions
        .get("main")
        .filter(|function| function.module_name == program.module_name);
    if context.is_entry_module && local_main.is_some() {
        if let Some(Stmt::Assign(assign)) = program
            .top_level_stmts
            .iter()
            .find(|stmt| matches!(stmt, Stmt::Assign(assign) if assign.mutable))
        {
            return Err(Diagnostic::coded_at(
                "AU3003",
                assign.span,
                "module bindings are immutable; `mut` module state is not supported",
            )
            .with_help(
                "put mutable state in a local value owned by `main` or another explicit owner",
            ));
        }
    }
    if let (true, false, Some(main)) = (
        context.is_entry_module,
        program.top_level_stmts.is_empty(),
        local_main,
    ) {
        return Err(Diagnostic::at(
            main.decl.span,
            "files cannot mix top-level statements with an explicit `main` function",
        )
        .with_help(
            "imports, constants, and declarations can sit beside `main`; move the top-level statements into `main`",
        ));
    }

    if let (true, Some(main)) = (context.is_entry_module, local_main) {
        if !main.signature.params.is_empty() {
            return Err(Diagnostic::at(
                main.decl.span,
                "`main` must not take parameters in the bootstrap runtime",
            ));
        }
        if main.signature.return_type != Type::Unit
            && main.signature.return_type != Type::named("int32")
        {
            return Err(Diagnostic::at(
                main.decl.span,
                "`main` must return `int32` or `None` in the bootstrap runtime",
            ));
        }
    }

    // Clone safety is an inferred generic obligation, much like an implicit
    // effect. Check callable bodies to a fixed point so an obligation arising
    // in one generic callable propagates through generic-to-generic calls,
    // regardless of declaration order. The lattice is finite: each callable
    // can acquire only names from its declared type-parameter scope.
    loop {
        type CallableKey = (String, String);
        let (
            function_obligations,
            function_array_equality_obligations,
            class_method_obligations,
            class_method_array_equality_obligations,
            trait_method_obligations,
            trait_method_array_equality_obligations,
            impl_method_obligations,
            impl_method_array_equality_obligations,
            closure_infos,
            comprehension_infos,
        ) = {
            let checker = FunctionChecker::new(
                &program.module_name,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &program.classes,
                &program.enums,
                &program.functions,
                &program.constants,
                &program.traits,
                &program.trait_impls,
                &program.imported_modules,
                &program.module_registry,
            )
            .with_ffi(&program.extern_functions, &program.opaque_handles)
            .recovering(recovery);
            let closure_infos = checker.closure_infos.clone();
            let comprehension_infos = checker.comprehension_infos.clone();
            let mut function_obligations = BTreeMap::<String, BTreeSet<String>>::new();
            let mut function_array_equality_obligations =
                BTreeMap::<String, BTreeSet<String>>::new();
            let mut class_method_obligations = BTreeMap::<CallableKey, BTreeSet<String>>::new();
            let mut class_method_array_equality_obligations =
                BTreeMap::<CallableKey, BTreeSet<String>>::new();
            let mut trait_method_obligations = BTreeMap::<CallableKey, BTreeSet<String>>::new();
            let mut trait_method_array_equality_obligations =
                BTreeMap::<CallableKey, BTreeSet<String>>::new();
            let mut impl_method_obligations = BTreeMap::<(usize, String), BTreeSet<String>>::new();
            let mut impl_method_array_equality_obligations =
                BTreeMap::<(usize, String), BTreeSet<String>>::new();

            // Associated types first: loops over `IntoIterator` sources in
            // the bodies below rely on them.
            for trait_impl in &program.trait_impls {
                checker.report(
                    checker
                        .with_module_name(&trait_impl.module_name)
                        .with_type_params(
                            type_param_scope(&trait_impl.type_params),
                            trait_impl.type_param_bounds.clone(),
                        )
                        .check_trait_impl_assoc_types(trait_impl),
                )?;
            }

            for (trait_name, trait_info) in &program.traits {
                // An imported trait's default bodies were checked in their
                // own module, where the names in them resolve.
                if trait_info.module_name != program.module_name {
                    continue;
                }
                let trait_type_param_scope = type_param_scope(&trait_info.decl.type_params);
                let self_placeholder = Type::TypeParam("Self".to_string());
                for (method_name, method) in &trait_info.methods {
                    let method_type_param_scope =
                        merged_type_param_scope(&trait_type_param_scope, &method.decl.type_params);
                    checker.report(checker.check_param_defaults(
                        &method.decl.params,
                        &method_type_param_scope,
                        Some(&self_placeholder),
                        false,
                        "trait method",
                    ))?;
                    let sink = Rc::new(RefCell::new(BTreeSet::new()));
                    let equality_sink = Rc::new(RefCell::new(BTreeSet::new()));
                    checker.report(
                        checker
                            .with_module_name(&trait_info.module_name)
                            .with_rng_clone_obligation_sink(sink.clone())
                            .with_array_equality_obligation_sink(equality_sink.clone())
                            .check_trait_method(trait_info, method),
                    )?;
                    trait_method_obligations.insert(
                        (trait_name.clone(), method_name.clone()),
                        sink.borrow().clone(),
                    );
                    trait_method_array_equality_obligations.insert(
                        (trait_name.clone(), method_name.clone()),
                        equality_sink.borrow().clone(),
                    );
                }
            }
            // A callable alias's contract checks like a function's, over the
            // callable's parameters.
            for alias in program.aliases.values() {
                if alias.module_name != program.module_name {
                    continue;
                }
                if let Some(info) = &alias.contract {
                    checker.report(
                        checker
                            .with_module_name(&alias.module_name)
                            .check_function_contracts(info),
                    )?;
                }
            }
            // A trusted `extern` contract checks like a function's, with no
            // body.
            for function in program.extern_functions.values() {
                if function.module_name != program.module_name {
                    continue;
                }
                if let Some(decl) = &function.contract_decl {
                    let info = FunctionInfo {
                        module_name: function.module_name.clone(),
                        decl: decl.clone(),
                        signature: function.signature.clone(),
                        type_param_bounds: BTreeMap::new(),
                    };
                    checker.report(
                        checker
                            .with_module_name(&function.module_name)
                            .check_function_contracts(&info),
                    )?;
                }
            }
            for (function_name, function) in &program.functions {
                if function.module_name != program.module_name {
                    continue;
                }
                let sink = Rc::new(RefCell::new(BTreeSet::new()));
                let equality_sink = Rc::new(RefCell::new(BTreeSet::new()));
                checker.report(
                    checker
                        .with_module_name(&function.module_name)
                        .with_rng_clone_obligation_sink(sink.clone())
                        .with_array_equality_obligation_sink(equality_sink.clone())
                        .check_function(function),
                )?;
                function_obligations.insert(function_name.clone(), sink.borrow().clone());
                function_array_equality_obligations
                    .insert(function_name.clone(), equality_sink.borrow().clone());
            }

            for (class_name, class) in &program.classes {
                // An imported class's methods were checked in their own
                // module, where the names in their bodies resolve.
                if class.module_name != program.module_name {
                    continue;
                }
                for (method_name, method) in &class.methods {
                    let sink = Rc::new(RefCell::new(BTreeSet::new()));
                    let equality_sink = Rc::new(RefCell::new(BTreeSet::new()));
                    checker.report(
                        checker
                            .with_module_name(&class.module_name)
                            .with_rng_clone_obligation_sink(sink.clone())
                            .with_array_equality_obligation_sink(equality_sink.clone())
                            .check_method(&class.decl, method),
                    )?;
                    class_method_obligations.insert(
                        (class_name.clone(), method_name.clone()),
                        sink.borrow().clone(),
                    );
                    class_method_array_equality_obligations.insert(
                        (class_name.clone(), method_name.clone()),
                        equality_sink.borrow().clone(),
                    );
                }
            }

            for (impl_index, trait_impl) in program.trait_impls.iter().enumerate() {
                checker.report(
                    checker
                        .with_module_name(&trait_impl.module_name)
                        .with_type_params(
                            type_param_scope(&trait_impl.type_params),
                            trait_impl.type_param_bounds.clone(),
                        )
                        .check_trait_impl_supertraits(trait_impl),
                )?;
                let explicit_method_names = trait_impl
                    .decl
                    .methods
                    .iter()
                    .map(|method| method.name.as_str())
                    .collect::<BTreeSet<_>>();
                for (method_name, method) in &trait_impl.methods {
                    if !explicit_method_names.contains(method_name.as_str()) {
                        continue;
                    }
                    let sink = Rc::new(RefCell::new(BTreeSet::new()));
                    let equality_sink = Rc::new(RefCell::new(BTreeSet::new()));
                    checker.report(
                        checker
                            .with_module_name(&trait_impl.module_name)
                            .with_rng_clone_obligation_sink(sink.clone())
                            .with_array_equality_obligation_sink(equality_sink.clone())
                            .check_trait_impl_method(
                                &trait_impl.trait_name,
                                &trait_impl.for_type,
                                &trait_impl.type_params,
                                &trait_impl.type_param_bounds,
                                method,
                            ),
                    )?;
                    impl_method_obligations
                        .insert((impl_index, method_name.clone()), sink.borrow().clone());
                    impl_method_array_equality_obligations.insert(
                        (impl_index, method_name.clone()),
                        equality_sink.borrow().clone(),
                    );
                }
            }

            let closure_infos = closure_infos.borrow().clone();
            let comprehension_infos = comprehension_infos.borrow().clone();
            (
                function_obligations,
                function_array_equality_obligations,
                class_method_obligations,
                class_method_array_equality_obligations,
                trait_method_obligations,
                trait_method_array_equality_obligations,
                impl_method_obligations,
                impl_method_array_equality_obligations,
                closure_infos,
                comprehension_infos,
            )
        };

        let mut changed = false;
        for (function_name, obligations) in function_obligations {
            let target = &mut program
                .functions
                .get_mut(&function_name)
                .expect("checked function should still exist")
                .signature
                .rng_clone_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        for (function_name, obligations) in function_array_equality_obligations {
            let target = &mut program
                .functions
                .get_mut(&function_name)
                .expect("checked function should still exist")
                .signature
                .array_equality_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        for ((class_name, method_name), obligations) in class_method_obligations {
            let target = &mut program
                .classes
                .get_mut(&class_name)
                .expect("checked class should still exist")
                .methods
                .get_mut(&method_name)
                .expect("checked class method should still exist")
                .signature
                .rng_clone_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        for ((class_name, method_name), obligations) in class_method_array_equality_obligations {
            let target = &mut program
                .classes
                .get_mut(&class_name)
                .expect("checked class should still exist")
                .methods
                .get_mut(&method_name)
                .expect("checked class method should still exist")
                .signature
                .array_equality_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        for ((trait_name, method_name), obligations) in trait_method_obligations {
            let target = &mut program
                .traits
                .get_mut(&trait_name)
                .expect("checked trait should still exist")
                .methods
                .get_mut(&method_name)
                .expect("checked trait method should still exist")
                .signature
                .rng_clone_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        for ((trait_name, method_name), obligations) in trait_method_array_equality_obligations {
            let target = &mut program
                .traits
                .get_mut(&trait_name)
                .expect("checked trait should still exist")
                .methods
                .get_mut(&method_name)
                .expect("checked trait method should still exist")
                .signature
                .array_equality_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        let body_impl_obligations = impl_method_obligations.clone();
        let body_impl_array_equality_obligations = impl_method_array_equality_obligations.clone();
        for ((impl_index, method_name), obligations) in impl_method_obligations {
            let target = &mut program.trait_impls[impl_index]
                .methods
                .get_mut(&method_name)
                .expect("checked impl method should still exist")
                .signature
                .rng_clone_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }
        for ((impl_index, method_name), obligations) in impl_method_array_equality_obligations {
            let target = &mut program.trait_impls[impl_index]
                .methods
                .get_mut(&method_name)
                .expect("checked impl method should still exist")
                .signature
                .array_equality_safe_type_params;
            let before = target.len();
            target.extend(obligations);
            changed |= target.len() != before;
        }

        // A trait method's inferred requirements are part of its callable
        // contract. Map them through each impl header so direct concrete
        // dispatch observes the same contract as dispatch through a bound.
        let mut mapped_impl_contracts = BTreeMap::<(usize, String), BTreeSet<String>>::new();
        let clone_checker = FunctionChecker::new(
            &program.module_name,
            &type_names,
            &type_arities,
            &canonical_type_names,
            &program.classes,
            &program.enums,
            &program.functions,
            &program.constants,
            &program.traits,
            &program.trait_impls,
            &program.imported_modules,
            &program.module_registry,
        )
        .with_ffi(&program.extern_functions, &program.opaque_handles)
        .recovering(recovery);
        for (impl_index, trait_impl) in program.trait_impls.iter().enumerate() {
            // Trait impl collection has already resolved and validated this
            // nominal identity; the fixed-point pass cannot observe a missing
            // trait or method without an internal Program corruption.
            let trait_info = &program.traits[&trait_impl.trait_name];
            let substitutions = self_type_substitutions(
                &trait_info.decl,
                &trait_impl.trait_args,
                trait_impl.for_type.clone(),
            );
            for (method_name, impl_method) in &trait_impl.methods {
                let trait_method = &trait_info.methods[method_name];
                let mut mapped = BTreeSet::new();
                for requirement in &trait_method.signature.rng_clone_safe_type_params {
                    let resolved =
                        substitute_type(&Type::TypeParam(requirement.clone()), &substitutions);
                    // A default method that copies a `T` value must not copy
                    // a closure, a unique task result, a handle or a resource.
                    clone_checker.reject_noncloneable_parts(
                        &format!(
                            "impl method `{method_name}` (the trait's default body copies `{resolved}`)"
                        ),
                        &resolved,
                        impl_method.decl.span,
                    )?;
                    match rng_clone_safety_in_context_with_modules(
                        &resolved,
                        &program.classes,
                        &program.enums,
                        &program.imported_modules,
                        &program.module_registry,
                    ) {
                        RngCloneSafety::Safe => {}
                        RngCloneSafety::ContainsRng => {
                            return Err(Diagnostic::coded_at(
                                "AU3007",
                                impl_method.decl.span,
                                format!(
                                    "impl method `{}` cannot satisfy the trait's clone-safety contract because `{}` contains non-cloneable `random.Rng` state",
                                    method_name, resolved
                                ),
                            ));
                        }
                        RngCloneSafety::Unknown => {
                            let params = rng_clone_obligation_params_in_context_with_modules(
                                &resolved,
                                &program.classes,
                                &program.enums,
                                &program.imported_modules,
                                &program.module_registry,
                            );
                            if params.is_empty() {
                                return Err(Diagnostic::coded_at(
                                    "AU3007",
                                    impl_method.decl.span,
                                    format!(
                                        "impl method `{}` cannot prove the trait's clone-safety requirement for `{}`",
                                        method_name, resolved
                                    ),
                                ));
                            }
                            mapped.extend(params);
                        }
                    }
                }
                mapped_impl_contracts.insert((impl_index, method_name.clone()), mapped);
            }
        }
        for ((impl_index, method_name), obligations) in &mapped_impl_contracts {
            let target = &mut program.trait_impls[*impl_index]
                .methods
                .get_mut(method_name)
                .expect("contract-mapped impl method should still exist")
                .signature
                .rng_clone_safe_type_params;
            let before = target.len();
            target.extend(obligations.iter().cloned());
            changed |= target.len() != before;
        }
        let mapped_impl_array_equality_contracts = {
            let contract_checker = FunctionChecker::new(
                &program.module_name,
                &type_names,
                &type_arities,
                &canonical_type_names,
                &program.classes,
                &program.enums,
                &program.functions,
                &program.constants,
                &program.traits,
                &program.trait_impls,
                &program.imported_modules,
                &program.module_registry,
            )
            .with_ffi(&program.extern_functions, &program.opaque_handles)
            .recovering(recovery);
            let mut mapped = BTreeMap::<(usize, String), BTreeSet<String>>::new();
            for (impl_index, trait_impl) in program.trait_impls.iter().enumerate() {
                // Trait implementations have already been validated and linked
                // before contract propagation begins.
                let trait_info = &program.traits[&trait_impl.trait_name];
                let substitutions = self_type_substitutions(
                    &trait_info.decl,
                    &trait_impl.trait_args,
                    trait_impl.for_type.clone(),
                );
                for (method_name, impl_method) in &trait_impl.methods {
                    let trait_method = &trait_info.methods[method_name];
                    let mut requirements = BTreeSet::new();
                    for requirement in &trait_method.signature.array_equality_safe_type_params {
                        let resolved =
                            substitute_type(&Type::TypeParam(requirement.clone()), &substitutions);
                        if let Some(array_ty) = contract_checker.array_in_equality_type(&resolved) {
                            return Err(Diagnostic::coded_at(
                                "AU2003",
                                impl_method.decl.span,
                                format!(
                                    "impl method `{method_name}` cannot satisfy the trait's equality contract because `{resolved}` contains `{array_ty}`, whose equality is unavailable"
                                ),
                            )
                            .with_help(
                                "compare Array elements explicitly, or compare a chosen scalar summary such as shape, length, or a reduction result",
                            ));
                        }
                        requirements.extend(contract_checker.array_equality_type_params(&resolved));
                    }
                    mapped.insert((impl_index, method_name.clone()), requirements);
                }
            }
            mapped
        };
        for ((impl_index, method_name), obligations) in &mapped_impl_array_equality_contracts {
            let target = &mut program.trait_impls[*impl_index]
                .methods
                .get_mut(method_name)
                .expect("equality-contract-mapped impl method should still exist")
                .signature
                .array_equality_safe_type_params;
            let before = target.len();
            target.extend(obligations.iter().cloned());
            changed |= target.len() != before;
        }
        if !changed {
            program.closures = constant_closure_infos.clone();
            program.closures.extend(closure_infos);
            program.comprehensions = field_default_comprehensions.clone();
            program
                .comprehensions
                .extend(constant_comprehension_infos.clone());
            program.comprehensions.extend(comprehension_infos);
            // An explicit impl may honor a trait clone-safety contract, but it
            // may not silently strengthen it: bound-based callers can enforce
            // only requirements declared by the trait method itself.
            for ((impl_index, method_name), body_obligations) in body_impl_obligations {
                let allowed = mapped_impl_contracts
                    .get(&(impl_index, method_name.clone()))
                    .cloned()
                    .unwrap_or_default();
                let unsupported = body_obligations
                    .difference(&allowed)
                    .cloned()
                    .collect::<Vec<_>>();
                if !unsupported.is_empty() {
                    let method = &program.trait_impls[impl_index].methods[&method_name];
                    return Err(Diagnostic::coded_at(
                        "AU3007",
                        method.decl.span,
                        format!(
                            "impl method `{}` would strengthen its trait's clone-safety contract for type parameter{} {}; put the clone-producing behavior in the trait default method so callers can enforce it",
                            method_name,
                            if unsupported.len() == 1 { "" } else { "s" },
                            unsupported
                                .iter()
                                .map(|name| format!("`{}`", name))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                }
            }
            for ((impl_index, method_name), body_obligations) in
                body_impl_array_equality_obligations
            {
                let allowed = mapped_impl_array_equality_contracts
                    .get(&(impl_index, method_name.clone()))
                    .cloned()
                    .unwrap_or_default();
                let unsupported = body_obligations
                    .difference(&allowed)
                    .cloned()
                    .collect::<Vec<_>>();
                if !unsupported.is_empty() {
                    let method = &program.trait_impls[impl_index].methods[&method_name];
                    return Err(Diagnostic::coded_at(
                        "AU2003",
                        method.decl.span,
                        format!(
                            "impl method `{method_name}` would strengthen its trait's equality contract for type parameter{} {}; put the equality-bearing behavior in the trait default method so callers can enforce it",
                            if unsupported.len() == 1 { "" } else { "s" },
                            unsupported
                                .iter()
                                .map(|name| format!("`{name}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                }
            }
            break;
        }
    }

    let top_level_checker = FunctionChecker::new(
        &program.module_name,
        &type_names,
        &type_arities,
        &canonical_type_names,
        &program.classes,
        &program.enums,
        &program.functions,
        &program.constants,
        &program.traits,
        &program.trait_impls,
        &program.imported_modules,
        &program.module_registry,
    )
    .with_ffi(&program.extern_functions, &program.opaque_handles)
    .recovering(recovery);
    top_level_checker.check_top_level(&program.top_level_stmts)?;
    program
        .closures
        .extend(top_level_checker.closure_infos.borrow().clone());
    program
        .comprehensions
        .extend(top_level_checker.comprehension_infos.borrow().clone());

    super::aliases::validate_alias_contracts(&program, &type_names, &type_arities)?;
    super::type_param_calls::validate_type_param_calls(
        &type_names.type_param_calls.borrow(),
        &program.module_registry,
        &program.imported_modules,
    )?;
    super::fixed_arrays::validate_layouts(&program)?;
    Ok(program)
}

fn register_visible_namespace_types(
    namespace: &ModuleNamespace,
    prefix: &str,
    definitions: &mut TypeDefinitions,
    arities: &mut BTreeMap<String, usize>,
    canonical_names: &mut BTreeMap<String, String>,
) {
    definitions.non_value_names.insert(prefix.to_string());
    for (name, alias) in &namespace.aliases {
        let visible = format!("{prefix}.{name}");
        definitions.insert(visible.clone(), alias.decl.span);
        arities.insert(visible.clone(), alias.decl.type_params.len());
        definitions.imported_aliases.insert(visible, alias.clone());
    }
    let nominals = namespace
        .classes
        .iter()
        .map(|(name, info)| {
            (
                name,
                &info.module_name,
                &info.decl.name,
                info.decl.span,
                info.decl.type_params.len(),
            )
        })
        .chain(namespace.enums.iter().map(|(name, info)| {
            (
                name,
                &info.module_name,
                &info.decl.name,
                info.decl.span,
                info.decl.type_params.len(),
            )
        }))
        .chain(
            namespace
                .opaque_handles
                .iter()
                .map(|(name, info)| (name, &info.module_name, &info.decl.name, info.decl.span, 0)),
        )
        .chain(namespace.traits.iter().map(|(name, info)| {
            (
                name,
                &info.module_name,
                &info.decl.name,
                info.decl.span,
                info.decl.type_params.len(),
            )
        }));
    for (name, module, original, span, arity) in nominals {
        let visible = format!("{prefix}.{name}");
        definitions.insert(visible.clone(), span);
        arities.insert(visible.clone(), arity);
        canonical_names.insert(visible.clone(), format!("{module}.{original}"));
        if let Some(trait_info) = namespace.traits.get(name) {
            definitions.register_imported_trait(&visible, trait_info);
            definitions.non_value_names.insert(visible);
        }
    }
    for (name, child) in &namespace.modules {
        register_visible_namespace_types(
            child,
            &format!("{prefix}.{name}"),
            definitions,
            arities,
            canonical_names,
        );
    }
}

/// Makes each trait an imported module exports nameable as
/// `prefix.Trait` in bounds, supertraits, and implementations.
fn register_visible_namespace_traits(
    namespace: &ModuleNamespace,
    prefix: &str,
    traits: &mut BTreeMap<String, TraitInfo>,
) {
    for (name, info) in &namespace.traits {
        traits.insert(format!("{prefix}.{name}"), info.clone());
    }
    for (name, child) in &namespace.modules {
        register_visible_namespace_traits(child, &format!("{prefix}.{name}"), traits);
    }
}

pub(super) fn register_module_namespace_types(
    namespace: &ModuleNamespace,
    type_names: &mut TypeDefinitions,
    type_arities: &mut BTreeMap<String, usize>,
) {
    for alias in namespace.aliases.values() {
        let qualified_name = format!("{}.{}", namespace.path, alias.decl.name);
        type_names.insert(qualified_name.clone(), alias.decl.span);
        type_arities.insert(qualified_name.clone(), alias.decl.type_params.len());
        type_names
            .imported_aliases
            .insert(qualified_name, alias.clone());
    }
    for handle in namespace.opaque_handles.values() {
        let qualified_name = format!("{}.{}", namespace.path, handle.decl.name);
        type_names.insert(qualified_name.clone(), handle.decl.span);
        type_arities.insert(qualified_name, 0);
    }
    for class in namespace.classes.values() {
        let qualified_name = format!("{}.{}", namespace.path, class.decl.name);
        if class.decl.c_layout {
            type_names.c_class_names.insert(qualified_name.clone());
        }
        type_names.insert(qualified_name.clone(), class.decl.span);
        type_arities.insert(qualified_name, class.decl.type_params.len());
    }
    for enum_info in namespace.enums.values() {
        let qualified_name = format!("{}.{}", namespace.path, enum_info.decl.name);
        type_names.insert(qualified_name.clone(), enum_info.decl.span);
        type_arities.insert(qualified_name, enum_info.decl.type_params.len());
    }
    for trait_info in namespace.traits.values() {
        let qualified_name = format!("{}.{}", namespace.path, trait_info.decl.name);
        type_names.register_imported_trait(&qualified_name, trait_info);
        type_names.non_value_names.insert(qualified_name.clone());
        type_names.insert(qualified_name.clone(), trait_info.decl.span);
        type_arities.insert(qualified_name, trait_info.decl.type_params.len());
    }
    // A type the module brought in with `from other import Name` appears in
    // its signatures under the declaring module's name.
    for class in namespace.all_classes.values() {
        if !class.module_name.is_empty() && class.module_name != namespace.path {
            let qualified_name = format!("{}.{}", class.module_name, class.decl.name);
            if class.decl.c_layout {
                type_names.c_class_names.insert(qualified_name.clone());
            }
            type_names.insert(qualified_name.clone(), class.decl.span);
            type_arities.insert(qualified_name, class.decl.type_params.len());
        }
    }
    for enum_info in namespace.all_enums.values() {
        if !enum_info.module_name.is_empty() && enum_info.module_name != namespace.path {
            let qualified_name = format!("{}.{}", enum_info.module_name, enum_info.decl.name);
            type_names.insert(qualified_name.clone(), enum_info.decl.span);
            type_arities.insert(qualified_name, enum_info.decl.type_params.len());
        }
    }
    for trait_info in namespace.all_traits.values() {
        if !trait_info.module_name.is_empty() && trait_info.module_name != namespace.path {
            let qualified_name = format!("{}.{}", trait_info.module_name, trait_info.decl.name);
            type_names.register_imported_trait(&qualified_name, trait_info);
            type_names.non_value_names.insert(qualified_name.clone());
            type_names.insert(qualified_name.clone(), trait_info.decl.span);
            type_arities.insert(qualified_name, trait_info.decl.type_params.len());
        }
    }
    for child in namespace.modules.values() {
        register_module_namespace_types(child, type_names, type_arities);
    }
    for imported in namespace.imported_modules.values() {
        register_module_namespace_types(imported, type_names, type_arities);
    }
}

pub(super) fn register_public_namespace_opaque_handles(
    namespace: &ModuleNamespace,
    handles: &mut BTreeMap<String, OpaqueHandleInfo>,
) {
    for handle in namespace.opaque_handles.values() {
        handles.insert(
            format!("{}.{}", namespace.path, handle.decl.name),
            handle.clone(),
        );
    }
    for child in namespace.modules.values() {
        register_public_namespace_opaque_handles(child, handles);
    }
    for imported in namespace.imported_modules.values() {
        register_public_namespace_opaque_handles(imported, handles);
    }
}

/// `Span[T]` may be a bare or `mut` parameter type or the pointee of a
/// `-> view Span[T] from origin` result, and nothing else (ADR-0061, B1).
fn reject_signature_span_positions(
    params: &[crate::ast::Param],
    param_types: &[Type],
    return_type_ref: &crate::ast::TypeRef,
    return_type: &Type,
    returns_view: bool,
) -> Result<()> {
    for (param, ty) in params.iter().zip(param_types) {
        if !super::types::type_contains_span(ty) {
            continue;
        }
        if param.mode == crate::ast::ParamMode::Own {
            return Err(super::types::span_position_error(
                ty,
                param.ty.span,
                "an `own` parameter type",
            ));
        }
        if param.default.is_some() {
            return Err(super::types::span_position_error(
                ty,
                param.ty.span,
                "a parameter with a default",
            ));
        }
    }
    if super::types::type_contains_span(return_type) && !returns_view {
        return Err(super::types::span_position_error(
            return_type,
            return_type_ref.span,
            "an owned result type",
        ));
    }
    Ok(())
}

/// The `impl` block with its associated types appended to its trait
/// arguments, in the order the trait declares them, since each associated
/// type is a trailing trait type parameter.
/// Gives each method of a trait implementation the `requires` and
/// `ensures` clauses of the trait method it implements, so a call through
/// the trait and a direct call rely on the same contract. A method may
/// repeat the trait's clauses or omit them; anything else would change what
/// callers through the trait rely on.
fn inherit_trait_contracts(
    module: &mut Module,
    traits: &BTreeMap<String, TraitInfo>,
) -> Result<()> {
    for item in &mut module.items {
        let Item::Impl(impl_decl) = item else {
            continue;
        };
        let Some(trait_info) = traits.get(&impl_decl.trait_name) else {
            continue;
        };
        for method in &mut impl_decl.methods {
            let Some(trait_method) = trait_info.methods.get(&method.name) else {
                continue;
            };
            let inherited = &trait_method.decl.contracts;
            if method.contracts.is_empty() && inherited.is_empty() {
                continue;
            }
            // An implementation may weaken the trait's `requires` by
            // stating its own, and strengthen its `ensures` by adding more;
            // it keeps every `ensures` the trait states. `aura verify`
            // proves that the trait's `requires` imply its own.
            if let Some(param) = method
                .params
                .iter()
                .zip(&trait_method.decl.params)
                .find(|(param, expected)| param.name != expected.name)
            {
                return Err(Diagnostic::coded_at(
                    "AU2048",
                    param.0.span,
                    format!(
                        "the `{}` implementation of `{}` names this parameter `{}`; the trait's clauses read it as `{}`",
                        impl_decl.trait_name, method.name, param.0.name, param.1.name
                    ),
                ));
            }
            let states_requires = method
                .contracts
                .iter()
                .any(|clause| clause.kind == crate::ast::ContractKind::Requires);
            let mut contracts: Vec<crate::ast::ContractClause> = Vec::new();
            for clause in inherited {
                if clause.kind == crate::ast::ContractKind::Requires && states_requires {
                    continue;
                }
                contracts.push(clause.clone());
            }
            for clause in &method.contracts {
                let repeated = contracts
                    .iter()
                    .any(|kept| kept.kind == clause.kind && kept.text == clause.text);
                if !repeated {
                    contracts.push(clause.clone());
                }
            }
            method.contracts = contracts;
        }
    }
    Ok(())
}

/// Binds the supertraits of each imported trait under their qualified
/// names (`module.Name`), so a bound by an imported subtrait reaches the
/// supertrait's methods without importing the supertrait as well.
fn bind_imported_supertraits(
    traits: &mut BTreeMap<String, TraitInfo>,
    module_name: &str,
    registry: &BTreeMap<String, ModuleNamespace>,
) {
    let mut pending = traits.values().cloned().collect::<Vec<_>>();
    while let Some(info) = pending.pop() {
        if info.module_name == module_name {
            continue;
        }
        for supertrait in &info.supertraits {
            let (owner, base) = match supertrait.trait_name.rsplit_once('.') {
                Some((owner, base)) => (owner, base),
                None => (info.module_name.as_str(), supertrait.trait_name.as_str()),
            };
            let Some(found) = registry
                .get(owner)
                .and_then(|namespace| namespace.all_traits.get(base))
            else {
                continue;
            };
            let qualified = format!("{owner}.{base}");
            if let std::collections::btree_map::Entry::Vacant(entry) = traits.entry(qualified) {
                entry.insert(found.clone());
                pending.push(found.clone());
            }
        }
    }
}

/// The implementation with its `type Name = T` lines as trailing trait
/// arguments. An associated type that a supertrait fixes may be left out:
/// it becomes a placeholder, named in the second result, for the
/// supertrait's implementation to fill.
fn impl_with_assoc_type_args(
    impl_decl: &ImplDecl,
    trait_info: &TraitInfo,
    traits: &BTreeMap<String, TraitInfo>,
) -> Result<(ImplDecl, Vec<String>)> {
    let declared = &trait_info.decl.assoc_types;
    for binding in &impl_decl.assoc_types {
        if !declared.iter().any(|assoc| assoc.name == binding.name) {
            return Err(Diagnostic::coded_at(
                "AU2002",
                binding.span,
                format!(
                    "trait `{}` has no associated type `{}`",
                    trait_info.decl.name, binding.name
                ),
            ));
        }
    }
    let inherited = super::assoc_bounds::inherited_assoc_names(&trait_info.decl, traits);
    let mut open = Vec::new();
    let mut impl_decl = impl_decl.clone();
    for assoc in declared {
        let binding = impl_decl
            .assoc_types
            .iter()
            .find(|binding| binding.name == assoc.name);
        let arg = match binding {
            Some(binding) => binding.target.clone(),
            None if impl_decl.delegation.is_some() || inherited.contains(&assoc.name) => {
                open.push(crate::ast::assoc_type_param_name(&assoc.name));
                super::assoc_bounds::inherited_placeholder(&assoc.name, impl_decl.span)
            }
            None => {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    impl_decl.span,
                    format!(
                        "this implementation of `{}` must fix its associated type `{}`",
                        trait_info.decl.name, assoc.name
                    ),
                )
                .with_help(format!(
                    "add `type {} = ...` before the methods",
                    assoc.name
                )));
            }
        };
        impl_decl.trait_args.push(arg);
    }
    Ok((impl_decl, open))
}

/// How many supertrait implementations an implementation of `trait_name`
/// may wait for before its own associated types are known.
fn inherited_assoc_depth(
    trait_name: &str,
    traits: &BTreeMap<String, TraitInfo>,
    fuel: usize,
) -> usize {
    let Some(info) = traits.get(trait_name).filter(|_| fuel > 0) else {
        return 0;
    };
    if super::assoc_bounds::inherited_assoc_names(&info.decl, traits).is_empty() {
        return 0;
    }
    1 + info
        .decl
        .supertraits
        .iter()
        .filter_map(|supertrait| supertrait.named_parts())
        .map(|(name, _)| inherited_assoc_depth(name, traits, fuel - 1))
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
#[test]
fn property_write_discovery_rewrites_only_sites_in_the_current_module() {
    use super::property_reads::check_with_property_reads;

    let declaration = include_str!("../../tests/fixtures/parse-pass/property_setter.au");
    let original = crate::parser::parse(declaration).unwrap();
    let with_write = format!(
        "{declaration}\ndef main():\n    mut counter = Counter(stored=0)\n    counter.count = 1\n"
    );
    let generated = crate::parser::parse(&with_write).unwrap();
    // A preceding expansion can supply a body with sites absent from the
    // module the rewriter is walking. Report that site instead of retrying.
    let error = check_with_property_reads(original, ModuleContext::default(), |_, context| {
        check_with_context_once(generated.clone(), context, None)
    })
    .unwrap_err();
    assert_eq!(error.code, "AU2064");
    assert_eq!(
        error.span,
        Some(crate::diag::Span::new(with_write.lines().count(), 5))
    );
    assert!(error.message.contains("cannot lower a property assignment"));

    // A check of a different module cannot publish its write positions into
    // this rewrite, even when both modules use the same line and column.
    let foreign = ModuleContext {
        module_name: "foreign".into(),
        ..ModuleContext::default()
    };
    let checked = check_with_property_reads(generated.clone(), ModuleContext::default(), |_, _| {
        check_with_context_once(generated.clone(), foreign.clone(), None)
    })
    .unwrap();
    let Some(Item::Function(main)) = checked.module.items.last() else {
        panic!("expected main");
    };
    assert!(
        matches!(&main.body[1], Stmt::Assign(assign) if matches!(&assign.target, AssignTarget::Member {field, ..} if field == "count"))
    );
}
