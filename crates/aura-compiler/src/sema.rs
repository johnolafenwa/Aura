mod capabilities;
pub(crate) mod diagnostics;
mod drop_hooks;
use capabilities::resolve_param_passings;
pub(crate) use capabilities::{assertion_dispatch_is_non_consuming, resolve_param_passing};
pub(crate) use drop_hooks::DROP_HOOK;
mod atomic_order;
mod callables;
mod integer_bits;
pub use aura_core::types::{
    CallableType, ClosureCallKind, ClosureCapture, ClosureCaptureMode, ClosureId, ClosureInfo,
    ClosureOwner, FunctionParamContract,
};
pub(crate) use callables::callable_slot_admission;
pub(crate) use callables::closure_signature_matches_function;
pub(crate) use callables::BOUND_RECEIVER_CAPTURE;
use callables::{
    callable_contract_mismatch, capturing_closure_branch_diagnostic,
    capturing_closure_branch_mismatch, check_callable_adapter_positions, check_callable_positions,
    default_argument_references_param, function_type_mismatch_message, required_ordered_arg,
    same_callable_contracts, ClosureArgumentPolicy, LambdaTypingRequest,
};
pub(crate) use loans::{
    loop_ends_view_before_body, synthetic_returned_view_decl, SYNTHETIC_CALLABLE_DECL,
};
pub(crate) use types::closure_call_kind_for;
mod display;
pub(crate) mod fixed_arrays;
mod generator_exprs;
mod generator_loops;
mod generators;
pub(crate) use display::{is_prelude_display, DISPLAY_METHOD, DISPLAY_TRAIT};
pub(crate) use generators::is_generator_wrapper;
mod iterator_loops;
mod prelude;
mod property_reads;
#[cfg(test)]
mod property_reads_tests;
mod property_setters;
mod resolve;
use resolve::{
    find_namespace_in_modules, find_registered_namespace, reject_reserved_type_name,
    validate_type_params,
};
mod trait_objects;
pub(crate) use trait_objects::dyn_call_obstacle;
mod traits;
pub(crate) use traits::{
    binary_operator_trait, hidden_bound_type_params, merge_trait_bounds, self_type_substitutions,
    unary_operator_trait,
};
use traits::{
    lower_supertraits, lower_trait_bounds, lower_trait_bounds_with_self,
    reject_builtin_trait_method_collisions,
};

mod places;
use places::{PlacePath, PlaceProjection, ProjectionPath};
mod loans;
pub(crate) mod lookup;
pub(crate) mod recover;
#[cfg(test)]
use loans::block_end_span;
use loans::{
    arm_writes_back_through, last_name_reference_span_in_match, last_name_reference_span_in_stmt,
    view_return_contract_key, ActiveMatchBorrow, BorrowedCallPlace, ViewBinding,
};

#[cfg(test)]
use program::register_module_namespace_types;
#[cfg(test)]
use properties::{
    copy_class_info_from_modules, copy_enum_info_from_modules, type_is_copy_in_context,
};
#[cfg(test)]
use types::type_pattern_specificity;
mod contracts;
pub(crate) use contracts::tensor_dtype;
pub(crate) use contracts::RESULT_NAME as CONTRACT_RESULT_NAME;
mod decorators;
mod init;
pub(crate) use decorators::{DECORATED_PREFIX, UNDECORATED_PREFIX};
pub(crate) use init::visit_expr;
pub(crate) mod delegation;
mod json_derive;
pub(crate) use json_derive::GENERATED_LINE_OFFSET;
pub(crate) use std_derive::wrote_line as derived_std_line;
mod module_state;
#[cfg(test)]
mod module_state_tests;
pub use module_state::StateImage;
pub(crate) use program::{check_with_profile, CheckedFor};
mod program;
mod shared_namespace;
pub use shared_namespace::SharedNamespace;
pub(crate) use shared_namespace::{reachable_from, reachable_namespaces};
mod std_derive;
mod tensor_derive;
#[cfg(test)]
pub(crate) use program::FAST_FALLBACKS;
pub(crate) use program::INITIALIZER_NAME;
pub use program::{
    AliasInfo, ClassInfo, ConstantInfo, EnumInfo, EnumPayloadFieldInfo, EnumVariantInfo,
    ExternFunctionInfo, FieldInfo, FunctionInfo, FunctionSignature, ImportedBinding, MethodInfo,
    ModuleContext, ModuleNamespace, OpaqueHandleInfo, Program, TraitImplInfo, TraitImplMethodInfo,
    TraitInfo, TraitMethodInfo,
};
mod aliases;
mod assoc_bounds;
mod inline_asm;
mod iterator_ends;
mod iterator_fast;
mod iterator_fast_args;
#[cfg(test)]
mod iterator_fast_tests;
mod iterator_frames;
mod iterator_pipelines;
pub(crate) use aliases::{expand_alias_callee, specialized_alias_callee};
mod managers;
pub(crate) use managers::{
    classify_manager, hidden_manager_binding, manager_method_call, ManagerEntry, ManagerExit,
};
#[cfg(test)]
mod ownership_soundness_tests;
mod patterns;
mod structural_patterns;
mod unions;
#[cfg(test)]
mod unions_security_tests;
use aura_core::type_budget;
pub(crate) use unions::narrowed_read_place;
pub use unions::{NarrowedRead, NarrowedReadId, UnionInjection, UnionInjectionId};
mod type_param_calls;
pub(crate) use type_param_calls::{
    collect_type_param_calls, lookup_type_param_call, specialized_functions,
};
pub use type_param_calls::{GenericUse, TypeParamCall, TypeParamCallId};
pub(crate) mod c_layout_queries;
mod c_union_writes;
pub(crate) use c_union_writes::setter_statement as state_union_setter_statement;
#[cfg(test)]
mod type_budget_tests;
mod types;
pub(crate) use types::builtin_enum_variants;
pub(crate) use types::{lookup_type, optional_type, poll_type, text_convenience_result_type};

/// Whether a type has a `None` member: the unit type itself, a union that
/// contains it, or a type parameter whose instantiation may.
fn type_admits_none(ty: &Type) -> bool {
    match ty {
        Type::Unit | Type::TypeParam(_) => true,
        Type::Union(union) => union.members.iter().any(type_admits_none),
        _ => false,
    }
}
pub(crate) use aura_core::types::UnionType;

/// The one contract a union receiver's trait method resolves to across
/// every member (ADR-0052 A8).
struct UnionTraitMethod {
    receiver: Option<crate::ast::ReceiverKind>,
    decl_type_params: Vec<String>,
    decl_params: Vec<crate::ast::Param>,
    param_passings: Vec<ReceiverKind>,
    param_types: Vec<Type>,
    return_type: Type,
    type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    rng_clone_safe_type_params: BTreeSet<String>,
    array_equality_safe_type_params: BTreeSet<String>,
    substitutions: HashMap<String, Type>,
}
pub use aura_core::types::{ReturnedViewType, TraitBound, Type, TRAIT_OBJECT_TYPE_NAME};
pub use types::TypeDefinitions;
pub(crate) use types::TypeSourceRef;
use types::{
    collect_type_params_from_type, collect_type_ref_type_params, lower_type, lower_type_with_self,
    merged_type_param_scope, substitute_trait_bounds, type_param_scope, unify_type_pattern,
};
pub(crate) use types::{
    has_unresolved_type_params, returned_view_pointee, substitute_alias_type,
    substitute_trait_bound, substitute_type, substitutions_from_decl_type_args,
    trait_impl_specificity, trait_impl_specificity_parts, type_pattern_matches, wrap_returned_view,
};
mod raw_pointers;
pub(crate) use raw_pointers::{raw_pointer_parameter, raw_pointer_result};
mod properties;
pub(crate) use properties::integer_type_bounds;
#[cfg(test)]
use properties::is_builtin_copy_named_type;
pub(crate) use properties::is_builtin_io_resource_type;
use properties::{
    array_element_type, is_array_dtype, is_builtin_type, is_float_type, is_integer_type,
    is_numeric_type, is_string_type, map_key_value_types, preserves_qualified_builtin_type_name,
    rng_clone_obligation_params_in_context_with_modules, rng_clone_safety_in_context_with_modules,
    set_element_type, type_contains_closure_value, type_contains_loan_closure, type_contains_named,
    type_is_copy_in_context_with_modules, type_reaches_class_through_non_indirect_fields,
    vec_element_type, ArrayDtypeClass, RngCloneSafety, TaskObservationSummary,
};

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::ast::{
    Argument, AssignStmt, AssignTarget, BinaryOp, BindingTarget, ClassDecl, CompareLink,
    ComprehensionClause, ComprehensionOutput, ContractKind, EnumDecl, Expr, ExprKind, FunctionDecl,
    ImplDecl, Item, LambdaParam, LiteralPattern, LiteralPatternKind, MatchExprArm, MatchStmt,
    Module, Param, ParamMode, Pattern, ReceiverKind, Stmt, TraitDecl, TypeRef, UnaryOp,
    VariantPattern, WithStmt,
};
use crate::call::{
    bind_call_arguments, callable_params_from_decl, list_binary_result_type,
    sequence_builtin_element_type, BuiltinAssociatedFunction, BuiltinClassConstructor,
    BuiltinFunction, BuiltinMember, CallConvention,
};
use crate::diag::{Diagnostic, Result};
use crate::integer::{
    integer_type_bounds as integer_type_bounds_impl, IntegerBounds, IntegerValue,
};
use crate::runtime_value::{parse_format_spec, validate_format_spec_for_type};

/// The clauses a `for` loop body may start with. `decreases` is listed so
/// the checker can reject it with a clear message.
const ALL_LOOP_CLAUSES: &[ContractKind] = &[ContractKind::Invariant, ContractKind::Decreases];

const NO_IDENTITY_EQUALITY_NOTE: &str =
    "Aura has no identity-equality fallback; equality-dependent operations require a defined value relation";

pub(crate) fn is_duration_type(ty: &Type) -> bool {
    *ty == Type::named("Duration")
}

pub(crate) fn builtin_duration_binary_result(
    op: BinaryOp,
    left_ty: &Type,
    right_ty: &Type,
) -> Option<Type> {
    let duration = Type::named("Duration");
    let int64 = Type::named("int64");
    match op {
        BinaryOp::Add | BinaryOp::Sub if left_ty == &duration && right_ty == &duration => {
            Some(duration)
        }
        BinaryOp::Mul
            if (left_ty == &duration && right_ty == &int64)
                || (left_ty == &int64 && right_ty == &duration) =>
        {
            Some(duration)
        }
        BinaryOp::FloorDiv if left_ty == &duration && right_ty == &int64 => Some(duration),
        BinaryOp::Eq
        | BinaryOp::NotEq
        | BinaryOp::Less
        | BinaryOp::LessEq
        | BinaryOp::Greater
        | BinaryOp::GreaterEq
            if left_ty == &duration && right_ty == &duration =>
        {
            Some(Type::named("bool"))
        }
        _ => None,
    }
}

/// Stable semantic identity for one comprehension expression.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct ComprehensionId {
    pub module_name: String,
    pub owner: ClosureOwner,
    pub line: usize,
    pub column: usize,
}

impl ComprehensionId {
    pub fn new(module_name: &str, owner: ClosureOwner, span: crate::diag::Span) -> Self {
        Self {
            module_name: module_name.to_string(),
            owner,
            line: span.line,
            column: span.column,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComprehensionClauseInfo {
    pub binding_type: Type,
    /// Queue iteration receives an owned payload. Other bare comprehension
    /// sources yield copy values or shared collection elements.
    pub receive_owned: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComprehensionInfo {
    pub id: ComprehensionId,
    pub result_type: Type,
    pub clauses: Vec<ComprehensionClauseInfo>,
}

pub(crate) fn type_is_copy_in_program(ty: &Type, program: &Program) -> bool {
    type_is_copy_in_context_with_modules(
        ty,
        &program.classes,
        &program.enums,
        &program.imported_modules,
        &program.module_registry,
    )
}

#[cfg(test)]
fn check(module: Module) -> Result<Program> {
    check_with_context(module, ModuleContext::default())
}

pub(crate) fn check_with_context(module: Module, context: ModuleContext) -> Result<Program> {
    program::check_with_context(module, context)
}

/// `__init__` defines the class call and is never a member: neither
/// `value.__init__(...)` nor `Class.__init__` names it (ADR-0059).
fn reject_initializer_member(expr: &Expr) -> Result<()> {
    let member = match &expr.kind {
        ExprKind::Member { field, .. } => Some((field, expr.span)),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Member { field, .. } => Some((field, callee.span)),
            _ => None,
        },
        _ => None,
    };
    match member {
        Some((field, span)) if field == DROP_HOOK => Err(Diagnostic::coded_at(
            "AU2066",
            span,
            "`__drop__` runs automatically when an owner releases the value",
        )),
        Some((field, span)) if field == INITIALIZER_NAME => Err(Diagnostic::coded_at(
            "AU2005",
            span,
            "`__init__` cannot be called as a method or used as a value",
        )
        .with_help("call the class itself, as in `Server(...)`, to construct a new object")),
        _ => Ok(()),
    }
}

fn validate_params(receiver: Option<ReceiverKind>, params: &[Param], owner: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    for param in params {
        if receiver.is_some() && param.name == "self" {
            return Err(Diagnostic::at(
                param.span,
                format!("parameter `self` conflicts with the receiver on {}", owner),
            ));
        }
        if !seen.insert(&param.name) {
            return Err(Diagnostic::at(
                param.span,
                format!("duplicate parameter `{}` on {}", param.name, owner),
            ));
        }
    }
    Ok(())
}

fn validate_ffi_signature(
    decl: &crate::ast::ExternFunctionDecl,
    opaque_handles: &BTreeMap<String, OpaqueHandleInfo>,
    classes: &BTreeMap<String, ClassInfo>,
    type_names: &TypeDefinitions,
    type_arities: &BTreeMap<String, usize>,
    canonical_type_names: &BTreeMap<String, String>,
) -> Result<()> {
    // The parser accepts only the ratified `extern "C"` spelling and owns its
    // user-facing diagnostic. Semantic checking therefore never receives an
    // alternate ABI from source and need not duplicate that unreachable gate.
    validate_params(
        None,
        &decl.params,
        &format!("extern function `{}`", decl.name),
    )?;

    for (index, param) in decl.params.iter().enumerate() {
        if matches!(param.ty.kind, crate::ast::TypeRefKind::Function { .. }) {
            if decl.blocking {
                return Err(Diagnostic::coded_at(
                    "AU4100",
                    param.ty.span,
                    "a blocking foreign call cannot take a callback",
                )
                .with_help("remove `blocking` to run the callback on the calling worker"));
            }
            let ty = lower_type(
                &param.ty,
                type_names,
                type_arities,
                canonical_type_names,
                &BTreeMap::new(),
            )?;
            validate_ffi_callback(&param.name, param.mode, &ty, param.ty.span)?;
            continue;
        }
        if ffi_type_ref_is_raw_pointer(&param.ty) {
            return Err(Diagnostic::coded_at(
                "AU2005",
                param.ty.span,
                format!(
                    "FFI raw pointers are reserved; parameter `{}` must use a str, list[uint8], or opaque handle contract",
                    param.name
                ),
            )
            .with_help(
                "use bare `str` or `list[uint8]` for a const pointer-length view, `mut list[uint8]` for fixed-length copy-in/out, or declare an opaque handle",
            ));
        }
        let ty = lower_type(
            &param.ty,
            type_names,
            type_arities,
            canonical_type_names,
            &BTreeMap::new(),
        )?;
        validate_ffi_parameter(
            &param.name,
            param.mode,
            &ty,
            decl.c_string_param(index),
            decl.pointer_param(index),
            param.span,
            opaque_handles,
            classes,
        )?;
    }

    if matches!(
        decl.return_type.kind,
        crate::ast::TypeRefKind::Function { .. }
    ) {
        return Err(Diagnostic::coded_at(
            "AU2005",
            decl.return_type.span,
            "FFI callbacks are reserved; an extern declaration cannot return a function value",
        ));
    }
    if ffi_type_ref_is_raw_pointer(&decl.return_type) {
        return Err(Diagnostic::coded_at(
            "AU2005",
            decl.return_type.span,
            "FFI raw-pointer returns are reserved; use an opaque handle return type",
        ));
    }
    let return_type = lower_type(
        &decl.return_type,
        type_names,
        type_arities,
        canonical_type_names,
        &BTreeMap::new(),
    )?;
    validate_ffi_return(
        &return_type,
        decl.c_string_result,
        decl.return_type.span,
        opaque_handles,
        classes,
    )
}

fn ffi_type_ref_is_raw_pointer(ty: &TypeRef) -> bool {
    matches!(
        &ty.kind,
        crate::ast::TypeRefKind::Named { name, .. } if name == "Ptr"
    )
}

/// Checks the shape of an `export "C" def`: a plain module-level function
/// whose parameters and result cross the C boundary as scalars.
fn validate_exported_function(
    function: &FunctionDecl,
    signature: &FunctionSignature,
    return_type: &Type,
) -> Result<()> {
    let name = &function.name;
    let shape = |what: &str| {
        Err(Diagnostic::coded_at(
            "AU2005",
            function.span,
            format!("exported function `{name}` cannot {what}"),
        )
        .with_help("an `export \"C\"` function is a plain function of scalar parameters that C code can call by its name"))
    };
    if !function.type_params.is_empty() {
        return shape("have type parameters");
    }
    if !function.decorators.is_empty() {
        return shape("have decorators");
    }
    if function.view_return.is_some() {
        return shape("return a view");
    }
    if function.params.iter().any(|param| param.default.is_some()) {
        return shape("have parameter defaults");
    }
    for ((param, ty), passing) in function
        .params
        .iter()
        .zip(&signature.params)
        .zip(&signature.param_passings)
    {
        // A library build passes text as C text (ADR-0205); a freestanding
        // build refuses it.
        let text = *ty == Type::named("str") && *passing != ReceiverKind::BorrowMut;
        if !ffi_scalar_type(ty) && !text {
            return Err(Diagnostic::coded_at(
                "AU2002",
                param.span,
                format!(
                    "parameter `{}` of exported function `{name}` must be a scalar, a `mut` scalar or `str`, found `{}`",
                    param.name,
                    match passing {
                        ReceiverKind::BorrowMut => format!("mut {ty}"),
                        _ => ty.to_string(),
                    }
                ),
            )
            .with_help("the scalars are `bool`, `int8` to `int64`, `uint8` to `uint64`, `float32`, and `float64`; a `mut` scalar is a pointer to one in C, `str` is C text, and any other address is a `uint64`"));
        }
    }
    if *return_type != Type::Unit
        && !ffi_scalar_type(return_type)
        && *return_type != Type::named("str")
    {
        return Err(Diagnostic::coded_at(
            "AU2002",
            function.span,
            format!(
                "exported function `{name}` must return a scalar, `str` or `None`, found `{return_type}`"
            ),
        ));
    }
    Ok(())
}

fn ffi_scalar_type(ty: &Type) -> bool {
    ffi_scalar(ty).is_some()
}

fn ffi_opaque_handle(ty: &Type, handles: &BTreeMap<String, OpaqueHandleInfo>) -> bool {
    let Type::Named(name, args) = ty else {
        return false;
    };
    args.is_empty()
        && handles.iter().any(|(visible_name, handle)| {
            name == visible_name || name == &format!("{}.{}", handle.module_name, handle.decl.name)
        })
}

/// The `extern "C" class` that `ty` names, when it names one: a class
/// that crosses the C boundary laid out as a C struct.
pub(crate) fn ffi_struct<'a>(
    ty: &Type,
    classes: &'a BTreeMap<String, ClassInfo>,
) -> Option<&'a ClassInfo> {
    let Type::Named(name, args) = ty else {
        return None;
    };
    if !args.is_empty() {
        return None;
    }
    classes.iter().find_map(|(visible_name, class)| {
        (class.decl.c_layout
            && (name == visible_name
                || name == &format!("{}.{}", class.module_name, class.decl.name)))
            .then_some(class)
    })
}

/// The scalar an FFI scalar type crosses as.
pub(crate) fn ffi_scalar(ty: &Type) -> Option<crate::ffi::FfiScalar> {
    use crate::ffi::FfiScalar as Scalar;
    if ty.as_raw_pointer().is_some() {
        return Some(Scalar::U64);
    }
    let Type::Named(name, args) = ty else {
        return None;
    };
    if !args.is_empty() {
        return None;
    }
    Some(match name.as_str() {
        "bool" => Scalar::Bool,
        "int8" => Scalar::I8,
        "int16" => Scalar::I16,
        "int32" => Scalar::I32,
        "int64" => Scalar::I64,
        "uint8" => Scalar::U8,
        "uint16" => Scalar::U16,
        "uint32" => Scalar::U32,
        "uint64" => Scalar::U64,
        "float32" => Scalar::F32,
        "float64" => Scalar::F64,
        _ => return None,
    })
}

/// The C layout of the `extern "C" class` that `ty` names, when it names
/// one whose fields all have a C layout.
pub(crate) fn ffi_struct_layout(
    ty: &Type,
    classes: &BTreeMap<String, ClassInfo>,
) -> Option<crate::c_layout::CStruct> {
    use crate::c_layout::{CField, CStruct};
    let class = ffi_struct(ty, classes)?;
    // The layout carries the name the type goes by here, which is the name
    // an instance of the class carries.
    let Type::Named(name, _) = ty else {
        return None;
    };
    // A union is laid out from its members, which another class of the
    // same module holds as fields.
    let holder = match &class.decl.c_union {
        Some(members) => classes
            .values()
            .find(|other| other.decl.name == *members && other.module_name == class.module_name)?,
        None => class,
    };
    let fields = holder
        .decl
        .fields
        .iter()
        .map(|field| {
            let ty = &holder.fields.get(&field.name)?.ty;
            let lengths = holder.decl.c_arrays.get(&field.name);
            Some(CField {
                name: field.name.clone(),
                kind: ffi_field_kind(ty, lengths.map_or(&[], Vec::as_slice), classes)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let mut layout_controls = holder.decl.layout_controls.clone();
    layout_controls.inline_union = class.decl.layout_controls.inline_union;
    for (field, info) in &holder.fields {
        if matches!(&info.ty, Type::Named(name, _) if name == "fixed") {
            layout_controls.inline_arrays.insert(field.clone());
        }
    }
    Some(CStruct {
        name: name.clone(),
        fields,
        layout_controls: Box::new(layout_controls),
        union: class.decl.c_union.is_some(),
    })
}

/// What a field of type `ty` holds in C. `lengths` has one length for each
/// `list` layer of an `array[T, N]` field, the outer one first.
fn ffi_field_kind(
    ty: &Type,
    lengths: &[usize],
    classes: &BTreeMap<String, ClassInfo>,
) -> Option<crate::c_layout::CFieldKind> {
    use crate::c_layout::CFieldKind;
    if let Some((length, inner)) = lengths.split_first() {
        let Type::Named(name, args) = ty else {
            return None;
        };
        let [element] = args.as_slice() else {
            return None;
        };
        if name != "list" {
            return None;
        }
        let element = ffi_field_kind(element, inner, classes)?;
        return Some(CFieldKind::Array(Box::new(element), *length));
    }
    if let Some((element, length)) = ty.as_fixed_array() {
        return Some(CFieldKind::Array(
            Box::new(ffi_field_kind(element, &[], classes)?),
            length,
        ));
    }
    match ffi_scalar(ty) {
        Some(scalar) => Some(CFieldKind::Scalar(scalar)),
        None => Some(CFieldKind::Struct(ffi_struct_layout(ty, classes)?)),
    }
}

/// The C layout of the elements a `ptr[Name]` parameter points to, when
/// `ty` is the `list[Name]` the parser wrote for it and `Name` is an
/// `extern "C" class`.
pub(crate) fn ffi_struct_elements_layout(
    ty: &Type,
    classes: &BTreeMap<String, ClassInfo>,
) -> Option<crate::c_layout::CStruct> {
    match ty {
        Type::Named(name, args) if name == "list" && args.len() == 1 => {
            ffi_struct_layout(&args[0], classes)
        }
        _ => None,
    }
}

/// Checks that every field of the `extern "C" class` `class` has a type C
/// can lay out: a fixed-width scalar or another `extern "C" class`, and that
/// the total byte size and leaf count stay within Aura's C layout bounds.
pub(crate) fn validate_ffi_struct_fields(
    class: &ClassInfo,
    classes: &BTreeMap<String, ClassInfo>,
) -> Result<()> {
    // The class of a union holds bytes. Its members are the fields of
    // another class, which is checked as itself.
    if class.decl.c_union.is_some() {
        return Ok(());
    }
    let (what, part, owner) = match crate::ast::c_union_of_members_class(&class.decl.name) {
        Some(union) => ("union", "member", union),
        None => ("class", "field", class.decl.name.as_str()),
    };
    for field in &class.decl.fields {
        let info = &class.fields[&field.name];
        // An array field holds scalars or classes, under any number of
        // `list` layers the parser wrote for `array[T, N]`.
        let mut element = &info.ty;
        for _ in class.decl.c_arrays.get(&field.name).into_iter().flatten() {
            if let Type::Named(_, args) = element {
                element = args.first().unwrap_or(element);
            }
        }
        while let Some((inner, _)) = element.as_fixed_array() {
            element = inner;
        }
        if ffi_scalar_type(element) || ffi_struct(element, classes).is_some() {
            continue;
        }
        let found = match class.decl.c_arrays.get(&field.name) {
            Some(_) => format!("is an array of `{element}`"),
            None => format!("has type `{}`", info.ty),
        };
        return Err(Diagnostic::coded_at(
            "AU2002",
            field.span,
            format!(
                "{part} `{}` of `extern \"C\"` {what} `{owner}` {found}, which has no C layout",
                field.name
            ),
        )
        .with_help(
            "a C struct or union holds fixed-width scalars, `extern \"C\"` classes and unions, and `array[T, N]` fields of those; keep a pointer to anything else in a `uint64` or an opaque handle",
        ));
    }
    if let Err(reason) = checked_ffi_class_metrics(class, classes, &mut BTreeSet::new()) {
        return Err(Diagnostic::coded_at(
            "AU2002",
            class.decl.span,
            format!("`extern \"C\"` {what} `{owner}` {reason}"),
        )
        .with_help(format!(
            "a C struct or union layout may use at most {} bytes and {} scalar elements",
            aura_runtime::c_layout::MAX_C_STRUCT_BYTES,
            aura_runtime::c_layout::MAX_C_STRUCT_LEAVES
        )));
    }
    Ok(())
}

/// Computes `(size, align, leaf_count)` for an `extern "C"` class or union
/// using checked arithmetic and cycle detection.
fn checked_ffi_class_metrics(
    class: &ClassInfo,
    classes: &BTreeMap<String, ClassInfo>,
    visiting: &mut BTreeSet<(String, String)>,
) -> std::result::Result<(usize, usize, usize), String> {
    use aura_runtime::c_layout::{MAX_C_STRUCT_BYTES, MAX_C_STRUCT_LEAVES};

    let (holder, is_union) = match &class.decl.c_union {
        Some(members) => {
            let Some(holder) = classes.values().find(|other| {
                other.decl.name == *members && other.module_name == class.module_name
            }) else {
                return Err("references missing union members".to_string());
            };
            (holder, true)
        }
        None => (
            class,
            crate::ast::c_union_of_members_class(&class.decl.name).is_some(),
        ),
    };
    let key = (holder.module_name.clone(), holder.decl.name.clone());
    if !visiting.insert(key.clone()) {
        return Err("has a recursive C layout".to_string());
    }

    let mut end = 0usize;
    let mut align = 1usize;
    let mut leaves = 0usize;

    let result = (|| -> std::result::Result<(usize, usize, usize), String> {
        for field in &holder.decl.fields {
            let info = &holder.fields[&field.name];
            let lengths = holder
                .decl
                .c_arrays
                .get(&field.name)
                .map_or(&[][..], Vec::as_slice);
            let mut element = &info.ty;
            for _ in lengths {
                if let Type::Named(_, args) = element {
                    element = args.first().unwrap_or(element);
                }
            }
            // An inline `fixed[T, N]` field holds its elements in place.
            let mut lengths = lengths.to_vec();
            while let Some((inner, length)) = element.as_fixed_array() {
                lengths.push(length);
                element = inner;
            }
            let (mut field_size, field_align, mut field_leaves) =
                if let Some(scalar) = ffi_scalar(element) {
                    (scalar.size(), scalar.size(), 1usize)
                } else if let Some(inner) = ffi_struct(element, classes) {
                    checked_ffi_class_metrics(inner, classes, visiting)?
                } else {
                    return Err(format!("field `{}` has no C layout", field.name));
                };
            for &length in &lengths {
                field_size = field_size
                    .checked_mul(length)
                    .filter(|size| *size <= MAX_C_STRUCT_BYTES)
                    .ok_or_else(|| {
                        format!("exceeds the maximum C layout size of {MAX_C_STRUCT_BYTES} bytes")
                    })?;
                field_leaves = field_leaves
                    .checked_mul(length)
                    .filter(|count| *count <= MAX_C_STRUCT_LEAVES)
                    .ok_or_else(|| {
                        format!(
                            "exceeds the maximum C layout scalar count of {MAX_C_STRUCT_LEAVES}"
                        )
                    })?;
            }
            align = align.max(field_align);
            leaves = leaves
                .checked_add(field_leaves)
                .filter(|count| *count <= MAX_C_STRUCT_LEAVES)
                .ok_or_else(|| {
                    format!("exceeds the maximum C layout scalar count of {MAX_C_STRUCT_LEAVES}")
                })?;
            let offset = if is_union {
                0
            } else {
                end.checked_next_multiple_of(field_align).ok_or_else(|| {
                    format!("exceeds the maximum C layout size of {MAX_C_STRUCT_BYTES} bytes")
                })?
            };
            let field_end = offset
                .checked_add(field_size)
                .filter(|size| *size <= MAX_C_STRUCT_BYTES)
                .ok_or_else(|| {
                    format!("exceeds the maximum C layout size of {MAX_C_STRUCT_BYTES} bytes")
                })?;
            end = end.max(field_end);
        }
        // An `align(N)` record is at least that aligned.
        align = align.max(holder.decl.layout_controls.alignment.unwrap_or(1));
        let total_size = end
            .checked_next_multiple_of(align)
            .filter(|size| {
                *size <= MAX_C_STRUCT_BYTES
                    && size
                        .checked_next_multiple_of(8)
                        .is_some_and(|slot| i32::try_from(slot).is_ok())
            })
            .ok_or_else(|| {
                format!("exceeds the maximum C layout size of {MAX_C_STRUCT_BYTES} bytes")
            })?;
        Ok((total_size, align, leaves))
    })();

    visiting.remove(&key);
    result
}

/// The C symbol of the `drop` function an opaque class declares. The
/// function is an extern function of the same module that takes the
/// handle as its one `own` parameter and returns a scalar or nothing.
pub(crate) fn ffi_drop_symbol(
    class: &crate::ast::ExternOpaqueClassDecl,
    items: &[Item],
) -> Result<Option<String>> {
    let Some((name, span)) = &class.drop else {
        return Ok(None);
    };
    let function = items.iter().find_map(|item| match item {
        Item::ExternFunction(function) if function.name == *name => Some(function),
        _ => None,
    });
    let Some(function) = function else {
        return Err(Diagnostic::coded_at(
            "AU2005",
            *span,
            format!(
                "`drop` of opaque class `{}` names `{name}`, which is not an `extern \"C\"` function of this module",
                class.name
            ),
        ));
    };
    if function.blocking {
        return Err(Diagnostic::coded_at(
            "AU4100",
            *span,
            "an automatic `drop` function cannot be blocking",
        )
        .with_help("remove `blocking` or release the handle explicitly"));
    }
    let takes_the_handle = matches!(
        function.params.as_slice(),
        [param] if param.mode == ParamMode::Own
            && matches!(&param.ty.kind, crate::ast::TypeRefKind::Named { name, args } if *name == class.name && args.is_empty())
    );
    if let crate::ast::TypeRefKind::Named { name: ret, args } = &function.return_type.kind {
        if args.is_empty() && matches!(ret.as_str(), "float32" | "float64") {
            return Err(Diagnostic::coded_at(
                "AU2005",
                *span,
                format!(
                    "`drop` function `{name}` of opaque class `{}` cannot return a floating-point type `{ret}`; it must return an integer scalar, `bool`, or `None`",
                    class.name
                ),
            ));
        }
    }
    let result_is_plain = matches!(
        &function.return_type.kind,
        crate::ast::TypeRefKind::Named { name, args }
            if args.is_empty() && (name == "None" || ffi_scalar_type(&Type::named(name)))
    );
    if !takes_the_handle || !result_is_plain || function.c_string_result {
        return Err(Diagnostic::coded_at(
            "AU2005",
            *span,
            format!(
                "`drop` function `{name}` of opaque class `{0}` must take one `own {0}` parameter and return a scalar or nothing",
                class.name
            ),
        ));
    }
    if !function.contracts.is_empty() {
        return Err(Diagnostic::coded_at(
            "AU2005",
            *span,
            format!(
                "`drop` function `{name}` of opaque class `{}` cannot declare `requires` or `ensures` contracts",
                class.name
            ),
        ));
    }
    Ok(Some(function.link_name().to_string()))
}

/// The `drop` symbols of the opaque handle types that `types` name, bare
/// or as the handle of a `Handle | None`.
pub(crate) fn ffi_handle_drops<'a>(
    types: impl Iterator<Item = &'a Type>,
    handles: &BTreeMap<String, OpaqueHandleInfo>,
) -> BTreeMap<String, String> {
    let mut drops = BTreeMap::new();
    for ty in types {
        let members = match ty {
            Type::Union(union) => union.members.as_slice(),
            other => std::slice::from_ref(other),
        };
        for member in members {
            let Type::Named(name, _) = member else {
                continue;
            };
            if let Some(symbol) = handles
                .get(name)
                .and_then(|handle| handle.drop_symbol.as_ref())
            {
                drops.insert(name.clone(), symbol.clone());
            }
        }
    }
    drops
}

/// Checks a callback parameter of an extern function: a function type
/// whose parameters are scalars, by value or through a `mut` pointer, and
/// whose result is a scalar or nothing.
fn validate_ffi_callback(
    param_name: &str,
    mode: ParamMode,
    ty: &Type,
    span: crate::diag::Span,
) -> Result<()> {
    let help = "a callback takes fixed-width scalars, `mut` scalars for pointers to one, and `cstr` for C text, and returns a scalar or `None`";
    if mode != ParamMode::Default {
        return Err(Diagnostic::coded_at(
            "AU3004",
            span,
            format!("callback parameter `{param_name}` cannot be `own` or `mut`"),
        ));
    }
    let Type::Function {
        params,
        return_type,
    } = ty
    else {
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            format!("callback parameter `{param_name}` must be a plain `def(...) -> T` type"),
        )
        .with_help(help));
    };
    for (index, param) in params.iter().enumerate() {
        // The parser wrote `str` for a `cstr` parameter, and refused a
        // `str` written there.
        let text =
            param.ty == Type::named("str") && param.passing != crate::ast::ReceiverKind::BorrowMut;
        if !text && !ffi_scalar_type(&param.ty) {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "parameter {} of callback `{param_name}` cannot cross the C boundary as `{}`",
                    index + 1,
                    param.ty
                ),
            )
            .with_help(help));
        }
    }
    if **return_type != Type::Unit && !ffi_scalar_type(return_type) {
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            format!("callback `{param_name}` cannot return `{return_type}` across the C boundary"),
        )
        .with_help(help));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_ffi_parameter(
    param_name: &str,
    mode: ParamMode,
    ty: &Type,
    c_string: bool,
    pointer: bool,
    span: crate::diag::Span,
    opaque_handles: &BTreeMap<String, OpaqueHandleInfo>,
    classes: &BTreeMap<String, ClassInfo>,
) -> Result<()> {
    // An `Array[T]` crosses as a pointer to its first element, as a
    // `ptr[T]` list does (ADR-0091). A mask has no C layout to promise.
    let array = matches!(ty, Type::Named(name, _) if name == "Array");
    if array
        && !matches!(ty, Type::Named(_, elements) if elements.iter().all(|element| {
            matches!(element, Type::Named(dtype, _) if matches!(dtype.as_str(), "int32" | "int64" | "float32" | "float64"))
        }))
    {
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            format!(
                "Array parameter `{param_name}` must hold `int32`, `int64`, `float32`, or `float64` elements, found `{ty}`"
            ),
        )
        .with_help("convert a mask with `as Array[int32]` before the call"));
    }
    let pointer = pointer || array;
    // The parser writes `ptr[T]` as `list[T]`, so the type has one argument.
    if let (true, Type::Named(_, elements)) = (pointer, ty) {
        // A `ptr[Name]` passes a list of `extern "C"` classes as a C array.
        let structs = !array
            && elements
                .iter()
                .all(|element| ffi_struct(element, classes).is_some());
        if !structs
            && !elements
                .iter()
                .all(|ty| ffi_scalar_type(ty) || raw_pointers::requires_pointer_argument(ty))
        {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "pointer parameter `{param_name}` must point to a fixed-width scalar type or an `extern \"C\"` class"
                ),
            )
            .with_help(
                "write `ptr[float64]`, `ptr[int32]`, or `ptr[Name]` for an `extern \"C\"` class `Name`; the argument is a list of that type",
            ));
        }
        if mode == ParamMode::Own {
            return Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("pointer parameter `{param_name}` cannot be `own`"),
            )
            .with_help(
                "write `ptr[T]` for a pointer the C function reads through, or `mut ptr[T]` for one it also writes through",
            ));
        }
        return Ok(());
    }

    if ffi_scalar_type(ty) {
        if mode == ParamMode::Own {
            return Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("fixed-width scalar parameter `{param_name}` cannot be `own`"),
            )
            .with_help(
                "write the bare type to pass the value, or `mut` to pass a pointer the C function reads and writes",
            ));
        }
        return Ok(());
    }

    if c_string {
        if !ffi_c_string_type(ty) {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "parameter `{param_name}` must be exactly `cstr` or `cstr | None` to pass C text"
                ),
            ));
        }
        if mode != ParamMode::Default {
            return Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("cstr parameter `{param_name}` must use the bare capability"),
            )
            .with_help(
                "a `cstr` argument is copied with its terminator for the call; use `mut list[uint8]` for a buffer the C function fills",
            ));
        }
        return Ok(());
    }

    if *ty == Type::named("str") {
        return match mode {
            ParamMode::Default => Ok(()),
            ParamMode::Own => Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("str view parameter `{param_name}` must use the bare capability"),
            )
            .with_help(
                "use bare `str`; it passes a temporary const UTF-8 pointer and byte length for the duration of the call",
            )),
            ParamMode::BorrowMut => Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("mutable str views are reserved for parameter `{param_name}`"),
            )
            .with_help(
                "use `mut list[uint8]` for fixed-length writable bytes, or bare `str` for a const UTF-8 view",
            )),
        };
    }

    if matches!(ty, Type::Named(name, args) if name == "list" && args == &[Type::named("uint8")]) {
        return match mode {
            ParamMode::Default | ParamMode::BorrowMut => Ok(()),
            ParamMode::Own => Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("owned byte views are reserved for parameter `{param_name}`"),
            )
            .with_help(
                "use bare `list[uint8]` for a const view or `mut list[uint8]` for fixed-length copy-in/out",
            )),
        };
    }

    if matches!(ty, Type::Named(name, args) if name == "list" && args.len() == 1) {
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            format!(
                "only `list[uint8]` is supported as an FFI byte view; parameter `{param_name}` has `{ty}`"
            ),
        )
        .with_help(
            "a `ptr[T]` parameter passes a list of scalars as a pointer to its first element, with no length",
        ));
    }

    if ffi_opaque_handle(ty, opaque_handles) {
        return match mode {
            ParamMode::Default | ParamMode::Own => Ok(()),
            ParamMode::BorrowMut => Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("mutable opaque-handle parameters are reserved for `{param_name}`"),
            )
            .with_help(
                "use a bare handle to share it for the call, or `own Handle` when the C function consumes it",
            )),
        };
    }

    if ffi_struct(ty, classes).is_some() {
        return match mode {
            ParamMode::Default | ParamMode::BorrowMut => Ok(()),
            ParamMode::Own => Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("C struct parameter `{param_name}` cannot be `own`"),
            )
            .with_help(
                "write the bare class to pass the struct by value, or `mut` to pass a pointer to it",
            )),
        };
    }

    if ffi_nullable_handle_member(ty, opaque_handles).is_some() {
        return match mode {
            ParamMode::Default | ParamMode::BorrowMut => Ok(()),
            ParamMode::Own => Err(Diagnostic::coded_at(
                "AU3004",
                span,
                format!("nullable handle parameter `{param_name}` cannot be `own`"),
            )
            .with_help(
                "write the bare union to pass a pointer that may be null, or `mut` to pass a pointer the C function stores a handle through",
            )),
        };
    }

    if let Type::Union(_) = ty {
        return Err(Diagnostic::coded_at(
            "AU2010",
            span,
            format!(
                "union parameter `{param_name}` cannot cross the C boundary; only `Handle | None` and `cstr | None` are marshalled"
            ),
        )
        .with_help("pass a declared opaque handle, or test the union in Aura and call the extern function with its member"));
    }

    Err(Diagnostic::coded_at(
        "AU2002",
        span,
        format!("FFI v0 does not support parameter type `{ty}`"),
    )
    .with_help(
        "use a fixed-width scalar, bare str, cstr, bare or mut list[uint8], an `extern \"C\"` class, or a declared opaque handle",
    ))
}

/// Whether `ty` is what a `cstr` or `cstr | None` annotation lowers to:
/// `str`, or exactly `str | None`.
fn ffi_c_string_type(ty: &Type) -> bool {
    let text = Type::named("str");
    match ty {
        Type::Union(union) => {
            union.members.len() == 2
                && union.members.contains(&Type::Unit)
                && union.members.contains(&text)
        }
        other => *other == text,
    }
}

/// The one union an extern result may declare (ADR-0052 A10, Q10 A):
/// exactly a declared opaque handle plus `None`, marshalled as one C pointer
/// whose null value constructs `None`.
pub(crate) fn ffi_nullable_handle_member(
    ty: &Type,
    opaque_handles: &BTreeMap<String, OpaqueHandleInfo>,
) -> Option<Type> {
    let Type::Union(union) = ty else {
        return None;
    };
    if union.members.len() != 2 || !union.members.contains(&Type::Unit) {
        return None;
    }
    union
        .members
        .iter()
        .find(|member| **member != Type::Unit)
        .filter(|member| ffi_opaque_handle(member, opaque_handles))
        .cloned()
}

fn validate_ffi_return(
    ty: &Type,
    c_string: bool,
    span: crate::diag::Span,
    opaque_handles: &BTreeMap<String, OpaqueHandleInfo>,
    classes: &BTreeMap<String, ClassInfo>,
) -> Result<()> {
    if c_string {
        if ffi_c_string_type(ty) {
            return Ok(());
        }
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            "a C text result must be exactly `cstr` or `cstr | None`",
        ));
    }
    if ty.as_raw_pointer().is_some() {
        return Ok(());
    }
    if *ty == Type::Unit
        || ffi_scalar_type(ty)
        || ffi_opaque_handle(ty, opaque_handles)
        || ffi_struct(ty, classes).is_some()
    {
        return Ok(());
    }
    if let Type::Union(_) = ty {
        if ffi_nullable_handle_member(ty, opaque_handles).is_some() {
            return Ok(());
        }
        return Err(Diagnostic::coded_at(
            "AU2010",
            span,
            format!(
                "FFI v0 admits only `Handle | None` as a nullable result; `{ty}` cannot cross the C boundary"
            ),
        )
        .with_help(
            "return exactly one declared opaque handle or `None`; scalars, strings, byte views, and several handle alternatives need an explicit C adapter",
        ));
    }
    if *ty == Type::named("str") {
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            "an extern function cannot return a str view because no foreign lifetime or allocator contract exists",
        )
        .with_help("return `cstr` to copy NUL-terminated text that the C side keeps"));
    }
    if matches!(ty, Type::Named(name, args) if name == "list" && args == &[Type::named("uint8")]) {
        return Err(Diagnostic::coded_at(
            "AU2002",
            span,
            "FFI v0 cannot return a list[uint8] view because no foreign lifetime or allocator contract exists",
        ));
    }
    Err(Diagnostic::coded_at(
        "AU2002",
        span,
        format!("FFI v0 does not support return type `{ty}`"),
    )
    .with_help(
        "return None, a fixed-width scalar, an `extern \"C\"` class, or a declared opaque handle",
    ))
}

pub(crate) fn expr_references_name(expr: &Expr, name: &str) -> bool {
    default_argument_references_param(expr, &[name.to_string()]).is_some()
}

/// Element access through a `Span[T]` view checks as access to an element
/// of the base `list[T]`; the range offset is applied at run time.
fn span_as_list_type(ty: Type) -> Type {
    match ty {
        Type::Named(name, mut args) if name == "Span" && args.len() == 1 => {
            Type::Named("list".to_string(), vec![args.remove(0)])
        }
        other => other,
    }
}

/// A span has no text form of its own; rendering one names the copy.
/// Whether `ty` is a memory-mapped file, whose bytes a slice view lends as
/// a `Span[uint8]` (ADR-0240).
pub(crate) fn mapped_file_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if args.is_empty() && matches!(name.as_str(), "fs.Mmap" | "fs.MmapMut"))
}

/// The value and spec of an f-string part with a run-time format
/// specification, `{value:>{width}}`, which the parser writes as
/// `%format(value, f">{width}")`.
pub(crate) fn dynamic_format_parts(expr: &Expr) -> Option<(&Expr, &Expr)> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    match (&callee.kind, args.as_slice()) {
        (ExprKind::Name(name), [value, spec])
            if name == crate::call::DYNAMIC_FORMAT_BUILTIN
                && value.name.is_none()
                && spec.name.is_none() =>
        {
            Some((&value.value, &spec.value))
        }
        _ => None,
    }
}

fn reject_rendered_span(ty: &Type, span: crate::diag::Span) -> Result<()> {
    if types::span_element_type(ty).is_none() {
        return Ok(());
    }
    Err(Diagnostic::coded_at(
        "AU2002",
        span,
        format!("a `{ty}` view cannot be rendered as text"),
    )
    .with_help("render an owned copy with `span.to_list()`"))
}

fn grouped_expr(expr: &Expr) -> &Expr {
    match &expr.kind {
        ExprKind::Group(inner) => grouped_expr(inner),
        _ => expr,
    }
}

fn grouped_specialized_expr(expr: &Expr) -> &Expr {
    match &expr.kind {
        ExprKind::Group(inner) | ExprKind::Specialize { expr: inner, .. } => {
            grouped_specialized_expr(inner)
        }
        _ => expr,
    }
}

fn grouped_name(expr: &Expr) -> Option<&str> {
    match &grouped_expr(expr).kind {
        ExprKind::Name(name) => Some(name),
        _ => None,
    }
}

/// Whether a loop body can leave through `break` (nested loops own their
/// own breaks), which means the loop condition's false edge is not the only
/// way past the loop.
fn block_contains_break(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Break(_) => true,
        Stmt::If(if_stmt) => {
            if_stmt
                .branches
                .iter()
                .any(|branch| block_contains_break(&branch.body))
                || if_stmt
                    .else_body
                    .as_ref()
                    .is_some_and(|body| block_contains_break(body))
        }
        Stmt::Match(match_stmt) => match_stmt
            .arms
            .iter()
            .any(|arm| block_contains_break(&arm.body)),
        Stmt::With(with_stmt) => block_contains_break(&with_stmt.body),
        _ => false,
    })
}

/// Whether every path through `stmt` returns or leaves the enclosing loop.
/// The arms of a checked `match` cover every value.
pub(crate) fn stmt_always_leaves(stmt: &Stmt) -> bool {
    let block_leaves = |body: &[Stmt]| body.iter().any(stmt_always_leaves);
    match stmt {
        Stmt::Return(_) | Stmt::Break(_) | Stmt::Continue(_) => true,
        Stmt::If(if_stmt) => {
            if_stmt.else_body.as_deref().is_some_and(block_leaves)
                && if_stmt
                    .branches
                    .iter()
                    .all(|branch| block_leaves(&branch.body))
        }
        Stmt::Match(match_stmt) => match_stmt.arms.iter().all(|arm| block_leaves(&arm.body)),
        Stmt::With(with_stmt) => block_leaves(&with_stmt.body),
        _ => false,
    }
}

/// True when a loop's contract clauses read `name`.
pub(crate) fn clauses_reference_name(clauses: &[crate::ast::ContractClause], name: &str) -> bool {
    clauses
        .iter()
        .any(|clause| expr_references_name(&clause.condition, name))
}

fn block_references_name(body: &[Stmt], name: &str) -> bool {
    body.iter().any(|stmt| stmt_references_name(stmt, name))
}

pub(crate) fn stmt_references_name(stmt: &Stmt, name: &str) -> bool {
    let target_references = |target: &crate::ast::AssignTarget| match target {
        crate::ast::AssignTarget::Name(target) => target == name,
        crate::ast::AssignTarget::Member { object, .. } => expr_references_name(object, name),
        crate::ast::AssignTarget::Index { object, index } => {
            expr_references_name(object, name) || expr_references_name(index, name)
        }
    };
    match stmt {
        Stmt::Assign(assign) => {
            target_references(&assign.target) || expr_references_name(&assign.value, name)
        }
        Stmt::View(view) => expr_references_name(&view.source, name),
        Stmt::Destructure(destructure) => expr_references_name(&destructure.value, name),
        Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => false,
        Stmt::Assert(assertion) => {
            expr_references_name(&assertion.condition, name)
                || assertion
                    .message
                    .as_ref()
                    .is_some_and(|message| expr_references_name(message, name))
        }
        Stmt::Return(return_stmt) => return_stmt
            .value
            .as_ref()
            .is_some_and(|value| expr_references_name(value, name)),
        Stmt::If(if_stmt) => {
            if_stmt.branches.iter().any(|branch| {
                expr_references_name(&branch.condition, name)
                    || block_references_name(&branch.body, name)
            }) || if_stmt
                .else_body
                .as_ref()
                .is_some_and(|body| block_references_name(body, name))
        }
        Stmt::Match(match_stmt) => {
            expr_references_name(&match_stmt.scrutinee, name)
                || match_stmt.arms.iter().any(|arm| {
                    arm.guard
                        .as_ref()
                        .is_some_and(|guard| expr_references_name(guard, name))
                        || block_references_name(&arm.body, name)
                })
        }
        Stmt::For(for_stmt) => {
            expr_references_name(&for_stmt.iterable, name)
                || clauses_reference_name(&for_stmt.contracts, name)
                || block_references_name(&for_stmt.body, name)
        }
        Stmt::With(with_stmt) => {
            expr_references_name(&with_stmt.value, name)
                || block_references_name(&with_stmt.body, name)
        }
        Stmt::While(while_stmt) => {
            expr_references_name(&while_stmt.condition, name)
                || clauses_reference_name(&while_stmt.contracts, name)
                || block_references_name(&while_stmt.body, name)
        }
        Stmt::Expr(expr_stmt) => expr_references_name(&expr_stmt.expr, name),
    }
}

pub(crate) fn statement_span(stmt: &Stmt) -> crate::diag::Span {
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

fn collect_binding_target_names(target: &crate::ast::BindingTarget, names: &mut BTreeSet<String>) {
    match target {
        // A `*_` rest target inserts `_`, which never names a local.
        crate::ast::BindingTarget::Name { name, .. }
        | crate::ast::BindingTarget::Rest { name, .. } => {
            names.insert(name.clone());
        }
        crate::ast::BindingTarget::Tuple { elements, .. } => {
            for element in elements {
                collect_binding_target_names(element, names);
            }
        }
    }
}

fn recursive_field_message(class_name: &str, field_name: &str, field_type: &TypeRef) -> String {
    if matches!(&field_type.kind, crate::ast::TypeRefKind::Tuple(_)) {
        return format!(
            "recursive field `{field_name}` on class `{class_name}` contains tuple storage; tuple types cannot be `indirect`, so move the recursive link into an `indirect` named field"
        );
    }
    format!("recursive field `{field_name}` on class `{class_name}` requires `indirect`")
}

/// The element, key, or substring type an `in` container compares against.
pub(crate) fn membership_needle_type(container_ty: &Type) -> Option<Type> {
    match container_ty {
        Type::Named(name, args)
            if (name == "list" || name == "set" || name == "Span") && args.len() == 1 =>
        {
            Some(args[0].clone())
        }
        Type::Named(name, args) if name == "dict" && args.len() == 2 => Some(args[0].clone()),
        Type::Named(name, args) if name == "str" && args.is_empty() => Some(Type::named("str")),
        _ => None,
    }
}

/// The builtin member that `in` delegates to for a supported container.
pub(crate) fn membership_member_name(container_ty: &Type) -> Option<&'static str> {
    match container_ty {
        Type::Named(name, args) if name == "dict" && args.len() == 2 => Some("contains_key"),
        Type::Named(name, args) if (name == "list" || name == "set") && args.len() == 1 => {
            Some("contains")
        }
        Type::Named(name, args) if name == "str" && args.is_empty() => Some("contains"),
        _ => None,
    }
}

/// The source spelling of a binary operator for diagnostics.
pub(crate) fn binary_operator_symbol(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::And => "and",
        BinaryOp::Or => "or",
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::FloorDiv => "//",
        BinaryOp::Mod => "%",
        BinaryOp::Pow => "**",
        BinaryOp::BitAnd => "&",
        BinaryOp::BitOr => "|",
        BinaryOp::BitXor => "^",
        BinaryOp::Shl => "<<",
        BinaryOp::Shr => ">>",
        BinaryOp::Eq => "==",
        BinaryOp::NotEq => "!=",
        BinaryOp::Less => "<",
        BinaryOp::LessEq => "<=",
        BinaryOp::Greater => ">",
        BinaryOp::GreaterEq => ">=",
    }
}

fn unsupported_array_operator_name(op: BinaryOp) -> &'static str {
    const NAMES: &[(BinaryOp, &str)] = &[
        (BinaryOp::FloorDiv, "//"),
        (BinaryOp::Mod, "%"),
        (BinaryOp::Less, "<"),
        (BinaryOp::LessEq, "<="),
        (BinaryOp::Greater, ">"),
        (BinaryOp::GreaterEq, ">="),
    ];
    NAMES
        .iter()
        .find_map(|(candidate, name)| (*candidate == op).then_some(*name))
        .unwrap_or("logical operator")
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum LiteralPatternKey {
    Int(IntegerValue),
    Float(u64),
    Bool(bool),
    String(String),
}

fn render_literal_pattern_key(key: &LiteralPatternKey) -> String {
    match key {
        LiteralPatternKey::Int(value) => value.to_string(),
        LiteralPatternKey::Float(bits) => f64::from_bits(*bits).to_string(),
        LiteralPatternKey::Bool(value) => value.to_string(),
        LiteralPatternKey::String(value) => format!("{:?}", value),
    }
}

/// `AU2041` for a named rest element that covers no positions: Aura has no
/// empty tuple, so `*name` must bind at least one position.
pub(crate) fn rest_covers_no_positions(span: crate::diag::Span, name: &str) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2041",
        span,
        format!(
            "rest `*{name}` covers no positions; Aura has no empty tuple, so use `*_` or remove it"
        ),
    )
}

fn pattern_contains_variant_shape(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Type(_) => true,
        Pattern::Or(pattern) => pattern
            .alternatives
            .iter()
            .any(pattern_contains_variant_shape),
        Pattern::Tuple(pattern) => pattern.elements.iter().any(pattern_contains_variant_shape),
        Pattern::Sequence(pattern) => pattern.elements.iter().any(pattern_contains_variant_shape),
        Pattern::Variant(_) => true,
        Pattern::Class(_)
        | Pattern::Rest(_)
        | Pattern::Binding(_)
        | Pattern::Literal(_)
        | Pattern::Wildcard(_) => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalFunctionBinding {
    Declaration,
    RecursiveCall,
}

#[derive(Clone)]
struct LocalBinding {
    ty: Type,
    assignable: bool,
    mutable_place: bool,
    managed_resource: bool,
    passing: ReceiverKind,
    borrow_origin: Option<String>,
    borrowed_at: Option<crate::diag::Span>,
    /// The source place selected by a shared or mutable match. Pattern
    /// bindings and their scoped shared aliases retain this provenance so a
    /// later overlapping source change makes a subsequent use stale.
    match_borrow_place: Option<PlacePath>,
    stale_match_borrow_place: Option<PlacePath>,
    /// Set on a payload bound by a bare (shared) `match` over a named place.
    /// ADR-0022 Q2 requires moving such a payload out to name `match own` as
    /// the replacement instead of the generic borrowed-move wording.
    shared_match_scrutinee: Option<String>,
    moved: bool,
    moved_at: Option<crate::diag::Span>,
    moved_fields: BTreeMap<ProjectionPath, crate::diag::Span>,
    frozen_places: BTreeMap<PlacePath, crate::diag::Span>,
    /// Whole-arm logical shared access for a bare match on a copy scrutinee.
    /// Copy payload bindings are values, but ADR-0022 still keeps the selected
    /// scrutinee shared until its arm completes.
    shared_match_places: BTreeMap<PlacePath, crate::diag::Span>,
    /// True for a value stored in a lambda environment. Phase 6.3 has no
    /// mutable-call closure category, so mutable access to these places is
    /// rejected even when the outer binding was declared `mut`.
    captured: bool,
    local_function: Option<LocalFunctionBinding>,
    /// Present only for an explicit ADR-0038 view binding. Match and loop
    /// borrows continue to use the older provenance fields without becoming
    /// first-class views.
    view: Option<ViewBinding>,
    closure_loans: Vec<ViewBinding>,
    /// Refinement facts established by `is None` tests (ADR-0052 A3/A4),
    /// keyed by the projection path relative to this binding's root. The
    /// empty path refines the whole binding. A fact lists the members the
    /// place may still hold on the current path.
    narrowed: BTreeMap<ProjectionPath, NarrowedFact>,
    /// Facts invalidated by a later mutation, retained so a stale member use
    /// reports AU2014 with the test and invalidation spans.
    stale_narrowing: BTreeMap<ProjectionPath, StaleNarrowing>,
}

impl LocalBinding {
    /// Whether this is the module's own constant or state `name`, which
    /// every function of the module can name.
    fn is_module_binding(&self, name: &str) -> bool {
        self.borrow_origin.as_deref().is_some_and(|origin| {
            ["constant", "state"]
                .iter()
                .any(|kind| origin == format!("module {kind} `{name}`"))
        })
    }

    fn local_function(ty: Type) -> Self {
        Self {
            ty,
            assignable: false,
            mutable_place: false,
            managed_resource: false,
            passing: ReceiverKind::Value,
            borrow_origin: None,
            borrowed_at: None,
            match_borrow_place: None,
            stale_match_borrow_place: None,
            shared_match_scrutinee: None,
            moved: false,
            moved_at: None,
            moved_fields: BTreeMap::new(),
            frozen_places: BTreeMap::new(),
            shared_match_places: BTreeMap::new(),
            captured: false,
            local_function: Some(LocalFunctionBinding::RecursiveCall),
            view: None,
            closure_loans: Vec::new(),
            narrowed: BTreeMap::new(),
            stale_narrowing: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct NarrowedFact {
    members: Vec<Type>,
    tested_at: crate::diag::Span,
}

impl NarrowedFact {
    /// Whether a place that `later` describes is still described by this
    /// fact: it holds none of the members this fact ruled out.
    fn still_holds_in(&self, later: &Self) -> bool {
        later
            .members
            .iter()
            .all(|member| self.members.contains(member))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct StaleNarrowing {
    tested_at: crate::diag::Span,
    invalidated_at: crate::diag::Span,
    operation: &'static str,
}

/// One refinement produced by a condition: the place, the members it may
/// still hold when the condition takes the associated branch, and the test.
type NarrowingFacts = Vec<(PlacePath, Vec<Type>, crate::diag::Span)>;

#[derive(Clone)]
struct ExprResultEntry {
    locals: HashMap<String, LocalBinding>,
    expected: Option<Type>,
}

/// A compiler-known `for` iterable form.
#[derive(Clone, Copy, Eq, PartialEq)]
enum LoopFormKind {
    Enumerate,
    Zip,
}

impl LoopFormKind {
    fn name(self) -> &'static str {
        match self {
            Self::Enumerate => "enumerate",
            Self::Zip => "zip",
        }
    }

    fn arity(self) -> usize {
        match self {
            Self::Enumerate => 1,
            Self::Zip => 2,
        }
    }
}

struct LoopForm<'a> {
    kind: LoopFormKind,
    name: &'static str,
    #[allow(dead_code)]
    span: crate::diag::Span,
    iterables: Vec<&'a Expr>,
    /// `enumerate(xs, start)` or `enumerate(xs, start=n)`: the first index.
    start: Option<&'a Expr>,
}

/// The element type an index-addressable collection yields in a lockstep loop.
pub(crate) fn lockstep_element_type(iterable_ty: &Type) -> Option<Type> {
    match iterable_ty {
        Type::Named(name, args)
            if (name == "list" || name == "set" || name == "Span") && args.len() == 1 =>
        {
            Some(args[0].clone())
        }
        _ => None,
    }
}

/// One named field read out of a surrounding expression's result.
#[derive(Clone, Copy)]
struct ProjectedField<'a> {
    name: &'a str,
    span: crate::diag::Span,
}

/// The parts of an expression-form `match` that its typing needs.
#[derive(Clone, Copy)]
struct MatchExprParts<'a> {
    scrutinee: &'a Expr,
    borrow_mode: ReceiverKind,
    arms: &'a [MatchExprArm],
    span: crate::diag::Span,
}

/// How the surrounding expression uses a branching expression's result.
#[derive(Clone, Copy)]
enum BranchResultUse<'a> {
    /// The result is produced without transferring ownership at this point.
    Inspected,
    /// The result itself is consumed by the surrounding expression.
    Consumed,
    /// One field of the result is consumed by the surrounding expression.
    ProjectedField(ProjectedField<'a>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ResolvedUnaryOperatorAccess {
    return_type: Type,
    receiver_passing: ReceiverKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ResolvedBinaryOperatorAccess {
    return_type: Type,
    receiver_passing: ReceiverKind,
    rhs_passing: ReceiverKind,
}

/// A function with a `decreases` measure, and for each of its parameters
/// in order, the name the measure reads it by, if it reads it.
type RecursionMeasure = (String, Vec<Option<String>>);

#[derive(Clone)]
struct FunctionChecker<'a> {
    recovery: Option<Rc<diagnostics::Recovery>>,
    root_module_name: &'a str,
    module_name: &'a str,
    type_names: &'a TypeDefinitions,
    type_arities: &'a BTreeMap<String, usize>,
    canonical_type_names: &'a BTreeMap<String, String>,
    classes: &'a BTreeMap<String, ClassInfo>,
    enums: &'a BTreeMap<String, EnumInfo>,
    functions: &'a BTreeMap<String, FunctionInfo>,
    constants: &'a BTreeMap<String, ConstantInfo>,
    extern_functions: &'a BTreeMap<String, ExternFunctionInfo>,
    opaque_handles: &'a BTreeMap<String, OpaqueHandleInfo>,
    traits: &'a BTreeMap<String, TraitInfo>,
    trait_impls: &'a [TraitImplInfo],
    imported_modules: &'a BTreeMap<String, SharedNamespace>,
    module_registry: &'a BTreeMap<String, SharedNamespace>,
    current_return_type: Option<Type>,
    type_params: BTreeMap<String, ()>,
    type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    implicit_borrowed_params: BTreeMap<String, Type>,
    /// The parameters in scope that hide an imported module of the same name.
    /// A parameter may reuse such a name; no other binding may.
    params_hiding_modules: Rc<RefCell<BTreeSet<String>>>,
    active_match_borrow_places: Rc<RefCell<Vec<ActiveMatchBorrow>>>,
    /// Collection places a `for ... in mut` loop holds exclusively while its
    /// body is checked, with the iterable's span.
    mutable_iteration_places: Rc<RefCell<Vec<(PlacePath, crate::diag::Span)>>>,
    /// The states at each `break` and `continue` of the loops whose bodies
    /// are being checked, innermost last.
    loop_exits: Rc<RefCell<Vec<LoopExits>>>,
    /// Set while an argument bound to a `mut` union parameter is typed: the
    /// declared union is exposed whole, so refinements do not apply.
    suppress_narrowing: Rc<std::cell::Cell<bool>>,
    /// Set while typing a value that keeps a closure's own type instead of
    /// becoming a `def` value (ADR-0200): a `match` arm typed against a
    /// result an earlier arm inferred, or the ownership replay of a local
    /// binding's value. Cleared by the first typing it reaches.
    inferred_branch_hint: Rc<std::cell::Cell<bool>>,
    /// Set while a contract condition or a `spec def` body is typed: only
    /// there may a `spec def` be named.
    in_spec: Rc<std::cell::Cell<bool>>,
    /// The function whose body is checked, when it declares `decreases`,
    /// with the parameters its measure reads: a call to it must pass those
    /// pure arguments, which the lowering reads again to check the measure.
    recursion_measure: Rc<RefCell<Option<RecursionMeasure>>>,
    /// Owned lambda captures the current lambda body mutates in place (C2).
    mutated_captures: Rc<RefCell<BTreeSet<String>>>,
    /// The index expression currently typed as a place read: the object of
    /// a member access, whose element or entry is projected rather than
    /// copied (ADR-0061, 2026-09-21 section, contextual reads).
    index_place_read: Rc<std::cell::Cell<Option<crate::diag::Span>>>,
    /// The index expression currently being moved out of its collection.
    /// Only a move of a non-Copy element is `AU3005`; every other use of an
    /// element is a place read through a contextual element loan (ADR-0061,
    /// 2026-09-21 section, A1).
    index_owned_read: Rc<std::cell::Cell<Option<crate::diag::Span>>>,
    /// The index expressions of this function that are a method receiver
    /// or the argument of a shared or `mut` parameter, by line and column.
    /// A trait object element is borrowed in place there, since it cannot
    /// be copied. An expression is typed more than once, so the mark stays.
    index_borrowed_reads: Rc<RefCell<BTreeSet<(usize, usize)>>>,
    /// How many expression typings are in progress. The outermost one marks
    /// the method receivers of its whole expression first.
    expr_typing_depth: Rc<std::cell::Cell<usize>>,
    /// Calls that return a `Span[T]` view in a position that binds the
    /// view: `view part = f(...)` and `return view f(...)`.
    bound_span_calls: Rc<RefCell<Vec<crate::diag::Span>>>,
    /// The span of the `TaskGroup()` call being checked as a `with` item,
    /// the only place a group may be created.
    with_task_group_call: Rc<std::cell::Cell<Option<crate::diag::Span>>>,
    rng_clone_obligations: Rc<RefCell<BTreeSet<String>>>,
    array_equality_obligations: Rc<RefCell<BTreeSet<String>>>,
    expr_result_entries: Rc<RefCell<HashMap<usize, ExprResultEntry>>>,
    /// Captures a local function has moved on a returning branch. A
    /// returned branch does not otherwise contribute its move state to
    /// the statements that follow it.
    local_return_moves: Option<Rc<RefCell<BTreeSet<String>>>>,
    closure_owner: ClosureOwner,
    closure_infos: Rc<RefCell<BTreeMap<ClosureId, ClosureInfo>>>,
    comprehension_infos: Rc<RefCell<BTreeMap<ComprehensionId, ComprehensionInfo>>>,
    union_injections: Rc<RefCell<BTreeMap<UnionInjectionId, UnionInjection>>>,
    narrowed_reads: Rc<RefCell<BTreeMap<NarrowedReadId, NarrowedRead>>>,
    type_param_calls: Rc<RefCell<BTreeMap<TypeParamCallId, TypeParamCall>>>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum BlockFlow {
    FallsThrough,
    AlwaysReturns,
    /// Every path leaves through `break` or `continue` (or a return), so the
    /// block never joins the statement that follows it.
    Diverges,
}

/// The local states a loop body leaves with, one per `break` or `continue`.
#[derive(Clone, Default)]
struct LoopExits {
    /// The loop statement's span. A loan made before it is used again on
    /// the next iteration.
    start: Option<crate::diag::Span>,
    breaks: Vec<HashMap<String, LocalBinding>>,
    continues: Vec<HashMap<String, LocalBinding>>,
}

impl<'a> FunctionChecker<'a> {
    fn check_index_domain_type(
        &self,
        value: &Expr,
        span: crate::diag::Span,
        subject: &str,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        let expected = Type::named("int64");
        let actual = if Self::is_integer_literal_expr(value) {
            self.type_of_expr_hint(value, locals, Some(&expected))?
        } else {
            self.type_of_expr(value, locals)?
        };
        // Pointer-sized integer domains vary by compilation target. Keeping
        // this exception target-stable requires an explicitly fixed-width
        // source type, so intsize/uintsize never receive implicit widening.
        let pointer_sized = matches!(
            &actual,
            Type::Named(name, args)
                if args.is_empty() && matches!(name.as_str(), "intsize" | "uintsize")
        );
        let losslessly_widens = !pointer_sized
            && match integer_type_bounds(&actual) {
                Some(IntegerBounds::Signed { min, max }) => {
                    min >= i64::MIN as i128 && max <= i64::MAX as i128
                }
                Some(IntegerBounds::Unsigned { max }) => max <= i64::MAX as u128,
                None => false,
            };
        if !losslessly_widens {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!("{subject} must have type `int64` or a losslessly narrower integer type, found `{actual}`"),
            ));
        }
        Ok(expected)
    }

    fn check_vec_index_type(
        &self,
        index: &Expr,
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        self.check_index_domain_type(index, span, "list indices", locals)?;
        Ok(())
    }

    /// Checks the components of an `Array` index, in source order: each
    /// coordinate, and each part of a slice `start:end:step`. Returns
    /// whether a component is a slice, which makes the index select an
    /// Array and not one element.
    fn check_array_index_type(
        &self,
        index: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<bool> {
        let coordinates = match &index.kind {
            ExprKind::Tuple(elements) => elements.as_slice(),
            _ => std::slice::from_ref(index),
        };
        let mut selects = false;
        for coordinate in coordinates {
            let Some(slice) = crate::parser::array_axis_slice_parts(coordinate) else {
                self.check_index_domain_type(coordinate, coordinate.span, "Array indices", locals)?;
                continue;
            };
            selects = true;
            for part in [slice.start, slice.end, slice.step].into_iter().flatten() {
                self.check_index_domain_type(part, part.span, "slice endpoints and steps", locals)?;
            }
        }
        Ok(selects)
    }

    /// Rejects a slice among the components of an index into anything but
    /// an `Array`. `assigned` names an assignment target, which keeps the
    /// guidance a slice assignment to a list or `str` has always had.
    fn reject_slice_index_outside_array(
        &self,
        index: &Expr,
        object_ty: &Type,
        assigned: bool,
    ) -> Result<()> {
        let components = match &index.kind {
            ExprKind::Tuple(elements) => elements.as_slice(),
            _ => std::slice::from_ref(index),
        };
        let Some(slice) = components
            .iter()
            .find_map(crate::parser::array_axis_slice_parts)
        else {
            return Ok(());
        };
        if array_element_type(object_ty).is_some() {
            return Ok(());
        }
        if assigned {
            return Err(Diagnostic::coded_at(
                "AU2005",
                slice.colon_span,
                "slice assignment is unavailable because slices are owned copies; mutate the source by index or build a new value",
            )
            .with_help("an `Array[T]` accepts slice assignment: `values[1:3] = 0.0`"));
        }
        Err(Diagnostic::coded_at(
            "AU2003",
            slice.colon_span,
            format!(
                "a slice among the components of an index is available only for `Array[T]`, found `{object_ty}`"
            ),
        )
        .with_help("slice a list or `str` with one slice, such as `values[1:3]`"))
    }

    /// The closed member set of a `Span[T]` view (ADR-0061, B2). The
    /// length-preserving list members check as members of the base list;
    /// this returns their absence. `fill` and `to_list` are span members
    /// only, and every structural list member is unknown.
    fn type_of_span_only_member(
        &self,
        object: &Expr,
        field: &str,
        element: &Type,
        args: &[crate::ast::Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Option<Type>> {
        match field {
            "len" | "index" | "count" | "reverse" | "swap" | "sort" => Ok(None),
            "to_list" => {
                if !args.is_empty() {
                    return Err(Diagnostic::coded_at(
                        "AU2004",
                        span,
                        "`Span.to_list()` takes no arguments",
                    ));
                }
                self.reject_rng_duplication("span copy", element, span)?;
                if !self.element_read_is_clone_safe(element) {
                    return Err(Diagnostic::coded_at(
                        "AU3005",
                        span,
                        format!("`to_list()` cannot copy elements of type `{element}`"),
                    ));
                }
                Ok(Some(Type::Named("list".to_string(), vec![element.clone()])))
            }
            "fill" => {
                let [argument] = args else {
                    return Err(Diagnostic::coded_at(
                        "AU2004",
                        span,
                        "`Span.fill(value)` takes one value argument",
                    ));
                };
                if argument.name.as_deref().is_some_and(|name| name != "value") {
                    return Err(Diagnostic::coded_at(
                        "AU2004",
                        argument.span,
                        format!(
                            "`Span.fill` has no parameter named `{}`",
                            argument.name.as_deref().unwrap_or_default()
                        ),
                    ));
                }
                if !self.is_copy_type(element) {
                    return Err(Diagnostic::coded_at(
                        "AU3005",
                        span,
                        format!("`fill` requires a Copy element type, found `{element}`"),
                    )
                    .with_help("assign each element instead, for example in a `for item in mut span:` loop"));
                }
                self.require_span_receiver_mutable(object, "fill", span, locals)?;
                let actual = self.type_of_expr_hint(&argument.value, locals, Some(element))?;
                if actual != *element {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        argument.value.span,
                        format!("`fill` expects `{element}`, found `{actual}`"),
                    ));
                }
                Ok(Some(Type::Unit))
            }
            _ => Err(Diagnostic::coded_at(
                "AU2001",
                span,
                format!("`Span[{element}]` has no member `{field}`"),
            )
            .with_help(format!(
                "a span covers a fixed range: `len`, `index`, `count`, `reverse`, `swap`, `sort`, `fill`, and `to_list` are its members; call `{field}` on the base list after the view ends"
            ))),
        }
    }

    /// `-> view Span[T] from p` returns a range of the list or span `p`.
    /// The returned value is a slice of `p` or an existing span view, and a
    /// receiver origin is refused: the caller locks the origin place, and a
    /// span of a receiver field has no such place (ADR-0061, B2).
    fn check_returned_span(
        &self,
        value: &Expr,
        contract: &crate::ast::ViewReturn,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        if contract.origin == "self" {
            return Err(Diagnostic::coded_at(
                "AU3010",
                value.span,
                "a method cannot return a `Span[T]` view of its receiver",
            )
            .with_help("take the list as a parameter and return `view items[a:b]` from it"));
        }
        let ExprKind::Slice {
            object, start, end, ..
        } = &grouped_expr(value).kind
        else {
            return Ok(());
        };
        let object_ty = self.type_of_expr_without_move_state(object, locals, None)?;
        if vec_element_type(&object_ty).is_none() && types::span_element_type(&object_ty).is_none()
        {
            let error = Diagnostic::coded_at(
                "AU2003",
                object.span,
                format!("a returned slice view needs a `list[T]` or `Span[T]` source, found `{object_ty}`"),
            );
            if mapped_file_type(&object_ty) {
                return Err(error.with_help(
                    "a function cannot return a view of a mapped file's bytes; take a `Span[uint8]` parameter, which a caller passes as `map[a:b]`",
                ));
            }
            return Err(error);
        }
        for endpoint in [start, end].into_iter().flatten() {
            self.check_slice_endpoint_type(endpoint, locals)?;
        }
        if contract.mutable && !self.is_mutable_place(object, locals)? {
            return Err(Diagnostic::coded_at(
                "AU3010",
                object.span,
                "a mutable returned span needs a mutable origin",
            ));
        }
        Ok(())
    }

    fn require_span_receiver_mutable(
        &self,
        object: &Expr,
        operation: &str,
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        if !self.is_mutable_place(object, locals)? {
            return Err(Diagnostic::coded_at(
                "AU3003",
                span,
                format!("`{operation}` needs a mutable span; bind it with `view mut`"),
            ));
        }
        Ok(())
    }

    fn check_slice_endpoint_type(
        &self,
        endpoint: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        self.check_index_domain_type(endpoint, endpoint.span, "slice endpoints", locals)
    }

    fn require_vec_orderable(
        &self,
        method_name: &str,
        subject: &str,
        ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        self.require_orderable(&format!("list.{method_name}"), subject, ty, span)
    }

    /// Rejects ordering `ty` for `callee` unless `<` orders two `ty` values.
    fn require_orderable(
        &self,
        callee: &str,
        subject: &str,
        ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        if self
            .type_of_binary(span, BinaryOp::Less, ty.clone(), ty.clone())
            .is_ok()
        {
            return Ok(());
        }
        Err(Diagnostic::coded_at(
            "AU2002",
            span,
            format!("`{callee}` cannot order {subject} `{ty}`"),
        )
        .with_help(
            "use an existing naturally ordered type, or implement `Ord[T].lt` returning `bool`",
        ))
    }

    /// A shared read of a non-Copy element reads a copy of it, so the
    /// element type must be clone-safe; otherwise the reader binds a `view`.
    fn element_read_is_clone_safe(&self, ty: &Type) -> bool {
        self.nonrepeatable_task_result_in(ty).is_none()
            && self.host_resource_in_type(ty).is_none()
            && self.trait_object_in_type(ty).is_none()
            && matches!(self.rng_clone_safety(ty), RngCloneSafety::Safe)
    }

    /// Builds the `AU3005` message for a rejected non-copy indexed read.
    ///
    /// The recommended recovery depends on whether the selected value can be
    /// cloned at all. Recommending `get(...)` unconditionally sends a caller
    /// holding non-cloneable `random.Rng` state to an `AU3007` dead end, so the
    /// guidance follows the same tri-state classification that rejection uses.
    fn indexed_read_guidance(&self, container: &str, selector: &str, ty: &Type) -> String {
        let transfer = if container == "dict" {
            format!("remove({selector})")
        } else {
            format!("pop({selector})")
        };
        if let Some(result_ty) = self.nonrepeatable_task_result_in(ty) {
            return format!(
                "cannot implicitly copy `{ty}` out of a {container} index; `get({selector})` cannot clone it because that would duplicate the single observation right for task result `{result_ty}`, so use `{transfer}` to transfer ownership instead"
            );
        }
        if let Some(resource_ty) = self.host_resource_in_type(ty) {
            let view = if container == "dict" {
                "view value = table[key]"
            } else {
                "view value = items[index]"
            };
            return format!(
                "cannot implicitly copy `{ty}` out of a {container} index; resource `{resource_ty}` has one owner, so use `{view}` for shared access or `{transfer}` to transfer ownership"
            );
        }
        if let Some(object_ty) = self.trait_object_in_type(ty) {
            let view = if container == "dict" {
                "view value = table[key]"
            } else {
                "view value = items[index]"
            };
            return format!(
                "cannot implicitly copy `{ty}` out of a {container} index; trait object `{object_ty}` cannot be cloned, so use `{view}` for shared access or `{transfer}` to transfer ownership"
            );
        }
        match self.rng_clone_safety(ty) {
            RngCloneSafety::Safe if container == "dict" => match self.explicit_copy_method(ty) {
                Some(method) => format!(
                    "cannot implicitly copy `{ty}` out of a dict index; use `view value = table[key]` for shared access, `table[key].{method}()` for an explicit copy, or `remove(key)` to transfer ownership"
                ),
                None => format!(
                    "cannot implicitly copy `{ty}` out of a dict index; use `view value = table[key]` for shared access, or `remove(key)` to transfer ownership"
                ),
            },
            RngCloneSafety::Safe => match self.explicit_copy_method(ty) {
                Some(method) => format!(
                    "cannot implicitly copy `{ty}` out of a list index; use `view value = items[index]` for shared access, `items[index].{method}()` for an explicit copy, or `pop(index)` or `set(index, value)` to transfer ownership"
                ),
                None => format!(
                    "cannot implicitly copy `{ty}` out of a list index; use `view value = items[index]` for shared access, or `pop(index)` or `set(index, value)` to transfer ownership"
                ),
            },
            RngCloneSafety::ContainsRng => {
                let reason = Self::non_cloneable_rng_reason(ty);
                format!(
                    "cannot implicitly copy `{ty}` out of a {container} index; `get({selector})` cannot clone it because {reason}, so use `{transfer}` to transfer ownership instead"
                )
            }
            RngCloneSafety::Unknown => format!(
                "cannot implicitly copy `{ty}` out of a {container} index; `get({selector})` requires a clone-safe `{ty}`, or use `{transfer}` to transfer ownership"
            ),
        }
    }

    /// Builds the `AU3006` message for a rejected non-copy indexed compound
    /// assignment without recommending a clone path that the selected type
    /// cannot use.
    fn indexed_compound_assignment_guidance(
        &self,
        container: &str,
        selector: &str,
        ty: &Type,
    ) -> String {
        let transfer = if container == "dict" {
            format!("remove({selector})")
        } else {
            format!("pop({selector})")
        };
        let writeback = if container == "dict" {
            "indexed assignment"
        } else {
            "insert(index, value)"
        };
        if let Some(result_ty) = self.nonrepeatable_task_result_in(ty) {
            return format!(
                "cannot implicitly copy `{ty}` out of a {container} index for compound assignment; `get({selector})` cannot clone it because that would duplicate the single observation right for task result `{result_ty}`, so use `{transfer}` to transfer ownership; update the selected value, then write it back with `{writeback}`"
            );
        }
        match self.rng_clone_safety(ty) {
            RngCloneSafety::Safe if container == "dict" => format!(
                "cannot implicitly copy `{ty}` out of a dict index for compound assignment; use `get(key)` for an explicit cloned optional read, or `remove(key)` to transfer ownership; update the selected value, then write it back with indexed assignment"
            ),
            RngCloneSafety::Safe => format!(
                "cannot implicitly copy `{ty}` out of a list index for compound assignment; use `get(index)` for an explicit cloned optional read, update it, then write the result back with `set(index, value)`"
            ),
            RngCloneSafety::ContainsRng => {
                let reason = Self::non_cloneable_rng_reason(ty);
                format!(
                    "cannot implicitly copy `{ty}` out of a {container} index for compound assignment; `get({selector})` cannot clone it because {reason}, so use `{transfer}` to transfer ownership; update the selected value, then write it back with `{writeback}`"
                )
            }
            RngCloneSafety::Unknown => format!(
                "cannot implicitly copy `{ty}` out of a {container} index for compound assignment; `get({selector})` requires a clone-safe `{ty}`, or use `{transfer}` to transfer ownership; update the selected value, then write it back with `{writeback}`"
            ),
        }
    }

    fn nonrepeatable_task_result_in(&self, ty: &Type) -> Option<Type> {
        let mut nominals = BTreeMap::new();
        self.collect_transfer_nominals(ty, &mut nominals);
        let mut summaries = nominals
            .keys()
            .map(|key| (key.clone(), TaskObservationSummary::default()))
            .collect::<BTreeMap<_, _>>();
        loop {
            let mut changed = false;
            for (key, nominal) in &nominals {
                let derived = self.task_observation_nominal_summary(nominal, &summaries);
                let current = summaries
                    .get_mut(key)
                    .expect("every discovered task-observation nominal has a summary");
                changed |= Self::merge_task_observation_summary(current, derived);
            }
            if !changed {
                break;
            }
        }
        self.task_observation_shape(ty, &BTreeMap::new(), &summaries)
            .unconditional_result
    }

    fn opaque_handle_in_type(&self, ty: &Type) -> Option<Type> {
        self.stored_type_in(ty, Self::is_opaque_handle_type, &mut BTreeSet::new())
    }

    /// A live host resource such as `fs.File` stored in `ty`. A resource has
    /// one owner and no clone, so a clone-producing operation must not copy
    /// it. `net.UdpDatagram` is an owned data snapshot.
    fn host_resource_in_type(&self, ty: &Type) -> Option<Type> {
        let is_resource = |_: &Self, ty: &Type| {
            matches!(ty, Type::Named(name, args)
                if is_builtin_io_resource_type(name, args)
                    && name != "net.UdpDatagram")
        };
        self.stored_type_in(ty, is_resource, &mut BTreeSet::new())
    }

    /// Whether `expr`, an index expression that selects an element of type
    /// `element`, is a method receiver or a borrowed argument that borrows
    /// a trait object in place. A trait object has no copy, so the one way
    /// to call a method on `tools[i]` is to lend the element for the call.
    fn borrows_trait_object_element(&self, expr: &Expr, element: &Type) -> bool {
        element.is_trait_object()
            && self
                .index_borrowed_reads
                .borrow()
                .contains(&(expr.span.line, expr.span.column))
    }

    /// Marks `expr` as borrowed in place when it selects an element: it
    /// is a method receiver, or the argument of a shared or `mut`
    /// parameter. A use that takes the element (an `own self` method, an
    /// `own` parameter) is an owned read, which is refused first.
    pub(super) fn mark_borrowed_element(&self, expr: &Expr) {
        let mut selected = expr;
        while let ExprKind::Group(inner) = &selected.kind {
            selected = inner;
        }
        if matches!(selected.kind, ExprKind::Index { .. }) {
            self.index_borrowed_reads
                .borrow_mut()
                .insert((selected.span.line, selected.span.column));
        }
    }

    /// Marks every method receiver in `expr` that selects an element. The
    /// checks that run before a call is typed (argument overlap, loans)
    /// type the receiver on their own, so the marks are made for the whole
    /// expression before any of it is typed.
    fn mark_borrowed_receivers(&self, expr: &Expr) {
        init::visit_expr(expr, &mut |expr| {
            if let ExprKind::Call { callee, .. } = &expr.kind {
                if let ExprKind::Member { object, .. } = &callee.kind {
                    self.mark_borrowed_element(object);
                }
            }
        });
    }

    /// A trait object stored in `ty`. The type behind a trait object is not
    /// known where it is used, so nothing can say that a copy of it is
    /// safe: it has one owner and no clone, and it does not define
    /// equality.
    fn trait_object_in_type(&self, ty: &Type) -> Option<Type> {
        self.stored_type_in(
            ty,
            |_: &Self, ty: &Type| ty.is_trait_object(),
            &mut BTreeSet::new(),
        )
    }

    fn require_array_equality_eligible(
        &self,
        ty: &Type,
        operation: impl Into<String>,
        span: crate::diag::Span,
    ) -> Result<()> {
        let operation = operation.into();
        if let Some(callable_ty) = self.callable_in_equality_type(ty) {
            return Err(Diagnostic::coded_at(
                "AU2008",
                span,
                format!("{operation} because `{callable_ty}` does not define equality"),
            )
            .with_note(NO_IDENTITY_EQUALITY_NOTE)
            .with_help(
                "compare explicit results or a stable discriminant; callable identity is not value equality",
            ));
        }
        if let Some(object_ty) = self.trait_object_in_type(ty) {
            return Err(Diagnostic::coded_at(
                "AU2008",
                span,
                format!("{operation} because trait object `{object_ty}` does not define equality"),
            )
            .with_note("the two values may hold different types, and the trait does not say how to compare them")
            .with_help(
                "compare what the trait exposes, such as a method result, or add a comparison method to the trait",
            ));
        }
        if self.rng_clone_safety(ty) == RngCloneSafety::ContainsRng {
            return Err(Diagnostic::coded_at(
                "AU2008",
                span,
                format!("{operation} because `random.Rng` does not define equality"),
            )
            .with_note(NO_IDENTITY_EQUALITY_NOTE)
            .with_help(
                "compare generated scalar values or an explicit stable discriminant; generator identity is not value equality",
            ));
        }
        if let Some(handle_ty) = self.opaque_handle_in_type(ty) {
            return Err(Diagnostic::coded_at(
                "AU2008",
                span,
                format!(
                    "{operation} because opaque FFI handle `{handle_ty}` does not define equality"
                ),
            )
            .with_note(NO_IDENTITY_EQUALITY_NOTE)
            .with_help(
                "compare a stable scalar or str identifier exposed by the binding instead of foreign identity",
            ));
        }
        let Some(array_ty) = self.array_in_equality_type(ty) else {
            let obligations = self.array_equality_type_params(ty);
            self.array_equality_obligations
                .borrow_mut()
                .extend(obligations);
            return Ok(());
        };
        Err(Diagnostic::coded_at(
            "AU2003",
            span,
            format!(
                "{} because it contains `{array_ty}`, whose equality is unavailable",
                operation
            ),
        )
        .with_help(
            "compare Array elements explicitly, or compare a chosen scalar summary such as shape, length, or a reduction result",
        ))
    }

    /// The first type stored in `ty`, through unions, tuples, type
    /// arguments, class fields, and enum payloads, that `found` accepts.
    fn stored_type_in(
        &self,
        ty: &Type,
        found: impl Fn(&Self, &Type) -> bool + Copy,
        visiting: &mut BTreeSet<String>,
    ) -> Option<Type> {
        if found(self, ty) {
            return Some(ty.clone());
        }
        // A trait object stores a handle, not its trait's type arguments.
        if ty.is_trait_object() {
            return None;
        }
        match ty {
            Type::Union(union) => union
                .members
                .iter()
                .find_map(|member| self.stored_type_in(member, found, visiting)),
            Type::Tuple(elements) => elements
                .iter()
                .find_map(|element| self.stored_type_in(element, found, visiting)),
            Type::Named(name, args) => {
                if let Some(handle) = args
                    .iter()
                    .find_map(|arg| self.stored_type_in(arg, found, visiting))
                {
                    return Some(handle);
                }

                if let Some(class_info) = self.resolve_class_info(name) {
                    if args.len() != class_info.decl.type_params.len() {
                        return None;
                    }
                    let key = format!("class:{}:{}", class_info.module_name, class_info.decl.name);
                    if !visiting.insert(key.clone()) {
                        return None;
                    }
                    let substitutions =
                        substitutions_from_decl_type_args(&class_info.decl.type_params, args);
                    let handle = class_info.fields.values().find_map(|field| {
                        let field_ty = substitute_type(&field.ty, &substitutions);
                        self.stored_type_in(&field_ty, found, visiting)
                    });
                    visiting.remove(&key);
                    return handle;
                }

                if let Some(enum_info) = self.resolve_enum_info(name) {
                    if args.len() != enum_info.decl.type_params.len() {
                        return None;
                    }
                    let key = format!("enum:{}:{}", enum_info.module_name, enum_info.decl.name);
                    if !visiting.insert(key.clone()) {
                        return None;
                    }
                    let substitutions =
                        substitutions_from_decl_type_args(&enum_info.decl.type_params, args);
                    let handle = enum_info
                        .variants
                        .values()
                        .flat_map(|variant| &variant.payloads)
                        .find_map(|payload| {
                            let payload_ty = substitute_type(&payload.ty, &substitutions);
                            self.stored_type_in(&payload_ty, found, visiting)
                        });
                    visiting.remove(&key);
                    return handle;
                }

                None
            }
            // Callable comparison is rejected before structural opaque-handle
            // inspection, and closures are not cloneable values. Function
            // parameter and result types are call contracts, not values
            // retained inside a capture-free code pointer.
            Type::Closure { .. }
            | Type::Callable(_)
            | Type::ReturnedView(_)
            | Type::Function { .. }
            | Type::TypeParam(_)
            | Type::Module(_)
            | Type::Unit => None,
        }
    }

    fn reject_rng_duplication(
        &self,
        operation: &str,
        ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        if self.reject_noncloneable_parts(operation, ty, span)? {
            return Ok(());
        }
        self.reject_rng_state_duplication(operation, ty, span)
    }

    /// Rejects duplicating a value that holds a closure, a non-repeatable
    /// task result, an opaque handle, a resource, or a trait object. Returns
    /// `true` when the value is known safe to duplicate without the
    /// `random.Rng` check.
    pub(super) fn reject_noncloneable_parts(
        &self,
        operation: &str,
        ty: &Type,
        span: crate::diag::Span,
    ) -> Result<bool> {
        // These observers transfer a non-repeatable result out of their
        // unique Task right. Their lowering must move rather than clone; the
        // duplication check still applies to random.Rng, which is not
        // Transfer at all.
        let transfers_unique_task_result = matches!(
            operation,
            "Task.result" | "Task.poll" | "Task.result_or" | "wait_any" | "wait_all" | "select"
        );
        let operation = if operation.contains('`') {
            operation.to_string()
        } else {
            format!("`{operation}`")
        };
        if !transfers_unique_task_result {
            if let Some(result_ty) = self.nonrepeatable_task_result_in(ty) {
                return Err(Diagnostic::coded_at(
                    "AU3009",
                    span,
                    format!(
                        "cannot use {operation} because duplicating `{ty}` would create a second observation right for non-repeatable task result `{result_ty}`"
                    ),
                )
                .with_help(
                    "transfer the unique Task handle instead; only copy-result tasks and synchronized Queue or repeatable Task results may have multiple observers",
                ));
            }
        }
        if !transfers_unique_task_result {
            if let Some(closure_ty) = self.noncloneable_closure_in_type(ty) {
                return Err(Diagnostic::coded_at(
                    "AU3007",
                    span,
                    format!(
                        "cannot use {operation} because duplicating `{ty}` would duplicate non-cloneable closure `{closure_ty}`"
                    ),
                )
                .with_help(
                    "move the closure so its environment has one owner, or use a named function value when no capture is required",
                ));
            }
        }
        if let Some(handle_ty) = self.opaque_handle_in_type(ty) {
            return Err(Diagnostic::coded_at(
                "AU3007",
                span,
                format!(
                    "cannot use {operation} because duplicating `{ty}` would duplicate opaque FFI handle `{handle_ty}`"
                ),
            )
            .with_help(
                "move the value so the opaque handle keeps one owner; use a consuming `pop`, `remove`, or replacement operation when extracting it from a collection",
            ));
        }
        if let Some(resource_ty) = self.host_resource_in_type(ty) {
            return Err(Diagnostic::coded_at(
                "AU3007",
                span,
                format!(
                    "cannot use {operation} because duplicating `{ty}` would duplicate resource `{resource_ty}`"
                ),
            )
            .with_help(
                "a resource has one owner: borrow it with `view` or `match mut`, or take it out of a collection with `pop` or `remove`",
            ));
        }
        if let Some(object_ty) = self.trait_object_in_type(ty) {
            // A unique Task right moves its result out, so a trait object
            // that crossed the task boundary comes back without a copy. A
            // Transfer type holds no `random.Rng` either.
            if transfers_unique_task_result && self.transfer_failure(ty).is_none() {
                return Ok(true);
            }
            return Err(Diagnostic::coded_at(
                "AU3007",
                span,
                format!(
                    "cannot use {operation} because trait object `{object_ty}` cannot be cloned"
                ),
            )
            .with_note("the type behind a trait object is not known here, so nothing says a copy of it is safe")
            .with_help(
                "borrow it with `view`, or take it out of a collection with `pop` or `remove`; to copy on purpose, add a method to the trait that returns a new value",
            ));
        }
        Ok(false)
    }

    fn reject_rng_state_duplication(
        &self,
        operation: &str,
        ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        let operation = if operation.contains('`') {
            operation.to_string()
        } else {
            format!("`{operation}`")
        };
        let qualifier = match self.rng_clone_safety(ty) {
            RngCloneSafety::Safe => return Ok(()),
            RngCloneSafety::ContainsRng => "contains",
            RngCloneSafety::Unknown => {
                let params = rng_clone_obligation_params_in_context_with_modules(
                    ty,
                    self.classes,
                    self.enums,
                    self.imported_modules,
                    self.module_registry,
                );
                if !params.is_empty() {
                    let foreign = params
                        .iter()
                        .filter(|name| {
                            !self.type_params.contains_key(*name) && name.as_str() != "Self"
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    if !foreign.is_empty() {
                        return Err(Diagnostic::coded_at(
                            "AU3007",
                            span,
                            format!(
                                "cannot prove clone safety for unresolved type parameter{} {} while checking {operation}",
                                if foreign.len() == 1 { "" } else { "s" },
                                foreign
                                    .iter()
                                    .map(|name| format!("`{}`", name))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        ));
                    }
                    self.rng_clone_obligations.borrow_mut().extend(params);
                    return Ok(());
                }
                "may contain"
            }
        };
        Err(
            Diagnostic::coded_at(
                "AU3007",
                span,
                format!(
                    "cannot use {operation} because `{ty}` {qualifier} non-cloneable `random.Rng` state"
                ),
            )
            .with_help(
                "move or remove the value so it has one owner, or construct an independent generator with an explicit seed",
            ),
        )
    }

    fn enforce_rng_clone_obligations(
        &self,
        operation: &str,
        obligations: &BTreeSet<String>,
        substitutions: &HashMap<String, Type>,
        span: crate::diag::Span,
    ) -> Result<()> {
        for type_param in obligations {
            let resolved = substitutions
                .get(type_param)
                .cloned()
                .unwrap_or(Type::TypeParam(type_param.clone()));
            self.reject_rng_duplication(operation, &resolved, span)?;
        }
        Ok(())
    }

    fn enforce_array_equality_obligations(
        &self,
        operation: &str,
        obligations: &BTreeSet<String>,
        substitutions: &HashMap<String, Type>,
        span: crate::diag::Span,
    ) -> Result<()> {
        for type_param in obligations {
            let resolved = substitutions
                .get(type_param)
                .cloned()
                .unwrap_or(Type::TypeParam(type_param.clone()));
            self.require_array_equality_eligible(
                &resolved,
                format!("cannot use {operation} with `{resolved}`"),
                span,
            )?;
        }
        Ok(())
    }

    fn enforce_rng_clone_obligations_before_method_inference(
        &self,
        operation: &str,
        obligations: &BTreeSet<String>,
        substitutions: &HashMap<String, Type>,
        method_type_params: &[String],
        span: crate::diag::Span,
    ) -> Result<()> {
        for type_param in obligations {
            if !substitutions.contains_key(type_param)
                && method_type_params
                    .iter()
                    .any(|candidate| candidate == type_param)
            {
                continue;
            }
            let resolved = substitutions
                .get(type_param)
                .cloned()
                .unwrap_or_else(|| Type::TypeParam(type_param.clone()));
            self.reject_rng_duplication(operation, &resolved, span)?;
        }
        Ok(())
    }

    fn enforce_resolved_rng_clone_obligations_before_method_inference(
        &self,
        operation: &str,
        obligations: &[Type],
        method_type_params: &[String],
        span: crate::diag::Span,
    ) -> Result<()> {
        for ty in obligations {
            if matches!(
                ty,
                Type::TypeParam(name)
                    if method_type_params.iter().any(|candidate| candidate == name)
            ) {
                continue;
            }
            self.reject_rng_duplication(operation, ty, span)?;
        }
        Ok(())
    }

    fn enforce_resolved_array_equality_obligations_before_method_inference(
        &self,
        operation: &str,
        obligations: &[Type],
        span: crate::diag::Span,
    ) -> Result<()> {
        for ty in obligations {
            self.require_array_equality_eligible(
                ty,
                format!("cannot use {operation} with `{ty}`"),
                span,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn infer_method_type_substitutions(
        &self,
        operation: &str,
        method_type_params: &[String],
        param_types: &[Type],
        type_param_bounds: &BTreeMap<String, Vec<TraitBound>>,
        rng_clone_safe_type_params: &BTreeSet<String>,
        array_equality_safe_type_params: &BTreeSet<String>,
        actual_types: &[Type],
        mut substitutions: HashMap<String, Type>,
        span: crate::diag::Span,
    ) -> Result<HashMap<String, Type>> {
        for (expected, actual) in param_types.iter().zip(actual_types) {
            if let Err(error) = unify_type_pattern(expected, actual, &mut substitutions) {
                return Err(Diagnostic::at(
                    span,
                    format!("argument type mismatch for {operation}: {}", error.message),
                ));
            }
        }

        self.infer_bound_only_type_args(method_type_params, type_param_bounds, &mut substitutions);
        for type_param in method_type_params {
            if !substitutions.contains_key(type_param) {
                return Err(Diagnostic::at(
                    span,
                    format!("cannot infer type parameter `{type_param}` for {operation}"),
                ));
            }
        }

        for (type_param, bounds) in type_param_bounds {
            let Some(resolved_ty) = substitutions.get(type_param) else {
                continue;
            };
            let resolved_bounds = bounds
                .iter()
                .map(|bound| substitute_trait_bound(bound, &substitutions))
                .collect::<Vec<_>>();
            self.assert_type_satisfies_bounds(resolved_ty, &resolved_bounds, span)?;
        }

        self.enforce_rng_clone_obligations(
            operation,
            rng_clone_safe_type_params,
            &substitutions,
            span,
        )?;
        self.enforce_array_equality_obligations(
            operation,
            array_equality_safe_type_params,
            &substitutions,
            span,
        )?;
        Ok(substitutions)
    }

    fn check_builtin_argument_type(
        &self,
        argument: &Argument,
        expected: &Type,
        locals: &mut HashMap<String, LocalBinding>,
        label: &str,
    ) -> Result<()> {
        let actual = self.type_of_expr_hint(&argument.value, locals, Some(expected))?;
        if actual != *expected {
            return Err(Diagnostic::at(
                argument.span,
                format!("`{}` expects `{}`, found `{}`", label, expected, actual),
            ));
        }
        Ok(())
    }

    fn reject_builtin_argument_sibling_overlap(
        &self,
        args: &[Argument],
        ordered_args: &[Option<&Argument>],
        locals: &HashMap<String, LocalBinding>,
        passing_at: impl Fn(usize) -> Option<ReceiverKind>,
        name_at: impl Fn(usize) -> Option<&'static str>,
    ) -> Result<()> {
        let mut retained = Vec::new();
        for source_argument in args {
            let Some(index) = ordered_args.iter().position(|candidate| {
                candidate.is_some_and(|candidate| std::ptr::eq(candidate, source_argument))
            }) else {
                continue;
            };
            let Some(passing) = passing_at(index) else {
                continue;
            };
            let label = name_at(index).unwrap_or("argument");

            let mut current_accesses = Vec::new();
            self.collect_expr_borrowed_places(
                &source_argument.value,
                locals,
                &mut current_accesses,
            )?;
            self.collect_expr_consumed_places(
                &source_argument.value,
                locals,
                &mut current_accesses,
            )?;
            self.collect_expr_place_reads(
                &source_argument.value,
                locals,
                "argument read",
                &mut current_accesses,
            );

            let direct_access = if let Some(path) = self.borrow_call_place(&source_argument.value) {
                let retained_by_call = passing != ReceiverKind::Value
                    || self
                        .place_path_type(&path, locals, source_argument.span)?
                        .is_some_and(|ty| !self.is_copy_type(&ty));
                retained_by_call.then_some(BorrowedCallPlace {
                    path,
                    passing,
                    param_name: format!("parameter `{label}`"),
                    origin_span: source_argument.span,
                })
            } else {
                None
            };
            if let Some(direct) = &direct_access {
                current_accesses.retain(|access| {
                    access.path != direct.path || access.origin_span != direct.origin_span
                });
                current_accesses.push(direct.clone());
            }

            self.reject_retained_access_overlap(&retained, &current_accesses)?;
            if let Some(direct) = direct_access {
                retained.push(direct);
            }
        }
        Ok(())
    }

    fn reject_builtin_function_argument_sibling_overlap(
        &self,
        builtin: BuiltinFunction,
        args: &[Argument],
        ordered_args: &[Option<&Argument>],
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<()> {
        self.reject_builtin_argument_sibling_overlap(
            args,
            ordered_args,
            locals,
            |index| builtin.argument_passing(index),
            |index| builtin.argument_name(index),
        )
    }

    fn reject_builtin_member_argument_sibling_overlap(
        &self,
        member: BuiltinMember,
        args: &[Argument],
        locals: &HashMap<String, LocalBinding>,
        span: crate::diag::Span,
    ) -> Result<()> {
        if args.len() < 2 {
            return Ok(());
        }
        // TaskGroup start calls bind forwarded arguments against the selected
        // target function below. The builtin's variadic shape cannot bind
        // those target-specific names, and its only fixed input is a callable
        // rather than a mutable value place.
        if matches!(
            member,
            BuiltinMember::TaskGroupStart
                | BuiltinMember::TaskGroupStartSoon
                | BuiltinMember::TaskGroupStartWithStack
                | BuiltinMember::TaskGroupStartSoonWithStack
        ) {
            return Ok(());
        }
        let ordered_args = member.bind_args(args, span)?;
        self.reject_builtin_argument_sibling_overlap(
            args,
            &ordered_args,
            locals,
            |index| member.argument_passing(index),
            |index| member.argument_name(index),
        )
    }

    fn reject_builtin_associated_argument_sibling_overlap(
        &self,
        associated: BuiltinAssociatedFunction,
        args: &[Argument],
        ordered_args: &[Option<&Argument>],
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<()> {
        self.reject_builtin_argument_sibling_overlap(
            args,
            ordered_args,
            locals,
            |index| associated.argument_passing(index),
            |index| associated.argument_name(index),
        )
    }

    fn check_optional_builtin_timeout_argument(
        &self,
        ordered_args: &[Option<&Argument>],
        index: usize,
        locals: &mut HashMap<String, LocalBinding>,
        label: &str,
    ) -> Result<()> {
        if let Some(argument) = ordered_args.get(index).copied().flatten() {
            self.check_builtin_argument_type(argument, &Type::named("Duration"), locals, label)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        module_name: &'a str,
        type_names: &'a TypeDefinitions,
        type_arities: &'a BTreeMap<String, usize>,
        canonical_type_names: &'a BTreeMap<String, String>,
        classes: &'a BTreeMap<String, ClassInfo>,
        enums: &'a BTreeMap<String, EnumInfo>,
        functions: &'a BTreeMap<String, FunctionInfo>,
        constants: &'a BTreeMap<String, ConstantInfo>,
        traits: &'a BTreeMap<String, TraitInfo>,
        trait_impls: &'a [TraitImplInfo],
        imported_modules: &'a BTreeMap<String, SharedNamespace>,
        module_registry: &'a BTreeMap<String, SharedNamespace>,
    ) -> Self {
        static EMPTY_EXTERN_FUNCTIONS: std::sync::OnceLock<BTreeMap<String, ExternFunctionInfo>> =
            std::sync::OnceLock::new();
        static EMPTY_OPAQUE_HANDLES: std::sync::OnceLock<BTreeMap<String, OpaqueHandleInfo>> =
            std::sync::OnceLock::new();
        Self {
            root_module_name: module_name,
            recovery: None,
            module_name,
            type_names,
            type_arities,
            canonical_type_names,
            classes,
            enums,
            functions,
            constants,
            extern_functions: EMPTY_EXTERN_FUNCTIONS.get_or_init(BTreeMap::new),
            opaque_handles: EMPTY_OPAQUE_HANDLES.get_or_init(BTreeMap::new),
            traits,
            trait_impls,
            imported_modules,
            module_registry,
            current_return_type: None,
            type_params: BTreeMap::new(),
            type_param_bounds: BTreeMap::new(),
            implicit_borrowed_params: BTreeMap::new(),
            params_hiding_modules: Default::default(),
            active_match_borrow_places: Rc::new(RefCell::new(Vec::new())),
            mutable_iteration_places: Rc::new(RefCell::new(Vec::new())),
            loop_exits: Rc::new(RefCell::new(Vec::new())),
            suppress_narrowing: Rc::new(std::cell::Cell::new(false)),
            inferred_branch_hint: Rc::new(std::cell::Cell::new(false)),
            in_spec: Rc::new(std::cell::Cell::new(false)),
            recursion_measure: Rc::new(RefCell::new(None)),
            mutated_captures: Rc::new(RefCell::new(BTreeSet::new())),
            index_place_read: Rc::new(std::cell::Cell::new(None)),
            index_owned_read: Rc::new(std::cell::Cell::new(None)),
            index_borrowed_reads: Rc::new(RefCell::new(BTreeSet::new())),
            expr_typing_depth: Rc::new(std::cell::Cell::new(0)),
            bound_span_calls: Rc::new(RefCell::new(Vec::new())),
            with_task_group_call: Rc::new(std::cell::Cell::new(None)),
            rng_clone_obligations: Rc::new(RefCell::new(BTreeSet::new())),
            array_equality_obligations: Rc::new(RefCell::new(BTreeSet::new())),
            expr_result_entries: Rc::new(RefCell::new(HashMap::new())),
            local_return_moves: None,
            closure_owner: ClosureOwner::TopLevel,
            closure_infos: Rc::new(RefCell::new(BTreeMap::new())),
            comprehension_infos: Rc::new(RefCell::new(BTreeMap::new())),
            union_injections: type_names.union_injections.clone(),
            narrowed_reads: type_names.narrowed_reads.clone(),
            type_param_calls: type_names.type_param_calls.clone(),
        }
    }

    fn with_ffi(
        mut self,
        extern_functions: &'a BTreeMap<String, ExternFunctionInfo>,
        opaque_handles: &'a BTreeMap<String, OpaqueHandleInfo>,
    ) -> Self {
        self.extern_functions = extern_functions;
        self.opaque_handles = opaque_handles;
        self
    }

    fn with_return_type(&self, return_type: Type) -> Self {
        Self {
            root_module_name: self.root_module_name,
            recovery: self.recovery.clone(),
            module_name: self.module_name,
            type_names: self.type_names,
            type_arities: self.type_arities,
            canonical_type_names: self.canonical_type_names,
            classes: self.classes,
            enums: self.enums,
            functions: self.functions,
            constants: self.constants,
            extern_functions: self.extern_functions,
            opaque_handles: self.opaque_handles,
            traits: self.traits,
            trait_impls: self.trait_impls,
            imported_modules: self.imported_modules,
            module_registry: self.module_registry,
            current_return_type: Some(return_type),
            type_params: self.type_params.clone(),
            type_param_bounds: self.type_param_bounds.clone(),
            implicit_borrowed_params: self.implicit_borrowed_params.clone(),
            params_hiding_modules: Rc::clone(&self.params_hiding_modules),
            active_match_borrow_places: self.active_match_borrow_places.clone(),
            mutable_iteration_places: self.mutable_iteration_places.clone(),
            loop_exits: self.loop_exits.clone(),
            rng_clone_obligations: self.rng_clone_obligations.clone(),
            array_equality_obligations: self.array_equality_obligations.clone(),
            expr_result_entries: self.expr_result_entries.clone(),
            local_return_moves: self.local_return_moves.clone(),
            closure_owner: self.closure_owner.clone(),
            closure_infos: self.closure_infos.clone(),
            comprehension_infos: self.comprehension_infos.clone(),
            union_injections: self.union_injections.clone(),
            narrowed_reads: self.narrowed_reads.clone(),
            type_param_calls: self.type_param_calls.clone(),
            suppress_narrowing: self.suppress_narrowing.clone(),
            inferred_branch_hint: self.inferred_branch_hint.clone(),
            in_spec: self.in_spec.clone(),
            recursion_measure: self.recursion_measure.clone(),
            mutated_captures: self.mutated_captures.clone(),
            index_place_read: self.index_place_read.clone(),
            index_owned_read: self.index_owned_read.clone(),
            index_borrowed_reads: self.index_borrowed_reads.clone(),
            expr_typing_depth: self.expr_typing_depth.clone(),
            bound_span_calls: self.bound_span_calls.clone(),
            with_task_group_call: self.with_task_group_call.clone(),
        }
    }

    fn with_type_params(
        &self,
        type_params: BTreeMap<String, ()>,
        type_param_bounds: BTreeMap<String, Vec<TraitBound>>,
    ) -> Self {
        Self {
            root_module_name: self.root_module_name,
            recovery: self.recovery.clone(),
            module_name: self.module_name,
            type_names: self.type_names,
            type_arities: self.type_arities,
            canonical_type_names: self.canonical_type_names,
            classes: self.classes,
            enums: self.enums,
            functions: self.functions,
            constants: self.constants,
            extern_functions: self.extern_functions,
            opaque_handles: self.opaque_handles,
            traits: self.traits,
            trait_impls: self.trait_impls,
            imported_modules: self.imported_modules,
            module_registry: self.module_registry,
            current_return_type: self.current_return_type.clone(),
            type_params,
            type_param_bounds,
            implicit_borrowed_params: self.implicit_borrowed_params.clone(),
            params_hiding_modules: Rc::clone(&self.params_hiding_modules),
            active_match_borrow_places: self.active_match_borrow_places.clone(),
            mutable_iteration_places: self.mutable_iteration_places.clone(),
            loop_exits: self.loop_exits.clone(),
            rng_clone_obligations: self.rng_clone_obligations.clone(),
            array_equality_obligations: self.array_equality_obligations.clone(),
            expr_result_entries: self.expr_result_entries.clone(),
            local_return_moves: self.local_return_moves.clone(),
            closure_owner: self.closure_owner.clone(),
            closure_infos: self.closure_infos.clone(),
            comprehension_infos: self.comprehension_infos.clone(),
            union_injections: self.union_injections.clone(),
            narrowed_reads: self.narrowed_reads.clone(),
            type_param_calls: self.type_param_calls.clone(),
            suppress_narrowing: self.suppress_narrowing.clone(),
            inferred_branch_hint: self.inferred_branch_hint.clone(),
            in_spec: self.in_spec.clone(),
            recursion_measure: self.recursion_measure.clone(),
            mutated_captures: self.mutated_captures.clone(),
            index_place_read: self.index_place_read.clone(),
            index_owned_read: self.index_owned_read.clone(),
            index_borrowed_reads: self.index_borrowed_reads.clone(),
            expr_typing_depth: self.expr_typing_depth.clone(),
            bound_span_calls: self.bound_span_calls.clone(),
            with_task_group_call: self.with_task_group_call.clone(),
        }
    }

    fn with_module_name(&self, module_name: &'a str) -> Self {
        Self {
            root_module_name: self.root_module_name,
            recovery: self.recovery.clone(),
            module_name,
            type_names: self.type_names,
            type_arities: self.type_arities,
            canonical_type_names: self.canonical_type_names,
            classes: self.classes,
            enums: self.enums,
            functions: self.functions,
            constants: self.constants,
            extern_functions: self.extern_functions,
            opaque_handles: self.opaque_handles,
            traits: self.traits,
            trait_impls: self.trait_impls,
            imported_modules: self.imported_modules,
            module_registry: self.module_registry,
            current_return_type: self.current_return_type.clone(),
            type_params: self.type_params.clone(),
            type_param_bounds: self.type_param_bounds.clone(),
            implicit_borrowed_params: self.implicit_borrowed_params.clone(),
            params_hiding_modules: Rc::clone(&self.params_hiding_modules),
            active_match_borrow_places: self.active_match_borrow_places.clone(),
            mutable_iteration_places: self.mutable_iteration_places.clone(),
            loop_exits: self.loop_exits.clone(),
            rng_clone_obligations: self.rng_clone_obligations.clone(),
            array_equality_obligations: self.array_equality_obligations.clone(),
            expr_result_entries: self.expr_result_entries.clone(),
            local_return_moves: self.local_return_moves.clone(),
            closure_owner: self.closure_owner.clone(),
            closure_infos: self.closure_infos.clone(),
            comprehension_infos: self.comprehension_infos.clone(),
            union_injections: self.union_injections.clone(),
            narrowed_reads: self.narrowed_reads.clone(),
            type_param_calls: self.type_param_calls.clone(),
            suppress_narrowing: self.suppress_narrowing.clone(),
            inferred_branch_hint: self.inferred_branch_hint.clone(),
            in_spec: self.in_spec.clone(),
            recursion_measure: self.recursion_measure.clone(),
            mutated_captures: self.mutated_captures.clone(),
            index_place_read: self.index_place_read.clone(),
            index_owned_read: self.index_owned_read.clone(),
            index_borrowed_reads: self.index_borrowed_reads.clone(),
            expr_typing_depth: self.expr_typing_depth.clone(),
            bound_span_calls: self.bound_span_calls.clone(),
            with_task_group_call: self.with_task_group_call.clone(),
        }
    }

    fn with_rng_clone_obligation_sink(&self, sink: Rc<RefCell<BTreeSet<String>>>) -> Self {
        Self {
            root_module_name: self.root_module_name,
            recovery: self.recovery.clone(),
            module_name: self.module_name,
            type_names: self.type_names,
            type_arities: self.type_arities,
            canonical_type_names: self.canonical_type_names,
            classes: self.classes,
            enums: self.enums,
            functions: self.functions,
            constants: self.constants,
            extern_functions: self.extern_functions,
            opaque_handles: self.opaque_handles,
            traits: self.traits,
            trait_impls: self.trait_impls,
            imported_modules: self.imported_modules,
            module_registry: self.module_registry,
            current_return_type: self.current_return_type.clone(),
            type_params: self.type_params.clone(),
            type_param_bounds: self.type_param_bounds.clone(),
            implicit_borrowed_params: self.implicit_borrowed_params.clone(),
            params_hiding_modules: Rc::clone(&self.params_hiding_modules),
            active_match_borrow_places: self.active_match_borrow_places.clone(),
            mutable_iteration_places: self.mutable_iteration_places.clone(),
            loop_exits: self.loop_exits.clone(),
            rng_clone_obligations: sink,
            array_equality_obligations: self.array_equality_obligations.clone(),
            expr_result_entries: self.expr_result_entries.clone(),
            local_return_moves: self.local_return_moves.clone(),
            closure_owner: self.closure_owner.clone(),
            closure_infos: self.closure_infos.clone(),
            comprehension_infos: self.comprehension_infos.clone(),
            union_injections: self.union_injections.clone(),
            narrowed_reads: self.narrowed_reads.clone(),
            type_param_calls: self.type_param_calls.clone(),
            suppress_narrowing: self.suppress_narrowing.clone(),
            inferred_branch_hint: self.inferred_branch_hint.clone(),
            in_spec: self.in_spec.clone(),
            recursion_measure: self.recursion_measure.clone(),
            mutated_captures: self.mutated_captures.clone(),
            index_place_read: self.index_place_read.clone(),
            index_owned_read: self.index_owned_read.clone(),
            index_borrowed_reads: self.index_borrowed_reads.clone(),
            expr_typing_depth: self.expr_typing_depth.clone(),
            bound_span_calls: self.bound_span_calls.clone(),
            with_task_group_call: self.with_task_group_call.clone(),
        }
    }

    fn with_array_equality_obligation_sink(&self, sink: Rc<RefCell<BTreeSet<String>>>) -> Self {
        let mut checker = self.with_module_name(self.module_name);
        checker.array_equality_obligations = sink;
        checker
    }

    /// Whether this checker is checking a class initializer's body.
    fn checks_initializer(&self) -> bool {
        self.local_return_moves.is_none()
            && matches!(
                &self.closure_owner,
                ClosureOwner::ClassMethod { method_name, .. } if method_name == INITIALIZER_NAME
            )
    }

    fn with_closure_owner(mut self, owner: ClosureOwner) -> Self {
        self.closure_owner = owner;
        self
    }

    fn with_implicit_param_borrows(
        mut self,
        params: &[Param],
        param_types: &[Type],
        param_passings: &[ReceiverKind],
    ) -> Self {
        self.implicit_borrowed_params = params
            .iter()
            .zip(param_types)
            .zip(param_passings)
            .filter(|((param, _), passing)| {
                param.mode == ParamMode::Default && **passing == ReceiverKind::Borrow
            })
            .map(|((param, ty), _)| (param.name.clone(), ty.clone()))
            .collect();
        self.params_hiding_modules = Rc::new(RefCell::new(
            params
                .iter()
                .filter(|param| self.visible_modules().contains_key(&param.name))
                .map(|param| param.name.clone())
                .collect(),
        ));
        self
    }

    fn peel_specialization<'b>(&self, expr: &'b Expr) -> (&'b Expr, Option<&'b [TypeRef]>) {
        match &expr.kind {
            ExprKind::Group(inner) => self.peel_specialization(inner),
            ExprKind::Specialize { expr, type_args } => {
                (grouped_expr(expr), Some(type_args.as_slice()))
            }
            _ => (expr, None),
        }
    }

    /// The explicit type arguments spelled by an index expression such as
    /// `f[T]` or `f[T, U]` outside call position.
    fn explicit_type_args_from_index(&self, index: &Expr) -> Result<Vec<Type>> {
        let type_arg_exprs = match &index.kind {
            ExprKind::Tuple(elements) => elements.as_slice(),
            _ => std::slice::from_ref(index),
        };
        let type_refs = type_arg_exprs
            .iter()
            .map(Self::spawn_type_ref_from_expr)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                Diagnostic::at(index.span, "function specialization expects type arguments")
            })?;
        self.lower_explicit_type_args(&type_refs)
    }

    fn lower_explicit_type_args(&self, type_args: &[TypeRef]) -> Result<Vec<Type>> {
        type_args
            .iter()
            .map(|type_arg| {
                let lowered = lower_type(
                    type_arg,
                    self.type_names,
                    self.type_arities,
                    self.canonical_type_names,
                    &self.type_params,
                )?;
                types::reject_span_type(&lowered, type_arg.span, "a type argument")?;
                Ok(lowered)
            })
            .collect()
    }

    fn explicit_type_substitutions(
        &self,
        type_params: &[String],
        type_args: &[TypeRef],
        span: crate::diag::Span,
        callee_name: &str,
    ) -> Result<HashMap<String, Type>> {
        let lowered = self.lower_explicit_type_args(type_args)?;
        if lowered.len() != type_params.len() {
            return Err(Diagnostic::at(
                span,
                format!(
                    "{} expects {} type argument{}, found {}",
                    callee_name,
                    type_params.len(),
                    if type_params.len() == 1 { "" } else { "s" },
                    lowered.len()
                ),
            ));
        }
        Ok(substitutions_from_decl_type_args(type_params, &lowered))
    }

    fn validate_integer_literal(
        &self,
        value: u128,
        target_ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        let Some(bounds) = integer_type_bounds(target_ty) else {
            return Ok(());
        };
        if !IntegerValue::from_literal(value).fits_bounds(bounds) {
            return Err(Diagnostic::at(
                span,
                format!(
                    "integer literal `{}` does not fit in `{}`",
                    value, target_ty
                ),
            ));
        }
        Ok(())
    }

    fn validate_negative_integer_literal(
        &self,
        value: u128,
        target_ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        let Some(bounds) = integer_type_bounds(target_ty) else {
            return Ok(());
        };
        let Some(negative) = IntegerValue::from_literal(value).checked_neg() else {
            return Err(Diagnostic::at(
                span,
                format!(
                    "integer literal `-{}` does not fit in `{}`",
                    value, target_ty
                ),
            ));
        };
        if !negative.fits_bounds(bounds) {
            return Err(Diagnostic::at(
                span,
                format!(
                    "integer literal `-{}` does not fit in `{}`",
                    value, target_ty
                ),
            ));
        }
        Ok(())
    }

    fn validate_float_context_integer_literal(
        &self,
        value: u128,
        negative: bool,
        target_ty: &Type,
        span: crate::diag::Span,
    ) -> Result<()> {
        let integer = IntegerValue::from_literal(value);
        let exactly_representable = match target_ty {
            Type::Named(name, args) if args.is_empty() && name == "float32" => {
                integer.to_exact_f32().is_some()
            }
            Type::Named(name, args) if args.is_empty() && name == "float64" => {
                integer.to_exact_f64().is_some()
            }
            _ => return Ok(()),
        };
        if exactly_representable {
            return Ok(());
        }

        let rendered_value = if negative {
            format!("-{}", value)
        } else {
            value.to_string()
        };
        Err(Diagnostic::coded_at(
            "AU2002",
            span,
            format!(
                "integer literal `{}` cannot be represented exactly as `{}`; write an explicit float spelling such as `{}.0` or use `.to_float()` when rounding is intended",
                rendered_value, target_ty, rendered_value
            ),
        ))
    }

    /// The stable place an `is None` test may refine: a local, parameter,
    /// receiver, or view root reached through fixed fields and literal tuple
    /// positions. Indexed elements, calls, and temporaries produce no fact.
    fn narrowable_place(&self, expr: &Expr) -> Option<PlacePath> {
        match &expr.kind {
            ExprKind::Name(name) => Some(PlacePath::root(name.clone())),
            ExprKind::Group(inner) => self.narrowable_place(inner),
            ExprKind::Member { object, field } => {
                Some(self.narrowable_place(object)?.with_field(field.clone()))
            }
            ExprKind::Index { object, index } => match &index.kind {
                ExprKind::Int(position) => Some(
                    self.narrowable_place(object)?
                        .with_tuple(usize::try_from(*position).ok()?),
                ),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether every position of `path` is a tuple's. A list element is
    /// spelled the same way, and names another value once the list changes.
    fn is_stable_place(
        &self,
        path: &PlacePath,
        span: crate::diag::Span,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<bool> {
        for (depth, projection) in path.projections.0.iter().enumerate() {
            if matches!(projection, PlaceProjection::Tuple(_)) {
                let prefix = path.prefix(depth);
                let collection = match Self::proven_member_at(&prefix, locals) {
                    Some(member) => Some(member),
                    None => self.place_path_type(&prefix, locals, span)?,
                };
                if !matches!(collection, Some(Type::Tuple(_))) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn narrowed_member_type(&self, members: &[Type]) -> Type {
        if let [single] = members {
            return single.clone();
        }
        Type::normalize_union(
            members.to_vec(),
            self.module_name,
            self.canonical_type_names,
        )
        .unwrap_or_else(|_| members[0].clone())
    }

    /// The refined type of a place on the current path when a fact proves a
    /// single member. Facts that leave several members keep the declared
    /// union as the value type (the runtime value still carries every tag)
    /// and only sharpen match coverage.
    fn narrowed_type_at(
        &self,
        path: &PlacePath,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<Type> {
        if self.suppress_narrowing.get() {
            return None;
        }
        Self::proven_member_at(path, locals)
    }

    /// The single member a live fact proves for a place. An enclosing
    /// object of a field or tuple position uses it even where the place
    /// itself is read as its declared union, because the path reaches that
    /// place only through the proven payload.
    fn proven_member_at(path: &PlacePath, locals: &HashMap<String, LocalBinding>) -> Option<Type> {
        let fact = locals.get(&path.root)?.narrowed.get(&path.projections)?;
        match fact.members.as_slice() {
            [single] => Some(single.clone()),
            _ => None,
        }
    }

    /// The innermost enclosing place of `path` that a live fact narrows to
    /// one member: the union whose proven payload the path passes through.
    fn narrowed_enclosing_union(
        path: &PlacePath,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<PlacePath> {
        (0..path.projections.0.len())
            .rev()
            .map(|depth| PlacePath {
                root: path.root.clone(),
                projections: ProjectionPath(path.projections.0[..depth].to_vec()),
            })
            .find(|prefix| Self::proven_member_at(prefix, locals).is_some())
    }

    /// Records a single-member read of the written `place` for the lowering,
    /// which replaces the union place by its payload projection at that
    /// expression.
    fn record_narrowed_read(
        &self,
        span: crate::diag::Span,
        place: String,
        declared: &Type,
        member: &Type,
    ) {
        let Type::Union(union) = declared else {
            return;
        };
        let Some(member_index) = union
            .members
            .iter()
            .position(|candidate| candidate == member)
        else {
            return;
        };
        self.narrowed_reads.borrow_mut().insert(
            NarrowedReadId {
                module_name: self.module_name.to_owned(),
                line: span.line,
                column: span.column,
                place,
            },
            NarrowedRead {
                union_type: declared.clone(),
                member_type: member.clone(),
                member_index,
            },
        );
    }

    /// The scrutinee type a match must cover: a fact that leaves several
    /// members shrinks the declared union to those members.
    fn narrowed_scrutinee_type(
        &self,
        scrutinee: &Expr,
        declared: Type,
        locals: &HashMap<String, LocalBinding>,
    ) -> Type {
        if !matches!(declared, Type::Union(_)) {
            return declared;
        }
        let Some(path) = self.narrowable_place(scrutinee) else {
            return declared;
        };
        let Some(fact) = locals
            .get(&path.root)
            .and_then(|binding| binding.narrowed.get(&path.projections))
        else {
            return declared;
        };
        if fact.members.len() < 2 {
            return declared;
        }
        self.narrowed_member_type(&fact.members)
    }

    /// The members a place may hold before a test: its live fact, or the
    /// declared union members, or `None` alone for a unit-typed place.
    fn current_narrowing_members(
        &self,
        place: &Expr,
        path: &PlacePath,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<Option<Vec<Type>>> {
        if let Some(fact) = locals
            .get(&path.root)
            .and_then(|binding| binding.narrowed.get(&path.projections))
        {
            return Ok(Some(fact.members.clone()));
        }
        let mut scratch = locals.clone();
        self.suppress_narrowing.set(true);
        let declared = self.type_of_expr(place, &mut scratch);
        self.suppress_narrowing.set(false);
        Ok(match declared? {
            Type::Union(union) => Some(union.members.clone()),
            Type::Unit => Some(vec![Type::Unit]),
            _ => None,
        })
    }

    /// The refinements a condition establishes on its true and false edges
    /// (ADR-0052 A4): `is None` tests on stable places, `not`, and
    /// short-circuit `and` / `or`. Other conditions establish nothing.
    fn condition_narrowing(
        &self,
        condition: &Expr,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<(NarrowingFacts, NarrowingFacts)> {
        match &condition.kind {
            ExprKind::Group(inner) => self.condition_narrowing(inner, locals),
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                let (when_true, when_false) = self.condition_narrowing(inner, locals)?;
                Ok((when_false, when_true))
            }
            ExprKind::IsNone {
                value,
                negated,
                operator_span,
            } => {
                let Some(path) = self.narrowable_place(value) else {
                    return Ok((Vec::new(), Vec::new()));
                };
                if !self.is_stable_place(&path, value.span, locals)? {
                    return Ok((Vec::new(), Vec::new()));
                }
                let Some(members) = self.current_narrowing_members(value, &path, locals)? else {
                    return Ok((Vec::new(), Vec::new()));
                };
                let (absent, present): (Vec<Type>, Vec<Type>) = members
                    .into_iter()
                    .partition(|member| matches!(member, Type::Unit));
                let fact = |members: Vec<Type>| -> NarrowingFacts {
                    if members.is_empty() {
                        Vec::new()
                    } else {
                        vec![(path.clone(), members, *operator_span)]
                    }
                };
                if absent.is_empty() {
                    // A place that cannot hold `None`: a constant test.
                    return Ok((Vec::new(), Vec::new()));
                }
                let (is_none, is_present) = (fact(absent), fact(present));
                Ok(if *negated {
                    (is_present, is_none)
                } else {
                    (is_none, is_present)
                })
            }
            ExprKind::Binary { op, left, right } if matches!(op, BinaryOp::And | BinaryOp::Or) => {
                let (left_true, left_false) = self.condition_narrowing(left, locals)?;
                let mut right_locals = locals.clone();
                let under = if *op == BinaryOp::And {
                    &left_true
                } else {
                    &left_false
                };
                self.apply_narrowing(under, &mut right_locals);
                let (right_true, right_false) = self.condition_narrowing(right, &right_locals)?;
                Ok(if *op == BinaryOp::And {
                    (
                        Self::concat_narrowing(&left_true, &right_true),
                        Self::join_narrowing(
                            &left_false,
                            &Self::concat_narrowing(&left_true, &right_false),
                        ),
                    )
                } else {
                    (
                        Self::join_narrowing(
                            &left_true,
                            &Self::concat_narrowing(&left_false, &right_true),
                        ),
                        Self::concat_narrowing(&left_false, &right_false),
                    )
                })
            }
            _ => Ok((Vec::new(), Vec::new())),
        }
    }

    /// `locals` as the code that runs when `condition` is `outcome` sees them.
    fn locals_after_test<'l>(
        &self,
        condition: &Expr,
        outcome: bool,
        locals: &'l HashMap<String, LocalBinding>,
    ) -> Result<std::borrow::Cow<'l, HashMap<String, LocalBinding>>> {
        let (when_true, when_false) = self.condition_narrowing(condition, locals)?;
        let facts = if outcome { when_true } else { when_false };
        if facts.is_empty() {
            return Ok(std::borrow::Cow::Borrowed(locals));
        }
        let mut narrowed = locals.clone();
        self.apply_narrowing(&facts, &mut narrowed);
        Ok(std::borrow::Cow::Owned(narrowed))
    }

    /// Facts that hold when both alternatives are possible: only places
    /// refined on both sides survive, with the union of their member sets.
    fn join_narrowing(left: &NarrowingFacts, right: &NarrowingFacts) -> NarrowingFacts {
        left.iter()
            .filter_map(|(path, members, span)| {
                let (_, other, _) = right.iter().find(|(candidate, _, _)| candidate == path)?;
                let mut merged = members.clone();
                for member in other {
                    if !merged.contains(member) {
                        merged.push(member.clone());
                    }
                }
                Some((path.clone(), merged, *span))
            })
            .collect()
    }

    /// Facts that hold in sequence: later refinements replace earlier ones
    /// for the same place.
    fn concat_narrowing(first: &NarrowingFacts, second: &NarrowingFacts) -> NarrowingFacts {
        let mut facts = first
            .iter()
            .filter(|(path, _, _)| !second.iter().any(|(candidate, _, _)| candidate == path))
            .cloned()
            .collect::<Vec<_>>();
        facts.extend(second.iter().cloned());
        facts
    }

    fn apply_narrowing(&self, facts: &NarrowingFacts, locals: &mut HashMap<String, LocalBinding>) {
        for (path, members, tested_at) in facts {
            let Some(binding) = locals.get_mut(&path.root) else {
                continue;
            };
            if binding
                .borrow_origin
                .as_deref()
                .is_some_and(|origin| origin.starts_with("module state `"))
            {
                continue;
            }
            // A later operand of the same condition may have changed the place
            // after this test read it.
            if binding
                .stale_narrowing
                .get(&path.projections)
                .is_some_and(|stale| stale.tested_at == *tested_at)
            {
                continue;
            }
            binding.stale_narrowing.remove(&path.projections);
            binding.narrowed.insert(
                path.projections.clone(),
                NarrowedFact {
                    members: members.clone(),
                    tested_at: *tested_at,
                },
            );
        }
    }

    /// Forgets every fact overlapping a place that was just assigned, moved,
    /// or exposed to mutation, remembering it for AU2014. A fact on a strict
    /// ancestor survives: a place below a narrowed union is reached through
    /// its proven payload, so writing it cannot change the member.
    fn invalidate_narrowing(
        &self,
        place: &PlacePath,
        invalidated_at: crate::diag::Span,
        operation: &'static str,
        locals: &mut HashMap<String, LocalBinding>,
    ) {
        // A write through a view changes the place the view borrows, so the
        // facts recorded on that source place go stale too.
        let canonical = self.canonicalize_view_place(place.clone(), locals);
        if canonical != *place {
            self.invalidate_narrowing_at(&canonical, invalidated_at, operation, locals);
        }
        self.invalidate_narrowing_at(place, invalidated_at, operation, locals);
    }

    fn invalidate_narrowing_at(
        &self,
        place: &PlacePath,
        invalidated_at: crate::diag::Span,
        operation: &'static str,
        locals: &mut HashMap<String, LocalBinding>,
    ) {
        let Some(binding) = locals.get_mut(&place.root) else {
            return;
        };
        let stale = binding
            .narrowed
            .iter()
            .filter(|(projection, _)| {
                projection.overlaps(&place.projections)
                    && !(place.projections.0.len() > projection.0.len()
                        && place.projections.is_descendant_of_or_equal(projection))
            })
            .map(|(projection, fact)| (projection.clone(), fact.tested_at))
            .collect::<Vec<_>>();
        for (projection, tested_at) in stale {
            binding.narrowed.remove(&projection);
            binding.stale_narrowing.insert(
                projection,
                StaleNarrowing {
                    tested_at,
                    invalidated_at,
                    operation,
                },
            );
        }
    }

    /// AU2014: a member use through a place whose refinement was invalidated
    /// after the test, without a live loan conflict.
    fn reject_stale_narrowing(
        &self,
        path: &PlacePath,
        span: crate::diag::Span,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<()> {
        let Some(binding) = locals.get(&path.root) else {
            return Ok(());
        };
        if binding.narrowed.contains_key(&path.projections) {
            return Ok(());
        }
        let Some((_, stale)) = binding
            .stale_narrowing
            .iter()
            .find(|(projection, _)| projection.overlaps(&path.projections))
        else {
            return Ok(());
        };
        Err(Diagnostic::coded_at(
            "AU2014",
            span,
            format!(
                "narrowing of `{path}` no longer applies after {}; test the current value again",
                stale.operation
            ),
        )
        .with_secondary(stale.tested_at, "narrowed by this test")
        .with_secondary(stale.invalidated_at, "invalidated here"))
    }

    /// Loop-header refinements that the body itself can invalidate must not
    /// be assumed on later iterations: the header paths whose facts did not
    /// survive one pass are removed from the header before the guard and the
    /// body are checked again. A `while` guard's own facts are not header
    /// facts; the guard re-establishes them before every iteration.
    fn narrowing_killed_by_body(
        entry: &HashMap<String, LocalBinding>,
        after: &HashMap<String, LocalBinding>,
    ) -> Vec<PlacePath> {
        let mut killed = Vec::new();
        for (name, binding) in entry {
            for (projection, fact) in &binding.narrowed {
                // The body may end with another fact about the same place.
                let survives = after
                    .get(name)
                    .and_then(|binding| binding.narrowed.get(projection))
                    .is_some_and(|left| fact.still_holds_in(left));
                if !survives {
                    killed.push(PlacePath {
                        root: name.clone(),
                        projections: projection.clone(),
                    });
                }
            }
        }
        killed
    }

    /// The facts that hold after an operand that may not have run: those from
    /// before it that it left alone. `after` is the binding as the operand
    /// left it, and what the operand invalidated stays recorded there.
    fn keep_facts_after_branch(before: &LocalBinding, after: &mut LocalBinding) {
        let mut stale = before.stale_narrowing.clone();
        for (projection, entry) in &after.stale_narrowing {
            stale.insert(projection.clone(), entry.clone());
        }
        let ended = std::mem::take(&mut after.narrowed);
        after.narrowed = before
            .narrowed
            .iter()
            .filter(|(projection, fact)| {
                ended
                    .get(projection)
                    .is_some_and(|left| fact.still_holds_in(left))
            })
            .map(|(projection, fact)| (projection.clone(), fact.clone()))
            .collect();
        after.stale_narrowing = stale;
    }

    /// The place of `target` and its enclosing places that live facts narrow
    /// to one member. An assignment reaches its target through them once its
    /// value is complete, so the value may not end those facts.
    fn proven_unions_around(
        target: &PlacePath,
        locals: &HashMap<String, LocalBinding>,
    ) -> Vec<PlacePath> {
        (0..=target.projections.0.len())
            .map(|depth| target.prefix(depth))
            .filter(|prefix| Self::proven_member_at(prefix, locals).is_some())
            .collect()
    }

    fn reject_target_facts_ended_by_value(
        &self,
        proven: &[PlacePath],
        span: crate::diag::Span,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<()> {
        for path in proven {
            if Self::proven_member_at(path, locals).is_none() {
                self.reject_stale_narrowing(path, span, locals)?;
            }
        }
        Ok(())
    }

    fn forget_narrowing(paths: &[PlacePath], locals: &mut HashMap<String, LocalBinding>) {
        for path in paths {
            if let Some(binding) = locals.get_mut(&path.root) {
                binding.narrowed.remove(&path.projections);
            }
        }
    }

    fn merge_control_flow_moves(
        &self,
        locals: &mut HashMap<String, LocalBinding>,
        branch_states: &[&HashMap<String, LocalBinding>],
    ) {
        let binding_names = locals.keys().cloned().collect::<Vec<_>>();
        for name in binding_names {
            let moved = branch_states.iter().any(|state| {
                state
                    .get(&name)
                    .map(|binding| binding.moved)
                    .unwrap_or(false)
            });
            let merged_ty = branch_states
                .iter()
                .filter_map(|state| state.get(&name))
                .map(|binding| binding.ty.clone())
                .next();
            if let Some(binding) = locals.get_mut(&name) {
                if let Some(merged_ty) = merged_ty {
                    binding.ty = merged_ty;
                }
                binding.moved = moved;
                binding.moved_at = branch_states.iter().find_map(|state| {
                    state
                        .get(&name)
                        .filter(|binding| binding.moved)
                        .and_then(|binding| binding.moved_at)
                });
                binding.moved_fields = branch_states
                    .iter()
                    .filter_map(|state| state.get(&name))
                    .flat_map(|binding| {
                        binding
                            .moved_fields
                            .iter()
                            .map(|(path, span)| (path.clone(), *span))
                    })
                    .collect();
                binding.stale_match_borrow_place = branch_states.iter().find_map(|state| {
                    state
                        .get(&name)
                        .and_then(|binding| binding.stale_match_borrow_place.clone())
                });
                // A refinement survives a join only when every reachable path
                // carries it; the surviving fact holds the union of members.
                let mut merged_facts = BTreeMap::new();
                if let Some(first) = branch_states.first().and_then(|state| state.get(&name)) {
                    for (projection, fact) in &first.narrowed {
                        let mut members = fact.members.clone();
                        let mut on_every_path = true;
                        for state in &branch_states[1..] {
                            match state
                                .get(&name)
                                .and_then(|binding| binding.narrowed.get(projection))
                            {
                                Some(other) => {
                                    for member in &other.members {
                                        if !members.contains(member) {
                                            members.push(member.clone());
                                        }
                                    }
                                }
                                None => {
                                    on_every_path = false;
                                    break;
                                }
                            }
                        }
                        if on_every_path {
                            merged_facts.insert(
                                projection.clone(),
                                NarrowedFact {
                                    members,
                                    tested_at: fact.tested_at,
                                },
                            );
                        }
                    }
                }
                if !branch_states.is_empty() {
                    binding.narrowed = merged_facts;
                    binding.stale_narrowing = branch_states
                        .iter()
                        .filter_map(|state| state.get(&name))
                        .flat_map(|state| state.stale_narrowing.clone())
                        .collect();
                }
            }
        }
    }

    fn const_bool_value(&self, expr: &Expr) -> Option<bool> {
        match &expr.kind {
            ExprKind::Bool(value) => Some(*value),
            ExprKind::Group(inner) => self.const_bool_value(inner),
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => self.const_bool_value(inner).map(|value| !value),
            _ => None,
        }
    }

    /// Checks a loop body and returns the states at its `break` and
    /// `continue` statements next to the body's own flow.
    fn check_loop_body(
        &self,
        loop_span: crate::diag::Span,
        body: &[Stmt],
        locals: &mut HashMap<String, LocalBinding>,
        return_type: &Type,
        loop_depth: usize,
        allow_return: bool,
    ) -> Result<(BlockFlow, LoopExits)> {
        self.loop_exits.borrow_mut().push(LoopExits {
            start: Some(loop_span),
            ..LoopExits::default()
        });
        let checked = self.check_block(body, locals, return_type, loop_depth, allow_return);
        let exits = self.loop_exits.borrow_mut().pop().unwrap_or_default();
        Ok((checked?, exits))
    }

    /// A `continue` starts the next iteration, so a move before it is
    /// loop-carried. A `break` reaches the statement after the loop, so its
    /// moves join the state there.
    fn apply_loop_exits(
        &self,
        entry: &HashMap<String, LocalBinding>,
        exits: &LoopExits,
        loop_kind: &str,
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        for state in &exits.continues {
            self.reject_loop_carried_moves(entry, state, loop_kind, span)?;
        }
        if !exits.breaks.is_empty() {
            let baseline = locals.clone();
            let states = std::iter::once(&baseline)
                .chain(exits.breaks.iter())
                .collect::<Vec<_>>();
            self.merge_control_flow_moves(locals, &states);
        }
        Ok(())
    }

    fn reject_loop_carried_moves(
        &self,
        locals: &HashMap<String, LocalBinding>,
        body_locals: &HashMap<String, LocalBinding>,
        loop_kind: &str,
        span: crate::diag::Span,
    ) -> Result<()> {
        for (name, binding) in locals {
            if self.is_copy_type(&binding.ty) {
                continue;
            }
            let Some(body_binding) = body_locals.get(name) else {
                continue;
            };
            if !binding.moved && body_binding.moved {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "`{}` loop body moves `{}` and may execute more than once",
                        loop_kind, name
                    ),
                ));
            }
            if body_binding
                .moved_fields
                .keys()
                .any(|field| !binding.moved_fields.contains_key(field))
            {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "`{}` loop body partially moves `{}` and may execute more than once",
                        loop_kind, name
                    ),
                ));
            }
        }
        Ok(())
    }

    fn check_function(&self, function_info: &FunctionInfo) -> Result<()> {
        self.check_function_with(function_info, false)
    }

    /// Checks only the contract of a bodyless declaration.
    fn check_function_contracts(&self, function_info: &FunctionInfo) -> Result<()> {
        self.check_function_with(function_info, true)
    }

    fn check_function_with(
        &self,
        function_info: &FunctionInfo,
        contracts_only: bool,
    ) -> Result<()> {
        crate::machine_attributes::check_function(function_info)?;
        let function = &function_info.decl;
        self.validate_view_return_contract(function)?;
        let type_param_scope = type_param_scope(&function.type_params);
        let type_param_bounds = lower_trait_bounds(
            &function.type_param_bounds,
            self.traits,
            self.type_names,
            self.type_arities,
            self.canonical_type_names,
            &type_param_scope,
        )?;
        let return_type = lower_type(
            &function.return_type,
            self.type_names,
            self.type_arities,
            self.canonical_type_names,
            &type_param_scope,
        )?;
        if function.export.is_some() {
            validate_exported_function(function, &function_info.signature, &return_type)?;
        }
        let checker = self
            .with_type_params(type_param_scope.clone(), type_param_bounds)
            .with_return_type(return_type.clone())
            .with_closure_owner(ClosureOwner::Function(function.name.clone()))
            .with_implicit_param_borrows(
                &function.params,
                &function_info.signature.params,
                &function_info.signature.param_passings,
            );
        checker.check_param_defaults(
            &function.params,
            &type_param_scope,
            None,
            true,
            "function",
        )?;
        let mut locals = HashMap::new();
        checker.seed_module_scope(&mut locals);
        checker.seed_imported_modules(&mut locals);
        for ((param, ty), passing) in function
            .params
            .iter()
            .zip(function_info.signature.params.iter())
            .zip(function_info.signature.param_passings.iter().copied())
        {
            locals.insert(
                param.name.clone(),
                LocalBinding {
                    ty: ty.clone(),
                    assignable: false,
                    mutable_place: passing == ReceiverKind::BorrowMut,
                    managed_resource: false,
                    passing,
                    borrow_origin: (passing != ReceiverKind::Value).then(|| param.name.clone()),
                    borrowed_at: (passing != ReceiverKind::Value).then_some(param.span),
                    match_borrow_place: None,
                    stale_match_borrow_place: None,
                    shared_match_scrutinee: None,
                    moved: false,
                    moved_at: None,
                    moved_fields: BTreeMap::new(),
                    frozen_places: BTreeMap::new(),
                    shared_match_places: BTreeMap::new(),
                    local_function: None,
                    captured: false,
                    view: None,
                    closure_loans: Vec::new(),
                    narrowed: BTreeMap::new(),
                    stale_narrowing: BTreeMap::new(),
                },
            );
        }

        if function.spec {
            *checker.recursion_measure.borrow_mut() = None;
            return checker.check_spec_function(function, &mut locals, &return_type);
        }
        if function.lemma {
            return checker.check_lemma(function, &mut locals, &return_type);
        }
        checker.report(checker.check_contracts(function, &locals, &return_type))?;
        if contracts_only {
            return Ok(());
        }
        let flow = checker.check_block(&function.body, &mut locals, &return_type, 0, true)?;
        if function
            .machine
            .as_ref()
            .is_some_and(|attrs| attrs.naked.is_some())
        {
            return Ok(());
        }
        if return_type != Type::Unit && flow != BlockFlow::AlwaysReturns {
            return Err(Diagnostic::at(
                function.span,
                format!("function `{}` is missing a return", function.name),
            ));
        }

        Ok(())
    }

    fn check_method(&self, class_decl: &ClassDecl, method_info: &MethodInfo) -> Result<()> {
        let method = &method_info.decl;
        self.validate_view_return_contract(method)?;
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
        let method_type_param_scope =
            merged_type_param_scope(&class_type_param_scope, &method.type_params);
        let class_type_param_bounds = self
            .classes
            .get(&class_decl.name)
            .map(|class_info| class_info.type_param_bounds.clone())
            .unwrap_or_default();
        let type_param_bounds = merge_trait_bounds(
            &class_type_param_bounds,
            &lower_trait_bounds_with_self(
                &method.type_param_bounds,
                self.traits,
                self.type_names,
                self.type_arities,
                self.canonical_type_names,
                &method_type_param_scope,
                Some(&class_self_type),
            )?,
        );
        let return_type = lower_type_with_self(
            &method.return_type,
            self.type_names,
            self.type_arities,
            self.canonical_type_names,
            &method_type_param_scope,
            Some(&class_self_type),
        )?;
        let checker = self
            .with_type_params(method_type_param_scope.clone(), type_param_bounds)
            .with_return_type(return_type.clone())
            .with_closure_owner(ClosureOwner::ClassMethod {
                class_name: class_decl.name.clone(),
                method_name: method.name.clone(),
            })
            .with_implicit_param_borrows(
                &method.params,
                &method_info.signature.params,
                &method_info.signature.param_passings,
            );
        checker.check_param_defaults(
            &method.params,
            &method_type_param_scope,
            Some(&class_self_type),
            true,
            "method",
        )?;
        let mut locals = HashMap::new();
        checker.seed_module_scope(&mut locals);
        checker.seed_imported_modules(&mut locals);
        let initializer = method.name == INITIALIZER_NAME;
        if initializer {
            init::check_initializer_definite_initialization(class_decl, method)?;
        }
        // Inside `__init__`, `self` is the object under construction: definite
        // initialization governs which fields are readable, and the checker
        // otherwise treats it as an exclusive place it may not move.
        let receiver = if initializer {
            Some(ReceiverKind::BorrowMut)
        } else {
            method.receiver
        };
        if let Some(receiver_kind) = receiver {
            locals.insert(
                "self".to_string(),
                LocalBinding {
                    ty: Type::Named(
                        class_decl.name.clone(),
                        class_decl
                            .type_params
                            .iter()
                            .cloned()
                            .map(Type::TypeParam)
                            .collect(),
                    ),
                    assignable: false,
                    mutable_place: receiver_kind == ReceiverKind::BorrowMut,
                    managed_resource: false,
                    passing: receiver_kind,
                    borrow_origin: (receiver_kind != ReceiverKind::Value)
                        .then(|| "self".to_string()),
                    borrowed_at: (receiver_kind != ReceiverKind::Value).then_some(method.span),
                    match_borrow_place: None,
                    stale_match_borrow_place: None,
                    shared_match_scrutinee: None,
                    moved: false,
                    moved_at: None,
                    moved_fields: BTreeMap::new(),
                    frozen_places: BTreeMap::new(),
                    shared_match_places: BTreeMap::new(),
                    local_function: None,
                    captured: false,
                    view: None,
                    closure_loans: Vec::new(),
                    narrowed: BTreeMap::new(),
                    stale_narrowing: BTreeMap::new(),
                },
            );
        }
        for ((param, ty), passing) in method
            .params
            .iter()
            .zip(method_info.signature.params.iter())
            .zip(method_info.signature.param_passings.iter().copied())
        {
            locals.insert(
                param.name.clone(),
                LocalBinding {
                    ty: ty.clone(),
                    assignable: false,
                    mutable_place: passing == ReceiverKind::BorrowMut,
                    managed_resource: false,
                    passing,
                    borrow_origin: (passing != ReceiverKind::Value).then(|| param.name.clone()),
                    borrowed_at: (passing != ReceiverKind::Value).then_some(param.span),
                    match_borrow_place: None,
                    stale_match_borrow_place: None,
                    shared_match_scrutinee: None,
                    moved: false,
                    moved_at: None,
                    moved_fields: BTreeMap::new(),
                    frozen_places: BTreeMap::new(),
                    shared_match_places: BTreeMap::new(),
                    local_function: None,
                    captured: false,
                    view: None,
                    closure_loans: Vec::new(),
                    narrowed: BTreeMap::new(),
                    stale_narrowing: BTreeMap::new(),
                },
            );
        }

        if method.spec {
            *checker.recursion_measure.borrow_mut() = None;
            return checker.check_spec_function(method, &mut locals, &return_type);
        }
        checker.report(checker.check_contracts(method, &locals, &return_type))?;
        let flow = checker.check_block(&method.body, &mut locals, &return_type, 0, true)?;
        if return_type != Type::Unit && flow != BlockFlow::AlwaysReturns {
            return Err(Diagnostic::at(
                method.span,
                format!("method `{}` is missing a return", method.name),
            ));
        }

        Ok(())
    }

    fn check_top_level(&self, body: &[Stmt]) -> Result<()> {
        let mut locals = HashMap::new();
        self.seed_module_scope(&mut locals);
        self.check_block(body, &mut locals, &Type::Unit, 0, false)?;
        Ok(())
    }

    /// Recognizes the compiler-known `for` iterable forms `enumerate(xs)` and
    /// `zip(xs, ys)`. A user definition of either name shadows the loop form.
    fn loop_form<'e>(&self, iterable: &'e Expr) -> Result<Option<LoopForm<'e>>> {
        let ExprKind::Call { callee, args } = &iterable.kind else {
            return Ok(None);
        };
        let ExprKind::Name(name) = &callee.kind else {
            return Ok(None);
        };
        let kind = match name.as_str() {
            "enumerate" => LoopFormKind::Enumerate,
            "zip" => LoopFormKind::Zip,
            _ => return Ok(None),
        };
        if self.functions.contains_key(name)
            || self.resolve_class_info(name).is_some()
            || self.resolve_enum_info(name).is_some()
        {
            return Ok(None);
        }
        // `enumerate` also takes an optional `start`, second or by name.
        let (args, start) = match (kind, args.as_slice()) {
            (LoopFormKind::Enumerate, [iterable, start])
                if iterable.name.is_none()
                    && matches!(start.name.as_deref(), None | Some("start")) =>
            {
                (std::slice::from_ref(iterable), Some(&start.value))
            }
            _ => (args.as_slice(), None),
        };
        let arity = kind.arity();
        if args.len() != arity {
            return Err(Diagnostic::coded_at(
                "AU2004",
                iterable.span,
                format!(
                    "`{}` takes {} iterable{}, found {}",
                    name,
                    arity,
                    if arity == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
        }
        if let Some(named) = args.iter().find(|argument| argument.name.is_some()) {
            return Err(Diagnostic::coded_at(
                "AU2004",
                named.span,
                format!("`{}` takes positional iterables only", name),
            ));
        }
        Ok(Some(LoopForm {
            kind,
            name: kind.name(),
            span: iterable.span,
            iterables: args.iter().map(|argument| &argument.value).collect(),
            start,
        }))
    }

    /// Checks `enumerate`'s `start`, which must widen to `int64` as a
    /// `range` bound does.
    fn check_loop_form_start(
        &self,
        form: &LoopForm<'_>,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        if let Some(start) = form.start {
            self.check_index_domain_type(start, start.span, "`enumerate` start", locals)?;
        }
        Ok(())
    }

    /// Checks `for ... in enumerate(xs):` and `for ... in zip(xs, ys):`. Both
    /// iterate index-addressable collections in lockstep over the bare-loop
    /// borrow default, so neither accepts an ownership modifier.
    fn check_lockstep_for(
        &self,
        for_stmt: &crate::ast::ForStmt,
        form: LoopForm<'_>,
        locals: &mut HashMap<String, LocalBinding>,
        return_type: &Type,
        loop_depth: usize,
        allow_return: bool,
    ) -> Result<()> {
        if for_stmt.borrow_mode.is_some() {
            return Err(Diagnostic::coded_at(
                "AU3002",
                for_stmt.span,
                format!(
                    "`{}` iterates over the bare-loop shared default; write `for ... in {}(...):` without an ownership modifier",
                    form.name, form.name
                ),
            ));
        }

        let mut element_types = Vec::with_capacity(form.iterables.len() + 1);
        if form.kind == LoopFormKind::Enumerate {
            element_types.push(Type::named("int64"));
        }
        let mut any_non_copy = false;
        let mut iterator_operands = 0;
        let mut pipelines = Vec::new();
        for iterable in &form.iterables {
            let iterable_ty = self.type_of_expr(iterable, locals)?;
            if self.iterator_item_type(&iterable_ty).is_none()
                && self.implements_into_iterator(&iterable_ty)
            {
                return Err(self.discover_into_iterator_source(iterable.span, &iterable_ty));
            }
            if let Some(item_ty) = self.iterator_item_type(&iterable_ty) {
                iterator_operands += 1;
                pipelines.push(self.pipeline_of(iterable, &iterable_ty, locals));
                element_types.push(item_ty);
                continue;
            }
            let Some(element_ty) = lockstep_element_type(&iterable_ty) else {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    iterable.span,
                    format!(
                        "`{}` requires a `list[T]` or `set[T]` iterable, found `{}`",
                        form.name, iterable_ty
                    ),
                )
                .with_help(
                    "these loop forms read collections by position; iterate a `Range` or `Queue[T]` with the bare `for` form",
                ));
            };
            any_non_copy = any_non_copy || !self.is_copy_type(&element_ty);
            element_types.push(element_ty);
        }

        self.check_loop_form_start(&form, locals)?;
        let binding_ty = Type::Tuple(element_types);
        if iterator_operands > 0 {
            if iterator_operands != form.iterables.len() {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    form.span,
                    "`zip` cannot pair a collection with an iterator",
                )
                .with_help(
                    "zip two iterators, or call `.collect()` on the iterator to zip two lists",
                ));
            }
            // The loop consumes each iterator and owns every item it
            // yields; the rewrite spells it with the iterators' `next`.
            let mut body_locals = locals.clone();
            self.bind_target(
                &for_stmt.target,
                &binding_ty,
                ReceiverKind::Value,
                false,
                &mut body_locals,
                "loop",
            )?;
            self.check_loop_clauses(&for_stmt.contracts, ALL_LOOP_CLAUSES, &body_locals, true)?;
            self.check_block(
                &for_stmt.body,
                &mut body_locals,
                return_type,
                loop_depth + 1,
                allow_return,
            )?;
            iterator_loops::discover_lockstep_loop(self.module_name, for_stmt.span, pipelines);
            return Ok(());
        }
        let binding_passing = if any_non_copy {
            ReceiverKind::Borrow
        } else {
            ReceiverKind::Value
        };

        let mut body_locals = locals.clone();
        for iterable in &form.iterables {
            if let Some(place) = self.borrowed_iterable_place(iterable, locals)? {
                let root = place.root.clone();
                if let Some(binding) = body_locals.get_mut(&root) {
                    if place.is_root() {
                        binding.assignable = false;
                        binding.mutable_place = false;
                        if binding.passing == ReceiverKind::Value {
                            binding.passing = ReceiverKind::Borrow;
                            binding.borrow_origin = Some(root);
                        }
                    }
                    binding.frozen_places.insert(place.clone(), iterable.span);
                }
            }
        }

        self.bind_target(
            &for_stmt.target,
            &binding_ty,
            binding_passing,
            false,
            &mut body_locals,
            "loop",
        )?;
        self.check_loop_clauses(&for_stmt.contracts, ALL_LOOP_CLAUSES, &body_locals, true)?;
        let (_, loop_exits) = self.check_loop_body(
            for_stmt.span,
            &for_stmt.body,
            &mut body_locals,
            return_type,
            loop_depth + 1,
            allow_return,
        )?;
        self.reject_loop_carried_moves(locals, &body_locals, "for", for_stmt.span)?;
        let entry_locals = locals.clone();
        self.merge_control_flow_moves(locals, &[&entry_locals, &body_locals]);
        self.apply_loop_exits(&entry_locals, &loop_exits, "for", for_stmt.span, locals)?;
        Ok(())
    }

    /// Establish one comprehension clause with the exact same iterable and
    /// target rules as an ordinary bare `for` loop. The returned scope keeps
    /// every place-backed source frozen through all following filters,
    /// clauses, and output evaluation.
    fn bind_comprehension_clause(
        &self,
        clause: &ComprehensionClause,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<(HashMap<String, LocalBinding>, ComprehensionClauseInfo)> {
        self.reject_mutable_returned_view_value(&clause.iterable, locals, false)?;
        let (binding_type, binding_passing, receive_owned, sources) = if let Some(form) =
            self.loop_form(&clause.iterable)?
        {
            let mut element_types = Vec::with_capacity(form.iterables.len() + 1);
            if form.kind == LoopFormKind::Enumerate {
                element_types.push(Type::named("int64"));
            }
            let mut any_non_copy = false;
            for iterable in &form.iterables {
                let iterable_ty = self.type_of_expr(iterable, locals)?;
                if self.iterator_item_type(&iterable_ty).is_none()
                    && self.implements_into_iterator(&iterable_ty)
                {
                    return Err(self.discover_into_iterator_source(iterable.span, &iterable_ty));
                }
                // A user iterator operand is collected into a list first.
                let element_ty = match lockstep_element_type(&iterable_ty) {
                    Some(element_ty) => element_ty,
                    None => match self.iterator_item_type(&iterable_ty) {
                        Some(item_ty) => {
                            iterator_loops::discover_comprehension_source(
                                self.module_name,
                                iterable.span,
                            );
                            item_ty
                        }
                        None => {
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                iterable.span,
                                format!(
                                    "`{}` requires a `list[T]` or `set[T]` iterable, found `{}`",
                                    form.name, iterable_ty
                                ),
                            )
                            .with_help(
                                "these comprehension forms read collections by position; use a plain clause for a `Range` or `Queue[T]`",
                            ));
                        }
                    },
                };
                any_non_copy = any_non_copy || !self.is_copy_type(&element_ty);
                element_types.push(element_ty);
            }
            self.check_loop_form_start(&form, locals)?;
            (
                Type::Tuple(element_types),
                if any_non_copy {
                    ReceiverKind::Borrow
                } else {
                    ReceiverKind::Value
                },
                false,
                form.iterables,
            )
        } else {
            let iterable_ty = span_as_list_type(self.type_of_expr(&clause.iterable, locals)?);
            let (binding_type, binding_passing, receive_owned) = match &iterable_ty {
                    Type::Named(name, _) if name == "Range" => {
                        (Type::named("int64"), ReceiverKind::Value, false)
                    }
                    Type::Named(name, args) if name == "Queue" && args.len() == 1 => {
                        (args[0].clone(), ReceiverKind::Value, true)
                    }
                    Type::Named(name, args)
                        if matches!(name.as_str(), "list" | "set") && args.len() == 1 =>
                    {
                        let element_ty = args[0].clone();
                        let passing = if self.is_copy_type(&element_ty) {
                            ReceiverKind::Value
                        } else {
                            ReceiverKind::Borrow
                        };
                        (element_ty, passing, false)
                    }
                    _ if self.iterator_item_type(&iterable_ty).is_none()
                        && self.implements_into_iterator(&iterable_ty) =>
                    {
                        return Err(self
                            .discover_into_iterator_source(clause.iterable.span, &iterable_ty));
                    }
                    _ if self.iterator_item_type(&iterable_ty).is_some() => {
                        // The rewrite collects the source into a list first;
                        // until then the clause binds owned items.
                        iterator_loops::discover_comprehension_source(
                            self.module_name,
                            clause.iterable.span,
                        );
                        let item_ty = self
                            .iterator_item_type(&iterable_ty)
                            .expect("the guard found an item type");
                        let passing = if self.is_copy_type(&item_ty) {
                            ReceiverKind::Value
                        } else {
                            ReceiverKind::Borrow
                        };
                        (item_ty, passing, false)
                    }
                    _ => {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            clause.iterable.span,
                            format!(
                                "comprehension iteration requires a `Range`, `Queue[T]`, `list[T]`, or `set[T]` iterable, found `{iterable_ty}`"
                            ),
                        ))
                    }
                };
            (
                binding_type,
                binding_passing,
                receive_owned,
                vec![&clause.iterable],
            )
        };

        let mut clause_locals = locals.clone();
        if !receive_owned {
            for source in sources {
                if let Some(place) = self.borrowed_iterable_place(source, locals)? {
                    let root = place.root.clone();
                    if let Some(binding) = clause_locals.get_mut(&root) {
                        if place.is_root() {
                            binding.assignable = false;
                            binding.mutable_place = false;
                            if binding.passing == ReceiverKind::Value {
                                binding.passing = ReceiverKind::Borrow;
                                binding.borrow_origin = Some(root);
                            }
                        }
                        binding.frozen_places.insert(place, source.span);
                    }
                }
            }
        }
        self.bind_target(
            &clause.target,
            &binding_type,
            binding_passing,
            false,
            &mut clause_locals,
            "comprehension",
        )?;
        Ok((
            clause_locals,
            ComprehensionClauseInfo {
                binding_type,
                receive_owned,
            },
        ))
    }

    fn type_comprehension_clauses(
        &self,
        output: &ComprehensionOutput,
        clauses: &[ComprehensionClause],
        clause_index: usize,
        locals: &mut HashMap<String, LocalBinding>,
        expected_output: &[Type],
        clause_infos: &mut Vec<ComprehensionClauseInfo>,
    ) -> Result<Vec<Type>> {
        let clause = clauses.get(clause_index).ok_or_else(|| {
            Diagnostic::new("internal error: comprehension has no iteration clause")
        })?;
        // Evaluation of this iterable happens before entering its own repeated
        // body. In a nested clause it is still part of the surrounding
        // clause's body, so the outer loop-carried-move check sees it.
        let (mut bound_locals, clause_info) = self.bind_comprehension_clause(clause, locals)?;
        let loop_baseline = locals.clone();
        clause_infos.push(clause_info);
        let outer_clauses = clause_infos.len();

        // The body is checked again without the facts it ends, as the body
        // of a `for` statement is.
        let (result_types, body_locals) = loop {
            let mut body_locals = bound_locals.clone();
            let result_types = self.type_comprehension_body(
                output,
                clauses,
                clause_index,
                &mut body_locals,
                expected_output,
                clause_infos,
            )?;
            let killed = Self::narrowing_killed_by_body(&bound_locals, &body_locals);
            if killed.is_empty() {
                break (result_types, body_locals);
            }
            Self::forget_narrowing(&killed, &mut bound_locals);
            clause_infos.truncate(outer_clauses);
        };

        self.reject_loop_carried_moves(&loop_baseline, &body_locals, "comprehension", clause.span)?;
        self.merge_control_flow_moves(locals, &[&loop_baseline, &body_locals]);
        Ok(result_types)
    }

    /// The filters and the output of one comprehension clause, with every
    /// clause nested in it.
    fn type_comprehension_body(
        &self,
        output: &ComprehensionOutput,
        clauses: &[ComprehensionClause],
        clause_index: usize,
        body_locals: &mut HashMap<String, LocalBinding>,
        expected_output: &[Type],
        clause_infos: &mut Vec<ComprehensionClauseInfo>,
    ) -> Result<Vec<Type>> {
        let clause = &clauses[clause_index];
        for filter in &clause.filters {
            self.reject_mutable_returned_view_value(filter, body_locals, false)?;
            let filter_ty =
                self.type_of_expr_hint(filter, body_locals, Some(&Type::named("bool")))?;
            if filter_ty != Type::named("bool") {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    filter.span,
                    format!("comprehension filter must have type `bool`, found `{filter_ty}`"),
                ));
            }
            self.consume_direct_read_expr(filter, body_locals)?;
        }
        // `trigger=` terms (ADR-0243) are pure terms over the bound names
        // that only the verifier reads.
        if !clause.triggers.is_empty() {
            self.check_triggers(clause, body_locals)?;
        }

        let result_types = if clause_index + 1 < clauses.len() {
            self.type_comprehension_clauses(
                output,
                clauses,
                clause_index + 1,
                body_locals,
                expected_output,
                clause_infos,
            )?
        } else {
            let mut check_output = |value: &Expr,
                                    expected: Option<&Type>,
                                    label: &str|
             -> Result<Type> {
                self.reject_mutable_returned_view_value(value, body_locals, false)?;
                // A comprehension always stores each produced value into a
                // fresh owned collection. This transfer happens even when the
                // collection itself is immediately observed through shared
                // access.
                let actual = match self.type_expr_consuming_result(value, body_locals, expected) {
                    Ok(actual) => actual,
                    Err(mut diagnostic)
                        if diagnostic.code == "AU3002"
                            && diagnostic.message.starts_with("cannot move") =>
                    {
                        let clone_supported = !diagnostic.edits.is_empty();
                        diagnostic.help.clear();
                        diagnostic.help.push(if clone_supported {
                                "comprehensions store owned values; call `.clone()` on this shared value, or use an explicit consuming loop when the source should be transferred"
                                    .to_string()
                            } else {
                                "comprehensions store owned values and cannot transfer this shared non-cloneable value; receive an owned value from a `Queue`, or use an explicit consuming loop"
                                    .to_string()
                            });
                        return Err(diagnostic);
                    }
                    Err(diagnostic) => return Err(diagnostic),
                };
                if type_contains_closure_value(&actual) {
                    return Err(Diagnostic::coded_at(
                            "AU2002",
                            value.span,
                            "capturing closures cannot be stored in collection literals in this language version",
                        )
                        .with_help(
                            "keep the closure in an immutable local and call it directly, or use a named function or capture-free lambda",
                        ));
                }
                if let Some(expected) = expected {
                    if actual != *expected {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            value.span,
                            format!("{label} has type `{actual}`, expected `{expected}`"),
                        ));
                    }
                    Ok(expected.clone())
                } else {
                    Ok(actual)
                }
            };
            match output {
                ComprehensionOutput::List(value) => vec![check_output(
                    value,
                    expected_output.first(),
                    "list comprehension result",
                )?],
                ComprehensionOutput::Set(value) => vec![check_output(
                    value,
                    expected_output.first(),
                    "set comprehension result",
                )?],
                ComprehensionOutput::Map { key, value } => vec![
                    check_output(key, expected_output.first(), "map comprehension key")?,
                    check_output(value, expected_output.get(1), "map comprehension value")?,
                ],
                ComprehensionOutput::Generator(_) => {
                    unreachable!(
                        "generator expressions are rewritten before their clauses are typed"
                    )
                }
            }
        };
        Ok(result_types)
    }

    /// Checks an f-string part whose format specification is built when
    /// the program runs. Its value is a number, `str`, or `bool`, whose
    /// rendering the run-time spec can change; a spec that does not suit
    /// the value stops the program.
    fn check_dynamic_format_part(
        &self,
        value: &Expr,
        spec: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        let value_type = self.type_of_expr(value, locals)?;
        reject_rendered_span(&value_type, value.span)?;
        let formattable = is_numeric_type(&value_type)
            || matches!(&value_type, Type::Named(name, args)
                if args.is_empty() && matches!(name.as_str(), "str" | "bool"));
        if !formattable {
            return Err(Diagnostic::coded_at(
                "AU2233",
                value.span,
                format!(
                    "a format specification with replacement fields needs a number, `str`, or `bool` value, found `{value_type}`"
                ),
            )
            .with_help("write a fixed specification, or format the value with `str(...)` first"));
        }
        self.type_of_expr(spec, locals)?;
        Ok(())
    }

    fn type_of_comprehension(
        &self,
        output: &ComprehensionOutput,
        clauses: &[ComprehensionClause],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if let ComprehensionOutput::Generator(element) = output {
            return Err(self.discover_generator_expression(element, clauses, span, locals)?);
        }
        let expected_output = match (output, expected) {
            (ComprehensionOutput::List(_), Some(Type::Named(name, args)))
                if name == "list" && args.len() == 1 =>
            {
                args.clone()
            }
            (ComprehensionOutput::Set(_), Some(Type::Named(name, args)))
                if name == "set" && args.len() == 1 =>
            {
                args.clone()
            }
            (ComprehensionOutput::Map { .. }, Some(Type::Named(name, args)))
                if name == "dict" && args.len() == 2 =>
            {
                args.clone()
            }
            _ => Vec::new(),
        };
        let mut clause_infos = Vec::with_capacity(clauses.len());
        let output_types = self.type_comprehension_clauses(
            output,
            clauses,
            0,
            locals,
            &expected_output,
            &mut clause_infos,
        )?;
        let result_type = match output {
            ComprehensionOutput::List(_) => {
                Type::Named("list".to_string(), vec![output_types[0].clone()])
            }
            ComprehensionOutput::Set(_) => {
                self.require_array_equality_eligible(
                    &output_types[0],
                    format!("cannot use `{}` as a set element", output_types[0]),
                    span,
                )?;
                Type::Named("set".to_string(), vec![output_types[0].clone()])
            }
            ComprehensionOutput::Map { .. } => {
                self.require_array_equality_eligible(
                    &output_types[0],
                    format!("cannot use `{}` as a dict key", output_types[0]),
                    span,
                )?;
                Type::Named(
                    "dict".to_string(),
                    vec![output_types[0].clone(), output_types[1].clone()],
                )
            }
            ComprehensionOutput::Generator(_) => {
                unreachable!("generator expressions are rewritten before they are typed")
            }
        };
        let id = ComprehensionId::new(self.module_name, self.closure_owner.clone(), span);
        self.comprehension_infos.borrow_mut().insert(
            id.clone(),
            ComprehensionInfo {
                id,
                result_type: result_type.clone(),
                clauses: clause_infos,
            },
        );
        Ok(result_type)
    }

    fn bind_target(
        &self,
        target: &crate::ast::BindingTarget,
        ty: &Type,
        passing: ReceiverKind,
        mutable_place: bool,
        locals: &mut HashMap<String, LocalBinding>,
        context: &str,
    ) -> Result<()> {
        match target {
            crate::ast::BindingTarget::Name { name, span } => {
                if locals.contains_key(name) {
                    return Err(Diagnostic::at(
                        *span,
                        format!(
                            "{} binding `{}` would shadow an existing name",
                            context, name
                        ),
                    ));
                }
                let leaf_passing = if passing == ReceiverKind::BorrowMut {
                    ReceiverKind::BorrowMut
                } else if self.is_copy_type(ty) {
                    ReceiverKind::Value
                } else {
                    passing
                };
                locals.insert(
                    name.clone(),
                    LocalBinding {
                        ty: ty.clone(),
                        assignable: false,
                        mutable_place: mutable_place
                            && (leaf_passing == ReceiverKind::BorrowMut
                                || passing == ReceiverKind::Value),
                        managed_resource: false,
                        passing: leaf_passing,
                        borrow_origin: None,
                        borrowed_at: (leaf_passing != ReceiverKind::Value).then_some(*span),
                        match_borrow_place: None,
                        stale_match_borrow_place: None,
                        shared_match_scrutinee: None,
                        moved: false,
                        moved_at: None,
                        moved_fields: BTreeMap::new(),
                        frozen_places: BTreeMap::new(),
                        shared_match_places: BTreeMap::new(),
                        local_function: None,
                        captured: false,
                        view: None,
                        closure_loans: Vec::new(),
                        narrowed: BTreeMap::new(),
                        stale_narrowing: BTreeMap::new(),
                    },
                );
                Ok(())
            }
            crate::ast::BindingTarget::Tuple { elements, span } => {
                if passing == ReceiverKind::BorrowMut {
                    return Err(Diagnostic::coded_at(
                        "AU3002",
                        *span,
                        "`mut` tuple targets are not supported; bind the tuple to one mutable name and update its elements explicitly",
                    ));
                }
                let Type::Tuple(element_types) = ty else {
                    return Err(Diagnostic::at(
                        *span,
                        format!("tuple binding requires a tuple value, found `{}`", ty),
                    ));
                };
                let is_rest = elements
                    .iter()
                    .map(BindingTarget::is_rest)
                    .collect::<Vec<_>>();
                let Some(ranges) = crate::ast::rest_element_ranges(&is_rest, element_types.len())
                else {
                    if is_rest.contains(&true) {
                        return Err(Diagnostic::coded_at(
                            "AU2041",
                            *span,
                            format!(
                                "tuple binding has {} element{} besides its rest target but the value has only {} position{}",
                                elements.len() - 1,
                                if elements.len() == 2 { "" } else { "s" },
                                element_types.len(),
                                if element_types.len() == 1 { "" } else { "s" },
                            ),
                        ));
                    }
                    return Err(Diagnostic::at(
                        *span,
                        format!(
                            "tuple binding has {} elements but the value has {}",
                            elements.len(),
                            element_types.len()
                        ),
                    ));
                };
                for (element, range) in elements.iter().zip(ranges) {
                    match element {
                        BindingTarget::Rest { name, .. } if name == "_" => {}
                        BindingTarget::Rest { name, span } => {
                            if range.is_empty() {
                                return Err(rest_covers_no_positions(*span, name));
                            }
                            let rest_ty = Type::Tuple(element_types[range].to_vec());
                            self.bind_target(
                                &BindingTarget::Name {
                                    name: name.clone(),
                                    span: *span,
                                },
                                &rest_ty,
                                passing,
                                mutable_place,
                                locals,
                                context,
                            )?;
                        }
                        _ => self.bind_target(
                            element,
                            &element_types[range.start],
                            passing,
                            mutable_place,
                            locals,
                            context,
                        )?,
                    }
                }
                Ok(())
            }
            BindingTarget::Rest { .. } => unreachable!("the parser rejects a lone rest target"),
        }
    }

    fn check_destructure(
        &self,
        destructure: &crate::ast::DestructureStmt,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        let value_ty = self.type_of_expr(&destructure.value, locals)?;
        self.reject_owned_view_value(&destructure.value, locals, "a destructured owned value")?;
        let mut candidate = locals.clone();
        self.bind_target(
            &destructure.target,
            &value_ty,
            ReceiverKind::Value,
            false,
            &mut candidate,
            "tuple",
        )?;
        self.consume_value_expr(&destructure.value, locals)?;
        self.bind_target(
            &destructure.target,
            &value_ty,
            ReceiverKind::Value,
            false,
            locals,
            "tuple",
        )
    }

    fn check_statements(
        &self,
        body: &[Stmt],
        locals: &mut HashMap<String, LocalBinding>,
        return_type: &Type,
        loop_depth: usize,
        allow_return: bool,
        mut cursor: Option<&mut diagnostics::Cursor>,
    ) -> Result<BlockFlow> {
        let mut flow = BlockFlow::FallsThrough;
        let mut diverges = false;

        for (stmt_index, stmt) in body.iter().enumerate() {
            if let Some(cursor) = &mut cursor {
                cursor.save(stmt_index, locals);
            }
            self.expire_views_before(statement_span(stmt), locals);
            // `ghost` code, which only the verifier reads, may use `spec def`s.
            let _ghost_spec = is_ghost_stmt(stmt).then(|| SpecScope::enter(&self.in_spec));
            match stmt {
                Stmt::Assign(assign) => {
                    if matches!(&assign.target, AssignTarget::Name(name) if crate::parser::is_ghost_name(name))
                    {
                        self.check_ghost_use(&assign.value, locals, "a `ghost` value")?;
                    }
                    let transferred_closure_loans = match &assign.target {
                        AssignTarget::Name(target)
                            if grouped_name(&assign.value)
                                .is_some_and(|source| target != source) =>
                        {
                            let source = grouped_name(&assign.value)
                                .expect("guarded grouped closure move")
                                .to_string();
                            locals
                                .get(&source)
                                .filter(|binding| !binding.closure_loans.is_empty())
                                .map(|binding| (source, binding.closure_loans.clone()))
                        }
                        _ => None,
                    };
                    self.check_assign(assign, locals)?;
                    let assigned_value = grouped_expr(&assign.value);
                    if let (
                        AssignTarget::Name(binding_name),
                        ExprKind::Lambda {
                            captures: Some(_), ..
                        },
                    ) = (&assign.target, &assigned_value.kind)
                    {
                        let id = ClosureId::new(
                            self.module_name,
                            self.closure_owner.clone(),
                            assigned_value.span,
                        );
                        let info = self.closure_infos.borrow().get(&id).cloned();
                        if let Some(info) = info {
                            let last_use = body
                                .iter()
                                .skip(stmt_index + 1)
                                .rev()
                                .find_map(|stmt| {
                                    last_name_reference_span_in_stmt(stmt, binding_name)
                                })
                                .unwrap_or(assign.span);
                            let mut loans = Vec::new();
                            for capture in info.captures.iter().filter(|capture| {
                                matches!(
                                    capture.mode,
                                    ClosureCaptureMode::SharedView
                                        | ClosureCaptureMode::MutableView
                                )
                            }) {
                                let kind = if capture.mode == ClosureCaptureMode::MutableView {
                                    crate::ast::ViewKind::Mutable
                                } else {
                                    crate::ast::ViewKind::Shared
                                };
                                let source = self.canonicalize_view_place(
                                    PlacePath::root(capture.name.clone()),
                                    locals,
                                );
                                let parent = locals
                                    .get(&capture.name)
                                    .and_then(|binding| binding.view.as_ref())
                                    .map(|_| capture.name.as_str());
                                self.ensure_view_loan_available(
                                    &source,
                                    kind,
                                    parent,
                                    capture.span,
                                    locals,
                                )?;
                                let ancestors = self.view_ancestor_names(parent, locals);
                                loans.push(ViewBinding {
                                    kind,
                                    source,
                                    parent: parent.map(str::to_string),
                                    ancestors,
                                    created_at: capture.span,
                                    last_use,
                                });
                            }
                            if let Some(binding) = locals.get_mut(binding_name) {
                                binding.closure_loans = loans;
                            }
                        }
                    } else if let (
                        AssignTarget::Name(binding_name),
                        Some((source_name, mut loans)),
                    ) = (&assign.target, transferred_closure_loans)
                    {
                        let last_use = body
                            .iter()
                            .skip(stmt_index + 1)
                            .rev()
                            .find_map(|stmt| last_name_reference_span_in_stmt(stmt, binding_name))
                            .unwrap_or(assign.span);
                        for loan in &mut loans {
                            loan.last_use = last_use;
                        }
                        if let Some(source) = locals.get_mut(&source_name) {
                            source.closure_loans.clear();
                        }
                        if let Some(binding) = locals.get_mut(binding_name) {
                            binding.closure_loans = loans;
                        }
                    }
                }
                Stmt::View(view) => {
                    if let ExprKind::Call { .. } = grouped_expr(&view.source).kind {
                        self.bound_span_calls
                            .borrow_mut()
                            .push(grouped_expr(&view.source).span);
                    }
                    if locals.contains_key(&view.name) {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            view.span,
                            format!("view binding `{}` would shadow an existing name", view.name),
                        ));
                    }
                    // `view name = items[a:b]` is a range loan of `items`:
                    // the view's source is the sliced place and its pointee
                    // is `Span[T]` (ADR-0061, B1).
                    let range_endpoints = match &grouped_expr(&view.source).kind {
                        ExprKind::Slice {
                            object, start, end, ..
                        } => Some((&**object, start.as_deref(), end.as_deref())),
                        _ => None,
                    };
                    let view_source = range_endpoints
                        .map(|(object, _, _)| object)
                        .unwrap_or(&view.source);
                    self.reject_state_loan(view_source, locals)?;
                    self.reject_property_place(view_source, "viewed", locals)?;
                    let syntactic_place = self.borrow_call_place(view_source);
                    let direct_parent = syntactic_place.as_ref().and_then(|place| {
                        locals
                            .get(&place.root)
                            .is_some_and(|binding| binding.view.is_some())
                            .then(|| place.root.clone())
                    });
                    let source_place = self.view_place(view_source, locals)?.ok_or_else(|| {
                        Diagnostic::coded_at(
                            "AU3004",
                            view_source.span,
                            "a view source must be an addressable local, parameter, receiver, fixed field, tuple position, or existing view",
                        )
                    })?;
                    // A module constant is a shared value, not a local place,
                    // so it has no loan identity.
                    if locals.get(&source_place.root).is_some_and(|binding| {
                        binding
                            .borrow_origin
                            .as_deref()
                            .is_some_and(|origin| origin.starts_with("module constant "))
                    }) {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            view_source.span,
                            format!(
                                "module constant `{}` cannot be the source of a view; bind it with `mut` or inside a function",
                                source_place.root
                            ),
                        ));
                    }
                    let parent = direct_parent
                        .or_else(|| self.returned_view_call_parent(view_source, locals));
                    let parent_kind = parent.as_deref().and_then(|name| {
                        locals
                            .get(name)
                            .and_then(|binding| binding.view.as_ref())
                            .map(|view| view.kind)
                    });
                    let returned_kind = self.returned_view_call_kind(view_source, locals)?;
                    if range_endpoints.is_some() && returned_kind.is_some() {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            view_source.span,
                            "bind the returned view with `view` before taking a slice view of it",
                        ));
                    }
                    if returned_kind.is_some()
                        && self.selects_returned_view_element(view_source, locals)?
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            view_source.span,
                            "bind the returned view with `view` before taking an element view of it",
                        ));
                    }
                    if let Some(returned_kind) = returned_kind {
                        let requested = if view.mutable {
                            crate::ast::ViewKind::Mutable
                        } else {
                            crate::ast::ViewKind::Shared
                        };
                        if requested != returned_kind {
                            return Err(Diagnostic::coded_at(
                                "AU3010",
                                view.span,
                                "a returned view must initialize a view binding with the same shared or mutable kind",
                            ));
                        }
                    }
                    if view.mutable && parent_kind == Some(crate::ast::ViewKind::Shared) {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            view_source.span,
                            "a shared view cannot be escalated to a mutable view",
                        ));
                    }
                    if view.mutable
                        && parent_kind != Some(crate::ast::ViewKind::Mutable)
                        && returned_kind != Some(crate::ast::ViewKind::Mutable)
                        && !self.is_mutable_place(view_source, locals)?
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            view_source.span,
                            format!("mutable view source `{source_place}` is not mutable"),
                        ));
                    }
                    let ty = if returned_kind.is_some() {
                        self.type_of_expr(view_source, locals)?
                    } else {
                        let type_place = syntactic_place.as_ref().unwrap_or(&source_place);
                        self.place_path_type(type_place, locals, view_source.span)?
                            .ok_or_else(|| {
                                Diagnostic::coded_at(
                                    "AU3004",
                                    view_source.span,
                                    "a view source must have a known stable place type",
                                )
                            })?
                    };
                    let ty = match range_endpoints {
                        None => ty,
                        Some((_, start, end)) => {
                            // A mapped file lends its bytes in place
                            // (ADR-0240). Only a shared view: the bytes of
                            // a read-only map cannot be written, and a
                            // read-write map's writes go through its own
                            // methods.
                            let mapped = mapped_file_type(&ty);
                            if mapped && view.mutable {
                                return Err(Diagnostic::coded_at(
                                    "AU3004",
                                    view.span,
                                    format!("a `{ty}` lends its bytes only to a shared view"),
                                )
                                .with_help("use `view part = map[a:b]`; write a `fs.MmapMut` with `set` or `write_slice`"));
                            }
                            let element = vec_element_type(&ty)
                                .or_else(|| types::span_element_type(&ty))
                                .cloned()
                                .or_else(|| mapped.then(|| Type::named("uint8")))
                                .ok_or_else(|| {
                                    Diagnostic::coded_at(
                                        "AU2003",
                                        view_source.span,
                                        format!("a slice view needs a `list[T]`, `Span[T]`, `fs.Mmap`, or `fs.MmapMut` source, found `{ty}`"),
                                    )
                                    .with_help("slice views cover lists; slicing a `str` or an `Array` in value position makes an owned copy")
                                })?;
                            for endpoint in [start, end].into_iter().flatten() {
                                self.check_slice_endpoint_type(endpoint, locals)?;
                            }
                            Type::Named("Span".to_string(), vec![element])
                        }
                    };
                    let kind = if view.mutable {
                        crate::ast::ViewKind::Mutable
                    } else {
                        crate::ast::ViewKind::Shared
                    };
                    self.ensure_view_loan_available(
                        &source_place,
                        kind,
                        parent.as_deref(),
                        view.span,
                        locals,
                    )?;
                    self.check_viewed_selection(view_source, locals)?;
                    let last_use = body
                        .iter()
                        .skip(stmt_index + 1)
                        .rev()
                        .find_map(|stmt| last_name_reference_span_in_stmt(stmt, &view.name))
                        .unwrap_or(view.span);
                    let passing = if kind == crate::ast::ViewKind::Mutable {
                        ReceiverKind::BorrowMut
                    } else {
                        ReceiverKind::Borrow
                    };
                    let ancestors = self.view_ancestor_names(parent.as_deref(), locals);
                    locals.insert(
                        view.name.clone(),
                        LocalBinding {
                            ty,
                            assignable: view.mutable,
                            mutable_place: view.mutable,
                            managed_resource: false,
                            passing,
                            borrow_origin: Some(source_place.root.clone()),
                            borrowed_at: Some(view.span),
                            match_borrow_place: Some(source_place.clone()),
                            stale_match_borrow_place: None,
                            shared_match_scrutinee: None,
                            moved: false,
                            moved_at: None,
                            moved_fields: BTreeMap::new(),
                            frozen_places: BTreeMap::new(),
                            shared_match_places: BTreeMap::new(),
                            local_function: None,
                            captured: false,
                            view: Some(ViewBinding {
                                kind,
                                source: source_place,
                                parent,
                                ancestors,
                                created_at: view.span,
                                last_use,
                            }),
                            closure_loans: Vec::new(),
                            narrowed: BTreeMap::new(),
                            stale_narrowing: BTreeMap::new(),
                        },
                    );
                }
                Stmt::Destructure(destructure) => self.check_destructure(destructure, locals)?,
                Stmt::Pass(_) => {}
                Stmt::Assert(assert_stmt) => {
                    // A `todo` stub stops the run, so no path continues
                    // past it and the function needs no `return`.
                    if assert_stmt.todo {
                        flow = BlockFlow::AlwaysReturns;
                    }
                    if crate::parser::mentions_ghost(&assert_stmt.condition) {
                        self.check_ghost_use(
                            &assert_stmt.condition,
                            locals,
                            "an `assert` that reads a `ghost` local",
                        )?;
                    } else if assert_stmt.proof_only {
                        self.check_ghost_use(
                            &assert_stmt.condition,
                            locals,
                            "a `calc` chain or an `assert` with `by` hints",
                        )?;
                    }
                    self.check_reveals(&assert_stmt.reveals)?;
                    if let Some(clause) = &assert_stmt.clause {
                        self.check_loop_clauses(
                            std::slice::from_ref(clause.as_ref()),
                            &[ContractKind::Invariant],
                            locals,
                            true,
                        )?;
                    }
                    let condition_ty = self.type_of_expr(&assert_stmt.condition, locals)?;
                    self.reject_mutable_returned_view_value(&assert_stmt.condition, locals, false)?;
                    if condition_ty != Type::named("bool") {
                        return Err(Diagnostic::at(
                            assert_stmt.span,
                            format!(
                                "`assert` condition must have type `bool`, found `{}`",
                                condition_ty
                            ),
                        )
                        .with_help(
                            "Aura has no implicit truthiness; compare the value explicitly, for example `value != 0`",
                        ));
                    }
                    self.consume_direct_read_expr(&assert_stmt.condition, locals)?;

                    if let Some(message) = &assert_stmt.message {
                        let mut message_locals = locals.clone();
                        let message_ty = self.type_of_expr(message, &mut message_locals)?;
                        self.reject_mutable_returned_view_value(
                            message,
                            &mut message_locals,
                            false,
                        )?;
                        if message_ty != Type::named("str") {
                            return Err(Diagnostic::at(
                                assert_stmt.span,
                                format!(
                                    "`assert` message must have type `str`, found `{}`",
                                    message_ty
                                ),
                            ));
                        }
                    }
                    if let Some(hints) = &assert_stmt.by {
                        self.check_proof_hints(hints, locals, return_type, loop_depth)?;
                    }
                }
                Stmt::Expr(stmt) if crate::inline_asm::is_asm(&stmt.expr) => {
                    if self.check_inline_asm(&stmt.expr, locals)? {
                        flow = BlockFlow::AlwaysReturns;
                    }
                }
                Stmt::Expr(expr_stmt) => {
                    self.check_lemma_call_arguments(&expr_stmt.expr, locals)?;
                    let ty = self.type_of_expr(&expr_stmt.expr, locals)?;
                    if !expr_stmt.discarded {
                        reject_unused_result(&expr_stmt.expr, &ty)?;
                    }
                    self.reject_mutable_returned_view_value(&expr_stmt.expr, locals, false)?;
                    self.consume_value_expr(&expr_stmt.expr, locals)?;
                }
                Stmt::Return(return_stmt) => {
                    if !allow_return {
                        return Err(Diagnostic::at(
                            return_stmt.span,
                            "`return` is only allowed inside a function body",
                        ));
                    }
                    let view_contract = self.current_view_return();
                    if let (Some(_), Some(value)) = (return_stmt.view, &return_stmt.value) {
                        if let ExprKind::Call { .. } = grouped_expr(value).kind {
                            self.bound_span_calls
                                .borrow_mut()
                                .push(grouped_expr(value).span);
                        }
                    }
                    if let Some(contract) = view_contract {
                        let expected_kind = if contract.mutable {
                            crate::ast::ViewKind::Mutable
                        } else {
                            crate::ast::ViewKind::Shared
                        };
                        if return_stmt.view != Some(expected_kind) {
                            return Err(Diagnostic::coded_at(
                                "AU3010",
                                return_stmt.span,
                                format!(
                                    "this function must return a {} view from `{}`",
                                    if contract.mutable {
                                        "mutable"
                                    } else {
                                        "shared"
                                    },
                                    contract.origin
                                ),
                            ));
                        }
                        let value = return_stmt.value.as_ref().ok_or_else(|| {
                            Diagnostic::coded_at(
                                "AU3010",
                                return_stmt.span,
                                "a view return requires an addressable source place",
                            )
                        })?;
                        if types::span_element_type(return_type).is_some() {
                            self.check_returned_span(value, contract, locals)?;
                        }
                        // `return view items[a:b]` lends the range of `items`.
                        let value = match &grouped_expr(value).kind {
                            ExprKind::Slice { object, .. } => &**object,
                            _ => value,
                        };
                        let returned = self.view_place(value, locals)?.ok_or_else(|| {
                            Diagnostic::coded_at(
                                "AU3010",
                                value.span,
                                "a returned view must derive from its declared receiver or parameter origin",
                            )
                        })?;
                        let source_kind = self
                            .borrow_call_place(value)
                            .and_then(|place| {
                                locals
                                    .get(&place.root)
                                    .and_then(|binding| binding.view.as_ref())
                                    .map(|view| view.kind)
                            })
                            .or(self.returned_view_call_kind(value, locals)?);
                        if expected_kind == crate::ast::ViewKind::Mutable
                            && source_kind == Some(crate::ast::ViewKind::Shared)
                        {
                            return Err(Diagnostic::coded_at(
                                "AU3010",
                                value.span,
                                "a shared view cannot be returned as a mutable view",
                            ));
                        }
                        if returned.root != contract.origin {
                            return Err(Diagnostic::coded_at(
                                "AU3010",
                                value.span,
                                format!(
                                    "returned view derives from `{}`, but the declaration names origin `{}`",
                                    returned.root, contract.origin
                                ),
                            )
                            .with_secondary(contract.span, "returned-view origin is declared here"));
                        }
                    } else if return_stmt.view.is_some() {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            return_stmt.span,
                            "`return view` requires a matching `-> view ... from source` declaration",
                        ));
                    }
                    if view_contract.is_none()
                        && return_stmt.value.as_ref().is_some_and(|value| {
                            self.returned_view_call_kind(value, locals)
                                .ok()
                                .flatten()
                                .is_some()
                        })
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            return_stmt.span,
                            "a returned view cannot satisfy an ordinary owned return",
                        )
                        .with_help(
                            "declare `-> view T from source` and use `return view ...`, or return an explicit owned clone",
                        ));
                    }
                    // A view return reads a place, not an owned value: like
                    // `view name = items[i]`, it takes the place's type and
                    // never copies the element out.
                    let returned_place = match (&return_stmt.value, return_stmt.view) {
                        (Some(value), Some(_))
                            if self.innermost_collection_element(value, locals)?.is_some() =>
                        {
                            self.view_place(value, locals)?
                        }
                        _ => None,
                    };
                    let place_ty = match (returned_place, &return_stmt.value) {
                        (Some(place), Some(value)) => {
                            self.place_path_type(&place, locals, value.span)?
                        }
                        _ => None,
                    };
                    let returned_range = return_stmt.view.is_some()
                        && return_stmt.value.as_ref().is_some_and(|value| {
                            matches!(grouped_expr(value).kind, ExprKind::Slice { .. })
                        });
                    let returned_whole_list = return_stmt.view.is_some()
                        && types::span_element_type(return_type).is_some()
                        && return_stmt.value.as_ref().is_some_and(|value| {
                            self.type_of_expr_without_move_state(value, locals, None)
                                .is_ok_and(|ty| ty == span_as_list_type(return_type.clone()))
                        });
                    let ty = if returned_range || returned_whole_list {
                        // A slice or a whole list returned as a range.
                        return_type.clone()
                    } else if let Some(place_ty) = place_ty {
                        place_ty
                    } else if let Some(value) = &return_stmt.value {
                        self.type_of_expr_hint(value, locals, Some(return_type))?
                    } else {
                        Type::Unit
                    };
                    if view_contract.is_none() {
                        if let Some(value) = &return_stmt.value {
                            self.reject_owned_view_value(
                                value,
                                locals,
                                "an ordinary owned return",
                            )?;
                        }
                    }
                    if type_contains_loan_closure(&ty) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            return_stmt.span,
                            "a function cannot return a closure containing a live view",
                        )
                        .with_help(
                            "keep the loan-bearing closure in its matching inferred local and call it directly",
                        ));
                    }
                    if &ty != return_type {
                        let mut error = self.with_trait_object_mismatch_help(
                            Diagnostic::at(
                                return_stmt.span,
                                format!(
                                    "return type mismatch: expected `{}`, found `{}`",
                                    return_type, ty
                                ),
                            ),
                            return_type,
                            &ty,
                        );
                        if *return_type == Type::Unit
                            && (is_integer_type(&ty)
                                || is_float_type(&ty)
                                || ty == Type::named("bool")
                                || ty == Type::named("str"))
                        {
                            error.pending_fix =
                                Some(crate::diag::PendingFix::ReturnType(ty.to_string()));
                        }
                        return Err(error);
                    }
                    if view_contract.is_none() {
                        if let Some(value) = &return_stmt.value {
                            self.consume_value_expr(value, locals)?;
                        }
                    }
                    if let Some(moves) = &self.local_return_moves {
                        moves.borrow_mut().extend(
                            locals
                                .iter()
                                .filter(|(_, binding)| {
                                    binding.captured
                                        && (binding.moved || !binding.moved_fields.is_empty())
                                })
                                .map(|(name, _)| name.clone()),
                        );
                    }
                    flow = BlockFlow::AlwaysReturns;
                    break;
                }
                Stmt::If(if_stmt) => {
                    let control_last_uses = locals
                        .keys()
                        .filter_map(|name| {
                            last_name_reference_span_in_stmt(stmt, name)
                                .map(|span| (name.clone(), span))
                        })
                        .collect::<BTreeMap<_, _>>();
                    let mut fallthrough_locals = locals.clone();
                    let mut branch_entry_states = Vec::new();
                    for branch in &if_stmt.branches {
                        self.expire_views_before(branch.condition.span, &mut fallthrough_locals);
                        let condition_ty =
                            self.type_of_expr(&branch.condition, &mut fallthrough_locals)?;
                        self.reject_mutable_returned_view_value(
                            &branch.condition,
                            &mut fallthrough_locals,
                            false,
                        )?;
                        if condition_ty != Type::named("bool") {
                            return Err(Diagnostic::at(
                                branch.span,
                                format!(
                                    "`if` condition must have type `bool`, found `{}`",
                                    condition_ty
                                ),
                            ));
                        }
                        let (when_true, when_false) =
                            self.condition_narrowing(&branch.condition, &fallthrough_locals)?;
                        let mut branch_entry = fallthrough_locals.clone();
                        self.apply_narrowing(&when_true, &mut branch_entry);
                        branch_entry_states.push(branch_entry);
                        self.apply_narrowing(&when_false, &mut fallthrough_locals);
                    }

                    let mut all_return = true;
                    let mut all_leave = true;
                    let mut branch_states = Vec::new();
                    let mut later_branches_reachable = true;
                    for (branch, branch_entry) in
                        if_stmt.branches.iter().zip(branch_entry_states.iter())
                    {
                        let mut branch_locals = branch_entry.clone();
                        self.expire_views_unused_in_branch(
                            &branch.body,
                            &control_last_uses,
                            None,
                            &mut branch_locals,
                        );
                        let branch_flow = self.check_block(
                            &branch.body,
                            &mut branch_locals,
                            return_type,
                            loop_depth,
                            allow_return,
                        )?;
                        let branch_reachable = later_branches_reachable
                            && self.const_bool_value(&branch.condition) != Some(false);
                        if branch_reachable && branch_flow != BlockFlow::AlwaysReturns {
                            all_return = false;
                        }
                        if branch_reachable && branch_flow == BlockFlow::FallsThrough {
                            all_leave = false;
                            branch_states.push(branch_locals);
                        }
                        if later_branches_reachable
                            && self.const_bool_value(&branch.condition) == Some(true)
                        {
                            later_branches_reachable = false;
                        }
                    }

                    let mut else_state = None;
                    if let Some(else_body) = &if_stmt.else_body {
                        let mut else_locals = fallthrough_locals.clone();
                        self.expire_views_unused_in_branch(
                            else_body,
                            &control_last_uses,
                            None,
                            &mut else_locals,
                        );
                        let else_flow = self.check_block(
                            else_body,
                            &mut else_locals,
                            return_type,
                            loop_depth,
                            allow_return,
                        )?;
                        if later_branches_reachable && else_flow != BlockFlow::AlwaysReturns {
                            all_return = false;
                        }
                        if later_branches_reachable && else_flow == BlockFlow::FallsThrough {
                            all_leave = false;
                            else_state = Some(else_locals);
                        }
                    } else if later_branches_reachable {
                        all_return = false;
                        all_leave = false;
                    }

                    if let Some(ref else_locals) = else_state {
                        let states = branch_states
                            .iter()
                            .map(|state| state as &HashMap<String, LocalBinding>)
                            .chain(std::iter::once(
                                else_locals as &HashMap<String, LocalBinding>,
                            ))
                            .collect::<Vec<_>>();
                        self.merge_control_flow_moves(locals, &states);
                    } else {
                        let baseline_locals = fallthrough_locals;
                        let mut states = branch_states
                            .iter()
                            .map(|state| state as &HashMap<String, LocalBinding>)
                            .collect::<Vec<_>>();
                        if later_branches_reachable {
                            states.push(&baseline_locals);
                        }
                        self.merge_control_flow_moves(locals, &states);
                    }

                    if all_return {
                        flow = BlockFlow::AlwaysReturns;
                        break;
                    }
                    if all_leave {
                        diverges = true;
                    }
                }
                Stmt::Match(match_stmt) => {
                    let match_flow = if let Some((collection, copy_element)) =
                        self.lookup_match_collection(match_stmt, locals)?
                    {
                        let desugared =
                            lookup::desugar_lookup_match(match_stmt, collection, copy_element)?;
                        self.check_block(&desugared, locals, return_type, loop_depth, allow_return)?
                    } else {
                        self.reject_mutable_returned_view_value(
                            &match_stmt.scrutinee,
                            locals,
                            false,
                        )?;
                        self.check_match(match_stmt, locals, return_type, loop_depth, allow_return)?
                    };
                    if match_flow == BlockFlow::AlwaysReturns {
                        flow = BlockFlow::AlwaysReturns;
                        break;
                    }
                }
                Stmt::For(for_stmt) => {
                    self.reject_mutable_returned_view_value(&for_stmt.iterable, locals, false)?;
                    if let Some(form) = self.loop_form(&for_stmt.iterable)? {
                        self.check_lockstep_for(
                            for_stmt,
                            form,
                            locals,
                            return_type,
                            loop_depth,
                            allow_return,
                        )?;
                        continue;
                    }
                    // A span iterates its range as the base list's elements.
                    let iterable_ty =
                        span_as_list_type(self.type_of_expr(&for_stmt.iterable, locals)?);
                    if matches!(&iterable_ty, Type::Named(name, _) if name == "Range")
                        && for_stmt.borrow_mode.is_some()
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3004",
                            for_stmt.span,
                            "Range iteration yields copy `int64` values, so ownership modifiers have nothing to modify or transfer; use the bare form `for item in range(...):`",
                        ));
                    }
                    if matches!(&iterable_ty, Type::Named(name, args) if name == "Queue" && args.len() == 1)
                        && for_stmt.borrow_mode.is_some()
                    {
                        return Err(Diagnostic::at(
                            for_stmt.span,
                            "Queue iteration receives values; each received item is already owned by the loop binding, and the Queue handle is a copy value, so ownership modifiers have nothing to modify; use the bare form `for item in queue:`",
                        ));
                    }
                    let (binding_ty, binding_passing, binding_mutable_place) =
                        match (&iterable_ty, for_stmt.borrow_mode) {
                        (ty, None) if ty.as_fixed_array().is_some() => {
                            (ty.as_fixed_array().unwrap().0.clone(), ReceiverKind::Borrow, false)
                        }
                        (Type::Named(name, _), _) if name == "Range" => {
                            (Type::named("int64"), ReceiverKind::Value, false)
                        }
                        (Type::Named(name, args), borrow_mode)
                            if name == "Queue" && args.len() == 1 =>
                        {
                            let element_ty = args[0].clone();
                            debug_assert!(borrow_mode.is_none());
                            (element_ty, ReceiverKind::Value, false)
                        }
                        (Type::Named(name, args), borrow_mode) if name == "list" && args.len() == 1 => {
                            if borrow_mode == Some(ReceiverKind::BorrowMut)
                                && !self.is_mutable_place(&for_stmt.iterable, locals)?
                            {
                                return Err(Diagnostic::coded_at(
                                    "AU3002",
                                    for_stmt.iterable.span,
                                    "`for value in mut ...:` requires a mutable `list[T]` place",
                                ));
                            }
                            let element_ty = args[0].clone();
                            let passing = match borrow_mode {
                                Some(ReceiverKind::BorrowMut) => ReceiverKind::BorrowMut,
                                None | Some(ReceiverKind::Borrow)
                                    if !self.is_copy_type(&element_ty) =>
                                {
                                    ReceiverKind::Borrow
                                }
                                _ => ReceiverKind::Value,
                            };
                            // An owned `for ... in own` binding is a mutable
                            // place (ADR-0061 H2).
                            (
                                element_ty,
                                passing,
                                passing == ReceiverKind::BorrowMut
                                    || borrow_mode == Some(ReceiverKind::Value),
                            )
                        }
                        (Type::Named(name, args), Some(ReceiverKind::BorrowMut))
                            if name == "set" && args.len() == 1 =>
                        {
                            return Err(Diagnostic::at(
                                for_stmt.iterable.span,
                                "`for value in mut ...:` is not supported for `set[T]`; use `add`/`remove` on the set directly",
                            ))
                        }
                        (Type::Named(name, args), borrow_mode) if name == "set" && args.len() == 1 => {
                            let element_ty = args[0].clone();
                            let passing = match borrow_mode {
                                None | Some(ReceiverKind::Borrow)
                                    if !self.is_copy_type(&element_ty) =>
                                {
                                    ReceiverKind::Borrow
                                }
                                _ => ReceiverKind::Value,
                            };
                            (element_ty, passing, borrow_mode == Some(ReceiverKind::Value))
                        }
                        _ if self.iterator_item_type(&iterable_ty).is_none()
                            && self.implements_into_iterator(&iterable_ty) =>
                        {
                            if for_stmt.borrow_mode.is_some() {
                                return Err(Diagnostic::coded_at(
                                    "AU3004",
                                    for_stmt.span,
                                    format!("a `for` loop consumes an `IntoIterator` source such as `{iterable_ty}`; write `for item in source:`"),
                                ));
                            }
                            return Err(self.discover_into_iterator_source(
                                for_stmt.iterable.span,
                                &iterable_ty,
                            ));
                        }
                        _ if self.iterator_item_type(&iterable_ty).is_some() => {
                            let item_ty = self
                                .iterator_item_type(&iterable_ty)
                                .expect("the guard found an item type");
                            (
                                self.discover_iterator_loop(for_stmt, &iterable_ty, item_ty, locals)?,
                                ReceiverKind::Value,
                                false,
                            )
                        }
                        _ => {
                            return Err(Diagnostic::at(
                                for_stmt.span,
                                format!(
                                    "`for` requires a `Range`, `Queue[T]`, `list[T]`, `set[T]`, or `iter.Iterator[T]` iterable, found `{}`",
                                    iterable_ty
                                ),
                            ))
                        }
                    };
                    if for_stmt.borrow_mode == Some(ReceiverKind::BorrowMut) {
                        if let Some(place) =
                            self.borrowed_iterable_place(&for_stmt.iterable, locals)?
                        {
                            self.ensure_place_not_frozen(&place, for_stmt.iterable.span, locals)?;
                            // The loop holds the list as a mutable view does.
                            let written = self.borrow_call_place(&for_stmt.iterable);
                            let through_view = written.as_ref().and_then(|written| {
                                let binding = locals.get(&written.root)?;
                                binding.view.as_ref().map(|_| written.root.as_str())
                            });
                            self.ensure_place_not_locked_by_view(
                                &place,
                                through_view,
                                for_stmt.iterable.span,
                                locals,
                            )?;
                        }
                    }
                    if matches!(
                        (&iterable_ty, for_stmt.borrow_mode),
                        (Type::Named(name, args), Some(ReceiverKind::BorrowMut))
                            if name == "list" && args.len() == 1
                    ) && !self.is_mutable_place(&for_stmt.iterable, locals)?
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3002",
                            for_stmt.iterable.span,
                            "`for ... in mut ...` requires a mutable iterable place",
                        ));
                    }
                    if for_stmt.borrow_mode == Some(ReceiverKind::Value)
                        && !self.is_copy_type(&iterable_ty)
                    {
                        self.consume_value_expr(&for_stmt.iterable, locals)?;
                    }
                    let effective_borrow_mode = match &iterable_ty {
                        Type::Named(name, args) if name == "Queue" && args.len() == 1 => None,
                        _ => match for_stmt.borrow_mode {
                            Some(ReceiverKind::Value) => None,
                            Some(mode) => Some(mode),
                            None => Some(ReceiverKind::Borrow),
                        },
                    };
                    // The body is checked under the loop-header state, a
                    // fixed point over the entry and every backedge
                    // (ADR-0052 A4): an entry fact that some iteration
                    // invalidates does not hold on the next one.
                    let (body_locals, loop_exits) = loop {
                        let mut body_locals = locals.clone();
                        if let Some(borrow_mode) = effective_borrow_mode {
                            if let Some(place) =
                                self.borrowed_iterable_place(&for_stmt.iterable, locals)?
                            {
                                let root = place.root.clone();
                                if let Some(binding) = body_locals.get_mut(&root) {
                                    if place.is_root() {
                                        binding.assignable = false;
                                        binding.mutable_place = false;
                                        if binding.passing == ReceiverKind::Value {
                                            binding.passing = borrow_mode;
                                            binding.borrow_origin = Some(root);
                                        }
                                    }
                                    binding
                                        .frozen_places
                                        .insert(place.clone(), for_stmt.iterable.span);
                                }
                            }
                        }
                        self.bind_target(
                            &for_stmt.target,
                            &binding_ty,
                            binding_passing,
                            binding_mutable_place,
                            &mut body_locals,
                            "loop",
                        )?;
                        let mutable_iteration =
                            if effective_borrow_mode == Some(ReceiverKind::BorrowMut) {
                                self.borrowed_iterable_place(&for_stmt.iterable, locals)?
                                    .map(|place| self.canonicalize_view_place(place, locals))
                            } else {
                                None
                            };
                        if let Some(place) = &mutable_iteration {
                            self.mutable_iteration_places
                                .borrow_mut()
                                .push((place.clone(), for_stmt.iterable.span));
                        }
                        let checked = self
                            .check_loop_clauses(
                                &for_stmt.contracts,
                                ALL_LOOP_CLAUSES,
                                &body_locals,
                                true,
                            )
                            .and_then(|()| {
                                self.check_loop_body(
                                    for_stmt.span,
                                    &for_stmt.body,
                                    &mut body_locals,
                                    return_type,
                                    loop_depth + 1,
                                    allow_return,
                                )
                            });
                        if mutable_iteration.is_some() {
                            self.mutable_iteration_places.borrow_mut().pop();
                        }
                        let (_, loop_exits) = checked?;
                        let killed = Self::narrowing_killed_by_body(locals, &body_locals);
                        if killed.is_empty() {
                            break (body_locals, loop_exits);
                        }
                        Self::forget_narrowing(&killed, locals);
                    };
                    self.reject_loop_carried_moves(locals, &body_locals, "for", for_stmt.span)?;
                    let entry_locals = locals.clone();
                    self.merge_control_flow_moves(locals, &[&entry_locals, &body_locals]);
                    self.apply_loop_exits(
                        &entry_locals,
                        &loop_exits,
                        "for",
                        for_stmt.span,
                        locals,
                    )?;
                }
                Stmt::With(with_stmt) => {
                    let with_flow =
                        self.check_with(with_stmt, locals, return_type, loop_depth, allow_return)?;
                    if with_flow == BlockFlow::AlwaysReturns {
                        flow = BlockFlow::AlwaysReturns;
                        break;
                    }
                }
                Stmt::While(while_stmt) => {
                    self.reject_mutable_returned_view_value(&while_stmt.condition, locals, false)?;
                    // The condition and the body are checked under the
                    // loop-header state: a fixed point over the entry and
                    // every backedge (ADR-0052 A4). A fact that held on entry
                    // but that some iteration invalidates is removed from the
                    // header, and the guard is evaluated before every
                    // iteration, so its own true-successor facts are
                    // re-established for the body on each pass.
                    // The condition runs before every iteration, so a move
                    // in it is loop-carried like a move in the body.
                    let entry_locals = locals.clone();
                    let (when_false, body_locals, loop_exits) = loop {
                        let header_locals = locals.clone();
                        self.check_loop_clauses(
                            &while_stmt.contracts,
                            &[ContractKind::Invariant],
                            locals,
                            false,
                        )?;
                        let condition_ty = self.type_of_expr(&while_stmt.condition, locals)?;
                        if condition_ty != Type::named("bool") {
                            return Err(Diagnostic::at(
                                while_stmt.span,
                                format!(
                                    "`while` condition must have type `bool`, found `{}`",
                                    condition_ty
                                ),
                            ));
                        }
                        let (when_true, when_false) =
                            self.condition_narrowing(&while_stmt.condition, locals)?;
                        let mut body_locals = locals.clone();
                        self.apply_narrowing(&when_true, &mut body_locals);
                        self.check_loop_clauses(
                            &while_stmt.contracts,
                            &[ContractKind::Decreases],
                            &body_locals,
                            false,
                        )?;
                        let (_, loop_exits) = self.check_loop_body(
                            while_stmt.span,
                            &while_stmt.body,
                            &mut body_locals,
                            return_type,
                            loop_depth + 1,
                            allow_return,
                        )?;
                        let mut killed =
                            Self::narrowing_killed_by_body(&header_locals, &body_locals);
                        killed.extend(Self::narrowing_killed_by_body(&header_locals, locals));
                        if killed.is_empty() {
                            break (when_false, body_locals, loop_exits);
                        }
                        // The condition is checked again, without the facts it
                        // or the body ends.
                        *locals = header_locals;
                        Self::forget_narrowing(&killed, locals);
                    };
                    if self.const_bool_value(&while_stmt.condition) != Some(false) {
                        self.reject_loop_carried_moves(
                            &entry_locals,
                            &body_locals,
                            "while",
                            while_stmt.span,
                        )?;
                        let mut baseline_locals = locals.clone();
                        if !block_contains_break(&while_stmt.body) {
                            self.apply_narrowing(&when_false, &mut baseline_locals);
                        }
                        self.merge_control_flow_moves(locals, &[&baseline_locals, &body_locals]);
                        self.apply_loop_exits(
                            &entry_locals,
                            &loop_exits,
                            "while",
                            while_stmt.span,
                            locals,
                        )?;
                    }
                    // `while true:` with no `break` of its own never reaches
                    // the next statement: it only leaves by returning or
                    // trapping. As the last statement it ends the block the
                    // way a `return` does, so no dead `return` is needed
                    // after it.
                    if stmt_index + 1 == body.len()
                        && self.const_bool_value(&while_stmt.condition) == Some(true)
                        && !block_contains_break(&while_stmt.body)
                    {
                        flow = BlockFlow::AlwaysReturns;
                    }
                }
                Stmt::Break(break_stmt) => {
                    if loop_depth == 0 {
                        return Err(Diagnostic::at(
                            break_stmt.span,
                            "`break` is only allowed inside a loop",
                        ));
                    }
                    diverges = true;
                    if let Some(exits) = self.loop_exits.borrow_mut().last_mut() {
                        exits.breaks.push(locals.clone());
                    }
                }
                Stmt::Continue(continue_stmt) => {
                    if loop_depth == 0 {
                        return Err(Diagnostic::at(
                            continue_stmt.span,
                            "`continue` is only allowed inside a loop",
                        ));
                    }
                    diverges = true;
                    if let Some(exits) = self.loop_exits.borrow_mut().last_mut() {
                        exits.continues.push(locals.clone());
                    }
                }
            }
        }

        if flow == BlockFlow::FallsThrough && diverges {
            flow = BlockFlow::Diverges;
        }
        Ok(flow)
    }

    fn check_with(
        &self,
        with_stmt: &WithStmt,
        locals: &mut HashMap<String, LocalBinding>,
        return_type: &Type,
        loop_depth: usize,
        allow_return: bool,
    ) -> Result<BlockFlow> {
        if locals.contains_key(&with_stmt.binding) {
            return Err(Diagnostic::at(
                with_stmt.span,
                format!(
                    "with binding `{}` would shadow an existing name",
                    with_stmt.binding
                ),
            ));
        }

        let previous_group_call = self
            .with_task_group_call
            .replace(Some(grouped_expr(&with_stmt.value).span));
        let header = (|| {
            let value_ty = self.type_of_expr(&with_stmt.value, locals)?;
            self.reject_mutable_returned_view_value(&with_stmt.value, locals, false)?;
            self.reject_owned_view_value(&with_stmt.value, locals, "a managed `with` resource")?;
            let shape = self.require_with_manager(&value_ty, with_stmt.span)?;
            self.consume_value_expr(&with_stmt.value, locals)?;
            Ok((value_ty, shape))
        })();
        self.with_task_group_call.set(previous_group_call);
        let (value_ty, shape) = header?;

        // A view-returning `__enter__` binds the item name to the entry view.
        // The manager then lives in a hidden managed binding that is the
        // view's origin (checkpoint F4), and the body is checked as if it
        // began with `view [mut] name = <hidden>.__enter__()`.
        let entry_view = match &shape.entry {
            ManagerEntry::View { mutable } => Some(crate::ast::ViewStmt {
                name: with_stmt.binding.clone(),
                mutable: *mutable,
                source: manager_method_call(
                    &hidden_manager_binding(with_stmt.span),
                    "__enter__",
                    with_stmt.span,
                ),
                span: with_stmt.span,
            }),
            // A lock item binds a mutable view of the hidden local that
            // holds the guarded value while the lock is held.
            ManagerEntry::Lock { .. } => Some(crate::ast::ViewStmt {
                name: with_stmt.binding.clone(),
                mutable: true,
                source: Expr {
                    kind: ExprKind::Name(managers::hidden_lock_value_binding(with_stmt.span)),
                    span: with_stmt.span,
                },
                span: with_stmt.span,
            }),
            _ => None,
        };
        let manager_binding = if entry_view.is_some() {
            hidden_manager_binding(with_stmt.span)
        } else {
            with_stmt.binding.clone()
        };

        let mut body_locals = locals.clone();
        let managed_local = |ty: Type| LocalBinding {
            ty,
            assignable: true,
            mutable_place: true,
            managed_resource: true,
            passing: ReceiverKind::Value,
            borrow_origin: None,
            borrowed_at: None,
            match_borrow_place: None,
            stale_match_borrow_place: None,
            shared_match_scrutinee: None,
            moved: false,
            moved_at: None,
            moved_fields: BTreeMap::new(),
            frozen_places: BTreeMap::new(),
            shared_match_places: BTreeMap::new(),
            captured: false,
            local_function: None,
            view: None,
            closure_loans: Vec::new(),
            narrowed: BTreeMap::new(),
            stale_narrowing: BTreeMap::new(),
        };
        body_locals.insert(manager_binding, managed_local(value_ty));
        if let ManagerEntry::Lock { payload } = &shape.entry {
            body_locals.insert(
                managers::hidden_lock_value_binding(with_stmt.span),
                managed_local(payload.clone()),
            );
        }
        let entered_body;
        let body = if let Some(entry_view) = entry_view {
            entered_body = std::iter::once(Stmt::View(entry_view))
                .chain(with_stmt.body.iter().cloned())
                .collect::<Vec<_>>();
            &entered_body
        } else {
            &with_stmt.body
        };
        self.check_block(
            body,
            &mut body_locals,
            return_type,
            loop_depth,
            allow_return,
        )
        .map_err(|error| managers::describe_hidden_manager(error, with_stmt.span))
        .inspect(|&flow| {
            if flow != BlockFlow::AlwaysReturns {
                self.merge_control_flow_moves(locals, &[&body_locals]);
            }
        })
    }

    fn check_assign(
        &self,
        assign: &AssignStmt,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        if self.check_state_union_assignment(assign, locals)? {
            return Ok(());
        }
        if self.discover_property_assignment(assign, locals)? {
            return Ok(());
        }
        if let AssignTarget::Index { object, index } = &assign.target {
            if assign.mutable {
                return Err(Diagnostic::at(
                    assign.span,
                    "`mut` can only be used when introducing a new binding",
                ));
            }

            if assign.annotation.is_some() {
                return Err(Diagnostic::at(
                    assign.span,
                    "index assignment cannot include a type annotation",
                ));
            }

            if let Some(place) = self.borrow_call_place(object) {
                self.ensure_place_mutation_allowed(&place, assign.span, locals)?;
                let through_view = locals
                    .get(&place.root)
                    .and_then(|binding| binding.view.as_ref())
                    .map(|_| place.root.as_str());
                // List indexed assignment writes one element; dictionary
                // indexed assignment may insert, so it is structural
                // (ADR-0061 A3).
                let is_list = matches!(
                    span_as_list_type(self.type_of_member_object_expr(object, locals)?),
                    Type::Named(ref name, ref args) if name == "list" && args.len() == 1
                );
                let target = Expr {
                    kind: ExprKind::Index {
                        object: object.clone(),
                        index: index.clone(),
                    },
                    span: assign.span,
                };
                let element_place = if is_list {
                    self.borrow_call_place(&target)
                } else {
                    None
                };
                let operation = match self.borrow_call_place(&target) {
                    Some(written) => format!("assign `{written}`"),
                    None => format!("assign `{}`", self.render_index_target(object)),
                };
                self.ensure_collection_operation_allowed(
                    &place,
                    element_place.as_ref(),
                    &operation,
                    through_view,
                    assign.span,
                    locals,
                )?;
                // The write changes an element inside the payload. The union
                // still holds the same member, so its fact stays.
                let kept = locals
                    .get(&place.root)
                    .and_then(|binding| binding.narrowed.get(&place.projections))
                    .cloned();
                self.invalidate_narrowing(&place, assign.span, "indexed assignment", locals);
                if let (Some(fact), Some(binding)) = (kept, locals.get_mut(&place.root)) {
                    binding.stale_narrowing.remove(&place.projections);
                    binding.narrowed.insert(place.projections.clone(), fact);
                }
            }
            // A slice assignment to a list or `str` is refused for what it
            // is, whether or not the place is mutable.
            let object_ty = span_as_list_type(self.type_of_expr(object, locals)?);
            self.reject_slice_index_outside_array(index, &object_ty, true)?;
            if !self.is_mutable_place(object, locals)? {
                if self.is_shared_self_place(object, locals) {
                    return Err(self.shared_self_mutation_diagnostic(assign.span, locals));
                }
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot assign through immutable place `{}`",
                        self.render_index_target(object)
                    ),
                ));
            }

            let proven_target = self
                .borrow_call_place(object)
                .map(|place| Self::proven_unions_around(&place, locals))
                .unwrap_or_default();
            let locals_before_index = locals.clone();
            self.reject_mutable_returned_view_value(index, locals, false)?;
            // `values[1:3] = ...` assigns an Array of the target's type, or
            // one element that fills the selection.
            let mut selection_element = None;
            let target_ty = if let Some((element, _)) = object_ty.as_fixed_array() {
                self.check_vec_index_type(index, index.span, locals)?;
                element.clone()
            } else if let Some(target_ty) = array_element_type(&object_ty).cloned() {
                if self.check_array_index_type(index, locals)? {
                    selection_element = Some(target_ty);
                    object_ty.clone()
                } else {
                    target_ty
                }
            } else if let Some(target_ty) = vec_element_type(&object_ty).cloned() {
                self.check_vec_index_type(index, index.span, locals)?;
                if assign.op.is_some() && !self.is_copy_type(&target_ty) {
                    return Err(Diagnostic::coded_at(
                        "AU3006",
                        assign.span,
                        self.indexed_compound_assignment_guidance("list", "index", &target_ty),
                    ));
                }
                target_ty
            } else if let Some((key_ty, value_ty)) = map_key_value_types(&object_ty) {
                self.require_array_equality_eligible(
                    key_ty,
                    format!("cannot use dict indexing with `{key_ty}`"),
                    index.span,
                )?;
                let index_ty = self.type_of_expr_hint(index, locals, Some(key_ty))?;
                if index_ty != *key_ty {
                    return Err(Diagnostic::at(
                        index.span,
                        format!("map keys must have type `{}`, found `{}`", key_ty, index_ty),
                    ));
                }
                if assign.op.is_some() && !self.is_copy_type(value_ty) {
                    return Err(Diagnostic::coded_at(
                        "AU3006",
                        assign.span,
                        self.indexed_compound_assignment_guidance("dict", "key", value_ty),
                    ));
                }
                value_ty.clone()
            } else if object_ty == Type::named("str") {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    assign.span,
                    "a `str` cannot be changed through an index",
                )
                .with_help("build a new string, for example from slices: `text[:i] + \"x\" + text[i + 1:]`"));
            } else {
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot index non-Array, list, or dict value `{}`",
                        object_ty
                    ),
                ));
            };

            let retained_target = self
                .retained_place_access(
                    object,
                    &object_ty,
                    ReceiverKind::BorrowMut,
                    "indexed assignment target",
                )
                .into_iter()
                .collect::<Vec<_>>();
            let mut index_borrowed_places = Vec::new();
            self.collect_expr_borrowed_places(
                index,
                &locals_before_index,
                &mut index_borrowed_places,
            )?;
            self.reject_retained_access_overlap(&retained_target, &index_borrowed_places)?;
            // `counts[name] += 1` reads an existing entry, so it only borrows a
            // `str` or `bytes` key; lowering clones it for the write back.
            // The parts of a selection are integers, which a read copies.
            if selection_element.is_none()
                && !(assign.op.is_some() && compound_index_borrows_key(&object_ty))
            {
                self.consume_direct_read_expr(index, locals)?;
            }
            let index_moved_accesses = self.newly_moved_place_accesses(
                &locals_before_index,
                locals,
                "index expression",
                index.span,
            );
            self.reject_retained_access_overlap(&retained_target, &index_moved_accesses)?;
            let locals_before_value = locals.clone();
            // A numeric literal assigned through a selection takes the
            // Array's dtype, as it does next to an Array operand.
            let value_hint = match &selection_element {
                Some(element) if Self::is_numeric_literal_expr(&assign.value) => element,
                _ => &target_ty,
            };
            let value_ty = self.type_of_expr_hint(&assign.value, locals, Some(value_hint))?;
            self.reject_target_facts_ended_by_value(&proven_target, assign.span, locals)?;
            self.reject_mutable_returned_view_value(&assign.value, locals, false)?;
            if assign.op.is_none() {
                self.reject_owned_view_value(
                    &assign.value,
                    locals,
                    "an indexed collection element",
                )?;
            }
            let operator_access = if let Some(op) = assign.op {
                if Self::binary_uses_builtin_value_semantics(op, &target_ty, &value_ty) {
                    None
                } else {
                    self.type_of_binary_operator_via_trait(assign.span, op, &target_ty, &value_ty)?
                }
            } else {
                None
            };
            let rhs_passing = if assign.op.is_some() {
                operator_access
                    .as_ref()
                    .map(|operator| operator.rhs_passing)
                    .unwrap_or(ReceiverKind::Borrow)
            } else {
                ReceiverKind::Value
            };
            // The value of a selection assignment is complete before the
            // write starts, so it may read the Array it is assigned into:
            // `values[1:] = values[:-1]`. Only moving that Array is refused,
            // once the value is consumed below.
            if selection_element.is_none() {
                self.reject_retained_expr_overlap(
                    &retained_target,
                    &assign.value,
                    &value_ty,
                    Some(rhs_passing),
                    &locals_before_value,
                    locals,
                    "indexed assignment value",
                )?;
            }
            let final_value_ty = if let Some(op) = assign.op {
                self.type_of_binary(assign.span, op, target_ty.clone(), value_ty.clone())?
            } else {
                value_ty
            };

            if let Some(element) = &selection_element {
                if final_value_ty != target_ty && final_value_ty != *element {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        assign.span,
                        format!(
                            "cannot assign value of type `{final_value_ty}` through a slice of `{target_ty}`; assign `{target_ty}` or `{element}`"
                        ),
                    ));
                }
            } else if final_value_ty != target_ty {
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot assign value of type `{}` to indexed element of type `{}`",
                        final_value_ty, target_ty
                    ),
                ));
            }

            if assign.op.is_none() {
                self.consume_value_expr(&assign.value, locals)?;
            } else if let Some(operator) = operator_access {
                self.apply_operator_operand_passing(
                    &assign.value,
                    operator.rhs_passing,
                    "operator right operand",
                    locals,
                )?;
            }
            if selection_element.is_some() {
                let value_moved_accesses = self.newly_moved_place_accesses(
                    &locals_before_value,
                    locals,
                    "indexed assignment value",
                    assign.value.span,
                );
                self.reject_retained_access_overlap(&retained_target, &value_moved_accesses)?;
            }
            return Ok(());
        }

        if let AssignTarget::Member { object, field } = &assign.target {
            if assign.mutable {
                return Err(Diagnostic::at(
                    assign.span,
                    "`mut` can only be used when introducing a new binding",
                ));
            }

            if assign.annotation.is_some() {
                return Err(Diagnostic::at(
                    assign.span,
                    "member assignment cannot include a type annotation",
                ));
            }

            if let Some(path) = self.member_target_path(object, field) {
                self.ensure_place_mutation_allowed(&path, assign.span, locals)?;
                let through_view = locals
                    .get(&path.root)
                    .and_then(|binding| binding.view.as_ref())
                    .map(|_| path.root.as_str());
                // A field write inside a list element or dictionary entry is
                // an element-level write to that element (ADR-0061 A3).
                let collection = match self.innermost_collection_element(object, locals)? {
                    Some(Expr {
                        kind:
                            ExprKind::Index {
                                object: collection, ..
                            },
                        ..
                    }) => self.borrow_call_place(collection),
                    _ => None,
                };
                match collection {
                    Some(collection) => self.ensure_collection_operation_allowed(
                        &collection,
                        Some(&path),
                        &format!("assign `{path}`"),
                        through_view,
                        assign.span,
                        locals,
                    )?,
                    None => self.ensure_place_not_locked_by_view(
                        &path,
                        through_view,
                        assign.span,
                        locals,
                    )?,
                }
                self.invalidate_narrowing(&path, assign.span, "assignment", locals);
            }
            if self.imported_state(object, field).is_none()
                && !self.is_mutable_place(object, locals)?
            {
                if self.is_shared_self_place(object, locals) {
                    return Err(self.shared_self_mutation_diagnostic(assign.span, locals));
                }
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot assign through immutable place `{}`",
                        self.render_member_target(object, field)
                    ),
                ));
            }

            if let Some(path) = self.member_target_path(object, field) {
                if let Some(binding) = locals.get(&path.root) {
                    if assign.op.is_some() && Self::field_path_is_moved(binding, &path.projections)
                    {
                        return Err(Diagnostic::at(
                            assign.span,
                            format!(
                                "cannot read moved field `{}` from `{}` in compound assignment",
                                path.projections, path.root
                            ),
                        ));
                    }
                }
            }

            let target_ty = self.resolve_member_target_type(object, field, assign.span, locals)?;
            let proven_target = self
                .borrow_call_place(object)
                .map(|place| Self::proven_unions_around(&place, locals))
                .unwrap_or_default();
            let locals_before_value = locals.clone();
            let value_ty = self.type_of_expr_hint(&assign.value, locals, Some(&target_ty))?;
            self.reject_target_facts_ended_by_value(&proven_target, assign.span, locals)?;
            self.reject_mutable_returned_view_value(&assign.value, locals, false)?;
            if assign.op.is_none() {
                self.reject_owned_view_value(&assign.value, locals, "a class field")?;
            }
            let operator_access = if let Some(op) = assign.op {
                if Self::binary_uses_builtin_value_semantics(op, &target_ty, &value_ty) {
                    None
                } else {
                    self.type_of_binary_operator_via_trait(assign.span, op, &target_ty, &value_ty)?
                }
            } else {
                None
            };
            if assign.op.is_some() {
                let retained_target = self
                    .member_target_path(object, field)
                    .and_then(|path| match &operator_access {
                        Some(operator) => self.retained_path_access(
                            path,
                            &target_ty,
                            operator.receiver_passing,
                            "compound assignment target",
                            assign.span,
                        ),
                        None if !self.is_copy_type(&target_ty) => Some(BorrowedCallPlace {
                            path,
                            passing: ReceiverKind::Borrow,
                            param_name: "compound assignment target".to_string(),
                            origin_span: assign.span,
                        }),
                        None => None,
                    })
                    .into_iter()
                    .collect::<Vec<_>>();
                let rhs_passing = operator_access
                    .as_ref()
                    .map(|operator| operator.rhs_passing)
                    .unwrap_or(ReceiverKind::Borrow);
                self.reject_retained_expr_overlap(
                    &retained_target,
                    &assign.value,
                    &value_ty,
                    Some(rhs_passing),
                    &locals_before_value,
                    locals,
                    "compound assignment value",
                )?;
            }
            let final_value_ty = if let Some(op) = assign.op {
                self.type_of_binary(assign.span, op, target_ty.clone(), value_ty.clone())?
            } else {
                value_ty
            };

            if final_value_ty != target_ty {
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot assign value of type `{}` to member `{}` of type `{}`",
                        final_value_ty,
                        self.render_member_target(object, field),
                        target_ty
                    ),
                ));
            }

            if assign.op.is_none() {
                self.consume_value_expr(&assign.value, locals)?;
            } else if let Some(operator) = operator_access {
                self.apply_operator_operand_passing(
                    &assign.value,
                    operator.rhs_passing,
                    "operator right operand",
                    locals,
                )?;
            }
            if let Some(path) = self.member_target_path(object, field) {
                if let Some(binding) = locals.get_mut(&path.root) {
                    Self::clear_moved_field_path(binding, &path.projections);
                }
                self.invalidate_match_borrow_bindings_for_place(&path, locals);
            }
            return Ok(());
        }

        let binding_name = match &assign.target {
            AssignTarget::Name(name) => name,
            AssignTarget::Member { .. } => unreachable!("handled above"),
            AssignTarget::Index { .. } => unreachable!("handled above"),
        };
        let annotation_ty = assign
            .annotation
            .as_ref()
            .map(|annotation| {
                let lowered = lower_type(
                    annotation,
                    self.type_names,
                    self.type_arities,
                    self.canonical_type_names,
                    &self.type_params,
                )?;
                types::reject_span_type(&lowered, annotation.span, "an owned local type")?;
                Ok(lowered)
            })
            .transpose()?;
        let existing_binding = locals.get(binding_name).cloned();
        if let Some(existing) = &existing_binding {
            self.ensure_pattern_binding_not_stale(binding_name, assign.span, existing)?;
        }
        let existing_ty = existing_binding.as_ref().map(|binding| binding.ty.clone());
        // A compound assignment operates on the current member of a narrowed
        // union local; a plain rebinding targets the declared type.
        let narrowed_operand_ty = existing_binding
            .as_ref()
            .filter(|_| assign.op.is_some())
            .and_then(|_| self.narrowed_type_at(&PlacePath::root(binding_name.clone()), locals));
        let mut borrow_info_locals = locals.clone();
        let locals_before_value = locals.clone();
        let value_ty = self.type_of_binding_value(
            &assign.value,
            locals,
            narrowed_operand_ty
                .as_ref()
                .or(existing_ty.as_ref())
                .or(annotation_ty.as_ref()),
        )?;
        if narrowed_operand_ty.is_some() {
            self.reject_target_facts_ended_by_value(
                &[PlacePath::root(binding_name.clone())],
                assign.span,
                locals,
            )?;
        }
        // A Shared closure becomes a `def` value where the local is a
        // rebindable `def` slot: a new `mut` local annotated with a `def`
        // type, or an existing local of a `def` type (ADR-0200).
        let def_slot = match (&existing_ty, &annotation_ty) {
            (Some(existing @ Type::Function { .. }), _) => Some(existing.clone()),
            (None, Some(annotation @ Type::Function { .. })) if assign.mutable => {
                Some(annotation.clone())
            }
            _ => None,
        };
        let value_ty = match def_slot {
            Some(slot)
                if closure_signature_matches_function(&value_ty, &slot)
                    && matches!(
                        value_ty,
                        Type::Closure {
                            call_kind: ClosureCallKind::Repeatable,
                            ..
                        }
                    ) =>
            {
                self.check_closure_to_function(assign.value.span, &value_ty, &slot)?;
                slot
            }
            _ => value_ty,
        };
        self.reject_mutable_returned_view_value(&assign.value, locals, false)?;
        let direct_view_kind = self.direct_view_value_kind(&assign.value, locals)?;
        let writes_through_existing_mutable_view =
            existing_binding.as_ref().is_some_and(|binding| {
                binding
                    .view
                    .as_ref()
                    .is_some_and(|view| view.kind == crate::ast::ViewKind::Mutable)
                    && self.is_copy_type(&value_ty)
                    && matches!(&grouped_expr(&assign.value).kind, ExprKind::Name(_))
            });
        if direct_view_kind.is_some() && !writes_through_existing_mutable_view {
            return Err(Diagnostic::coded_at(
                "AU3010",
                assign.value.span,
                "a view must initialize an explicit `view` binding",
            )
            .with_help(format!(
                "write `view {binding_name} = ...` with the returned view's declared capability"
            )));
        }

        if let Some(existing) = existing_binding {
            if assign.mutable {
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "`{}` is already declared; `mut` cannot redeclare an existing binding",
                        binding_name
                    ),
                ));
            }

            if assign.annotation.is_some() && assign.op.is_some() {
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "compound assignment to `{}` cannot include a type annotation",
                        binding_name
                    ),
                ));
            }

            self.ensure_place_mutation_allowed(
                &PlacePath::root(binding_name.clone()),
                assign.span,
                locals,
            )?;
            self.ensure_place_not_locked_by_view(
                &PlacePath::root(binding_name.clone()),
                existing.view.as_ref().map(|_| binding_name.as_str()),
                assign.span,
                locals,
            )?;
            if existing.captured && existing.assignable && existing.passing == ReceiverKind::Value {
                self.mutated_captures
                    .borrow_mut()
                    .insert(binding_name.clone());
            }
            if !existing.assignable && !existing.mutable_place {
                if existing
                    .borrow_origin
                    .as_deref()
                    .is_some_and(|origin| origin.starts_with("module constant `"))
                {
                    return Err(Diagnostic::coded_at(
                        "AU3003",
                        assign.span,
                        format!("module constant `{binding_name}` is immutable"),
                    )
                    .with_help(
                        "put mutable state in a local value owned by `main` or another explicit owner",
                    ));
                }
                if existing.borrow_origin.is_some() {
                    return Err(Diagnostic::coded_at(
                        "AU3003",
                        assign.span,
                        format!(
                            "cannot rebind shared alias `{}`; shared aliases are non-assignable",
                            binding_name
                        ),
                    )
                    .with_help(format!(
                        "use `{}` only for shared access; rebinding requires a separate `mut` value obtained through `own` input or a supported `.clone()`",
                        binding_name
                    )));
                }
                return Err(Diagnostic::coded_at(
                    "AU3003",
                    assign.span,
                    format!(
                        "cannot assign to immutable binding `{}`; declare it with `mut` to rebind it",
                        binding_name
                    ),
                ).with_pending_fix(crate::diag::PendingFix::Rebind(binding_name.clone())));
            }

            if existing.moved && assign.op.is_some() {
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot read moved value `{}` in compound assignment",
                        binding_name
                    ),
                ));
            }

            if let Some(annotation_ty) = annotation_ty {
                if annotation_ty != existing.ty {
                    return Err(Diagnostic::at(
                        assign.span,
                        format!(
                            "reassignment annotation for `{}` has type `{}`, expected `{}`",
                            binding_name, annotation_ty, existing.ty
                        ),
                    ));
                }
            }

            let operator_access = if let Some(op) = assign.op {
                if Self::binary_uses_builtin_value_semantics(op, &existing.ty, &value_ty) {
                    None
                } else {
                    self.type_of_binary_operator_via_trait(
                        assign.span,
                        op,
                        &existing.ty,
                        &value_ty,
                    )?
                }
            } else {
                None
            };
            if assign.op.is_some() {
                let retained_target = match &operator_access {
                    Some(operator) => self
                        .retained_path_access(
                            PlacePath::root(binding_name.clone()),
                            &existing.ty,
                            operator.receiver_passing,
                            "compound assignment target",
                            assign.span,
                        )
                        .into_iter()
                        .collect::<Vec<_>>(),
                    None if !self.is_copy_type(&existing.ty) => vec![BorrowedCallPlace {
                        path: PlacePath::root(binding_name.clone()),
                        passing: ReceiverKind::Borrow,
                        param_name: "compound assignment target".to_string(),
                        origin_span: assign.span,
                    }],
                    None => Vec::new(),
                };
                let rhs_passing = operator_access
                    .as_ref()
                    .map(|operator| operator.rhs_passing)
                    .unwrap_or(ReceiverKind::Borrow);
                self.reject_retained_expr_overlap(
                    &retained_target,
                    &assign.value,
                    &value_ty,
                    Some(rhs_passing),
                    &locals_before_value,
                    locals,
                    "compound assignment value",
                )?;
            }

            let operand_ty = narrowed_operand_ty
                .clone()
                .unwrap_or_else(|| existing.ty.clone());
            if let Some(member) = &narrowed_operand_ty {
                self.record_narrowed_read(assign.span, binding_name.clone(), &existing.ty, member);
            }
            let final_value_ty = if let Some(op) = assign.op {
                self.type_of_binary(assign.span, op, operand_ty.clone(), value_ty.clone())?
            } else {
                value_ty.clone()
            };
            let keeps_narrowed_member =
                narrowed_operand_ty.is_some() && final_value_ty == operand_ty;

            if final_value_ty != existing.ty && !keeps_narrowed_member {
                if matches!(final_value_ty, Type::Function { .. })
                    && matches!(existing.ty, Type::Function { .. })
                {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        assign.span,
                        function_type_mismatch_message(&existing.ty, &final_value_ty),
                    ));
                }
                return Err(Diagnostic::at(
                    assign.span,
                    format!(
                        "cannot assign value of type `{}` to `{}` of type `{}`",
                        final_value_ty, binding_name, existing.ty
                    ),
                ));
            }

            if assign.op.is_none() && !writes_through_existing_mutable_view {
                // A closure kept in its own type is replayed without becoming a
                // `def` value, as it was typed.
                self.inferred_branch_hint
                    .set(matches!(value_ty, Type::Closure { .. }));
                let consumed = self.consume_value_expr(&assign.value, locals);
                self.inferred_branch_hint.set(false);
                consumed?;
            } else if let Some(operator) = operator_access {
                self.apply_operator_operand_passing(
                    &assign.value,
                    operator.rhs_passing,
                    "operator right operand",
                    locals,
                )?;
            }
            if assign.op.is_none() {
                // The slot receives a new value: refinements of the old value
                // cannot survive (ADR-0052 A3), and a later member use reports
                // AU2014 instead of a plain type error.
                self.invalidate_narrowing(
                    &PlacePath::root(binding_name.clone()),
                    assign.span,
                    "assignment",
                    locals,
                );
            }
            if let Some(existing) = locals.get_mut(binding_name) {
                // Rebinding keeps the local's visible callable contract: the
                // new value was admitted by it while typing the assignment.
                existing.moved = false;
                existing.moved_at = None;
                existing.moved_fields.clear();
            }
            self.invalidate_match_borrow_bindings_for_place(
                &PlacePath::root(binding_name.clone()),
                locals,
            );
            return Ok(());
        }

        if assign.op.is_some() {
            return Err(Diagnostic::at(
                assign.span,
                format!(
                    "compound assignment requires an existing mutable binding `{}`",
                    binding_name
                ),
            ));
        }

        let contextual_capturing_closure = annotation_ty
            .as_ref()
            .is_some_and(|annotation| closure_signature_matches_function(&value_ty, annotation));
        let mutable_repeatable_closure = matches!(
            value_ty,
            Type::Closure {
                call_kind: ClosureCallKind::MutableRepeatable,
                ..
            }
        );
        let local_function = matches!(
            &assign.value.kind,
            ExprKind::Lambda {
                body: crate::ast::ClosureBody::Function { .. },
                ..
            }
        );
        if contextual_capturing_closure
            && mutable_repeatable_closure
            && !assign.mutable
            && !local_function
        {
            return Err(Diagnostic::coded_at(
                "AU3003",
                assign.span,
                "a mutable-repeatable closure must be stored in a mutable local",
            )
            .with_help(format!(
                "write `mut {binding_name}: ... = lambda [mut ...] ...`"
            )));
        }
        if contextual_capturing_closure && assign.mutable && !mutable_repeatable_closure {
            return Err(Diagnostic::coded_at(
                "AU2002",
                assign.span,
                "a capturing closure cannot be stored in a mutable `def(...) -> ...` binding",
            )
            .with_help(
                "keep the contextualized closure in an immutable local so its capture ownership and call count remain precise",
            ));
        }
        let final_ty = if contextual_capturing_closure {
            value_ty.clone()
        } else {
            annotation_ty.unwrap_or_else(|| value_ty.clone())
        };
        if value_ty != final_ty {
            if let Some(expected) = assign
                .annotation
                .as_ref()
                .and_then(|source| self.written_alias_type(source, &final_ty))
            {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    assign.span,
                    format!("binding `{binding_name}`: expected {expected}, found {value_ty}"),
                ));
            }
            if matches!(value_ty, Type::Function { .. })
                && matches!(final_ty, Type::Function { .. })
            {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    assign.span,
                    function_type_mismatch_message(&final_ty, &value_ty),
                ));
            }
            return Err(self.with_trait_object_mismatch_help(
                Diagnostic::at(
                    assign.span,
                    format!(
                        "binding `{}` has annotated type `{}`, but value has type `{}`",
                        binding_name, final_ty, value_ty
                    ),
                ),
                &final_ty,
                &value_ty,
            ));
        }

        if let Some(borrowed) = self.expr_borrow_info(&assign.value, &mut borrow_info_locals)? {
            if self.is_copy_type(&final_ty) {
                // A closure kept in its own type is replayed without becoming a
                // `def` value, as it was typed.
                self.inferred_branch_hint
                    .set(matches!(value_ty, Type::Closure { .. }));
                let consumed = self.consume_value_expr(&assign.value, locals);
                self.inferred_branch_hint.set(false);
                consumed?;
                locals.insert(
                    binding_name.clone(),
                    LocalBinding {
                        ty: final_ty,
                        assignable: assign.mutable,
                        mutable_place: assign.mutable,
                        managed_resource: false,
                        passing: ReceiverKind::Value,
                        borrow_origin: None,
                        borrowed_at: None,
                        match_borrow_place: None,
                        stale_match_borrow_place: None,
                        shared_match_scrutinee: None,
                        moved: false,
                        moved_at: None,
                        moved_fields: BTreeMap::new(),
                        frozen_places: BTreeMap::new(),
                        shared_match_places: BTreeMap::new(),
                        local_function: None,
                        captured: false,
                        view: None,
                        closure_loans: Vec::new(),
                        narrowed: BTreeMap::new(),
                        stale_narrowing: BTreeMap::new(),
                    },
                );
                return Ok(());
            }
            let rendered_source = {
                let rendered = self.render_place_expr(&assign.value);
                if rendered == "<place>" {
                    borrowed.origin.clone()
                } else {
                    rendered
                }
            };
            if borrowed.passing == ReceiverKind::BorrowMut {
                let mut diagnostic = Diagnostic::coded_at(
                    "AU3002",
                    assign.value.span,
                    format!(
                        "cannot create local alias `{binding_name}` from mutable access to `{rendered_source}`; local mutable aliases do not write through to their source"
                    ),
                )
                .with_help(format!(
                    "mutate `{rendered_source}` directly, or pass it to another `mut` parameter"
                ));
                if let Some(origin) = borrow_info_locals
                    .get(&borrowed.origin)
                    .and_then(|binding| binding.borrowed_at)
                {
                    diagnostic = diagnostic.with_secondary(
                        origin,
                        format!("mutable access to `{}` begins here", borrowed.origin),
                    );
                }
                return Err(diagnostic);
            }
            if borrowed.passing == ReceiverKind::Borrow && assign.mutable {
                return Err(Diagnostic::coded_at(
                    "AU3002",
                    assign.value.span,
                    "shared values cannot be bound with `mut`",
                ));
            }
            locals.insert(
                binding_name.clone(),
                LocalBinding {
                    ty: final_ty,
                    assignable: assign.mutable,
                    mutable_place: borrowed.passing == ReceiverKind::BorrowMut,
                    managed_resource: false,
                    passing: borrowed.passing,
                    borrow_origin: Some(borrowed.origin),
                    borrowed_at: Some(assign.value.span),
                    match_borrow_place: borrowed.match_borrow_place,
                    stale_match_borrow_place: None,
                    shared_match_scrutinee: borrowed.shared_match_scrutinee,
                    moved: false,
                    moved_at: None,
                    moved_fields: BTreeMap::new(),
                    frozen_places: BTreeMap::new(),
                    shared_match_places: BTreeMap::new(),
                    local_function: None,
                    captured: false,
                    view: None,
                    closure_loans: Vec::new(),
                    narrowed: BTreeMap::new(),
                    stale_narrowing: BTreeMap::new(),
                },
            );
            return Ok(());
        }

        // A closure kept in its own type is replayed without becoming a
        // `def` value, as it was typed.
        self.inferred_branch_hint
            .set(matches!(value_ty, Type::Closure { .. }));
        let consumed = self.consume_value_expr(&assign.value, locals);
        self.inferred_branch_hint.set(false);
        consumed?;
        locals.insert(
            binding_name.clone(),
            LocalBinding {
                ty: final_ty,
                assignable: assign.mutable,
                mutable_place: assign.mutable,
                managed_resource: false,
                passing: ReceiverKind::Value,
                borrow_origin: None,
                borrowed_at: None,
                match_borrow_place: None,
                stale_match_borrow_place: None,
                shared_match_scrutinee: None,
                moved: false,
                moved_at: None,
                moved_fields: BTreeMap::new(),
                frozen_places: BTreeMap::new(),
                shared_match_places: BTreeMap::new(),
                local_function: local_function.then_some(LocalFunctionBinding::Declaration),
                captured: false,
                view: None,
                closure_loans: Vec::new(),
                narrowed: BTreeMap::new(),
                stale_narrowing: BTreeMap::new(),
            },
        );
        Ok(())
    }

    fn type_of_expr(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        self.type_of_expr_hint(expr, locals, None)
    }

    /// Replays an expression from the ownership state that preceded it so the
    /// transfer of its owned result happens in source order with the moves the
    /// expression itself performs.
    ///
    /// A replay only ever runs after `type_of_expr_hint` accepted the same
    /// expression under the same expected type, and typing does not depend on
    /// move state, so every type rule this walk would restate is already
    /// proven. The walk therefore reproduces the accepted result type and
    /// reports ownership diagnostics only; restating the type rules here would
    /// add unreachable branches and a second place for them to drift.
    fn type_expr_consuming_result(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        self.reject_owned_view_value(expr, locals, "an owned aggregate")?;
        if let Some(array) = self.fixed_literal_type(expr, locals, expected)? {
            return Ok(array);
        }
        match &expr.kind {
            ExprKind::Group(inner) => self.type_expr_consuming_result(inner, locals, expected),
            ExprKind::Cast { expr: inner, .. } => {
                let ty = self.type_of_expr_hint(expr, locals, expected)?;
                // An Array cast reads its operand and gives a new Array.
                if array_element_type(&ty).is_none() {
                    self.consume_direct_read_expr(inner, locals)?;
                }
                Ok(ty)
            }
            ExprKind::Try(inner) => {
                let ty = self.type_of_expr_hint(expr, locals, expected)?;
                self.consume_value_expr(inner, locals)?;
                Ok(ty)
            }
            ExprKind::Tuple(elements) => {
                let expected_elements = match expected {
                    Some(Type::Tuple(expected_elements))
                        if expected_elements.len() == elements.len() =>
                    {
                        Some(expected_elements.as_slice())
                    }
                    _ => None,
                };
                let element_types = elements
                    .iter()
                    .enumerate()
                    .map(|(index, element)| {
                        self.type_expr_consuming_result(
                            element,
                            locals,
                            expected_elements.and_then(|types| types.get(index)),
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                if let Some((index, _)) = element_types
                    .iter()
                    .enumerate()
                    .find(|(_, ty)| type_contains_loan_closure(ty))
                {
                    return Err(Diagnostic::coded_at(
                        "AU3010",
                        elements[index].span,
                        "a closure containing a live view cannot be stored in an aggregate",
                    )
                    .with_help(
                        "keep the loan closure in its matching inferred local and call it directly",
                    ));
                }
                Ok(Type::Tuple(element_types))
            }
            ExprKind::List(elements) => {
                let mut element_ty = expected.and_then(vec_element_type).cloned();
                for element in elements {
                    let actual =
                        self.type_expr_consuming_result(element, locals, element_ty.as_ref())?;
                    if type_contains_loan_closure(&actual) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            element.span,
                            "a closure containing a live view cannot be stored in a collection",
                        )
                        .with_help(
                            "keep the loan closure in its matching inferred local and call it directly",
                        ));
                    }
                    element_ty.get_or_insert(actual);
                }
                Ok(Type::Named(
                    "list".to_string(),
                    vec![element_ty.unwrap_or(Type::Unit)],
                ))
            }
            ExprKind::Set(elements) => {
                let mut element_ty = expected.and_then(set_element_type).cloned();
                for element in elements {
                    let actual =
                        self.type_expr_consuming_result(element, locals, element_ty.as_ref())?;
                    if type_contains_loan_closure(&actual) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            element.span,
                            "a closure containing a live view cannot be stored in a collection",
                        ));
                    }
                    element_ty.get_or_insert(actual);
                }
                Ok(Type::Named(
                    "set".to_string(),
                    vec![element_ty.unwrap_or(Type::Unit)],
                ))
            }
            ExprKind::Map(entries) => {
                if entries.is_empty() {
                    if let Some(Type::Named(name, args)) = expected {
                        if name == "set" && args.len() == 1 {
                            return Ok(Type::Named("set".to_string(), vec![args[0].clone()]));
                        }
                    }
                }
                let mut key_ty = expected
                    .and_then(map_key_value_types)
                    .map(|(key_ty, _)| key_ty.clone());
                let mut value_ty = expected
                    .and_then(map_key_value_types)
                    .map(|(_, value_ty)| value_ty.clone());
                for entry in entries {
                    let actual_key =
                        self.type_expr_consuming_result(&entry.key, locals, key_ty.as_ref())?;
                    if type_contains_loan_closure(&actual_key) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            entry.key.span,
                            "a closure containing a live view cannot be stored in a collection",
                        ));
                    }
                    key_ty.get_or_insert(actual_key);
                    let actual_value =
                        self.type_expr_consuming_result(&entry.value, locals, value_ty.as_ref())?;
                    if type_contains_loan_closure(&actual_value) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            entry.value.span,
                            "a closure containing a live view cannot be stored in a collection",
                        ));
                    }
                    value_ty.get_or_insert(actual_value);
                }
                Ok(Type::Named(
                    "dict".to_string(),
                    vec![
                        key_ty.clone().unwrap_or(Type::Unit),
                        value_ty.clone().unwrap_or(Type::Unit),
                    ],
                ))
            }
            ExprKind::Comprehension { output, clauses } => {
                self.type_of_comprehension(output, clauses, expr.span, locals, expected)
            }
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                self.type_of_expr(condition, locals)?;
                let (when_true, when_false) = self.condition_narrowing(condition, locals)?;
                let mut then_locals = locals.clone();
                self.apply_narrowing(&when_true, &mut then_locals);
                let mut else_locals = locals.clone();
                self.apply_narrowing(&when_false, &mut else_locals);
                let result_ty = self.conditional_result_hint(
                    then_expr,
                    else_expr,
                    &then_locals,
                    &else_locals,
                    expected,
                )?;
                if type_contains_loan_closure(&result_ty) {
                    return Err(Diagnostic::coded_at(
                        "AU3010",
                        expr.span,
                        "a closure containing a live view cannot be selected by a conditional",
                    )
                    .with_help(
                        "keep the loan closure in its matching inferred local and call it directly",
                    ));
                }
                self.type_expr_consuming_result(then_expr, &mut then_locals, Some(&result_ty))?;
                self.type_expr_consuming_result(else_expr, &mut else_locals, Some(&result_ty))?;
                self.merge_control_flow_moves(locals, &[&then_locals, &else_locals]);
                Ok(result_ty)
            }
            ExprKind::Member { object, field } if Self::member_projects_branch_result(object) => {
                let (_, member_ty) =
                    self.type_member_result_consuming(object, field, expr.span, locals, None)?;
                Ok(member_ty)
            }
            ExprKind::Match {
                scrutinee,
                capability,
                arms,
            } => {
                let result = self.type_of_match_expr(
                    MatchExprParts {
                        scrutinee,
                        borrow_mode: *capability,
                        arms,
                        span: expr.span,
                    },
                    locals,
                    expected,
                    BranchResultUse::Consumed,
                )?;
                if type_contains_loan_closure(&result) {
                    return Err(Diagnostic::coded_at(
                        "AU3010",
                        expr.span,
                        "a closure containing a live view cannot be selected by a match expression",
                    ));
                }
                Ok(result)
            }
            _ => {
                let ty = self.type_of_expr_hint(expr, locals, expected)?;
                self.consume_value_expr_raw(expr, locals)?;
                Ok(ty)
            }
        }
    }

    fn type_member_result_consuming(
        &self,
        object: &Expr,
        field: &str,
        member_span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        expected_object: Option<&Type>,
    ) -> Result<(Type, Type)> {
        match &object.kind {
            ExprKind::Group(inner) => self.type_member_result_consuming(
                inner,
                field,
                member_span,
                locals,
                expected_object,
            ),
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                self.type_of_expr(condition, locals)?;
                let (when_true, when_false) = self.condition_narrowing(condition, locals)?;
                let mut then_locals = locals.clone();
                self.apply_narrowing(&when_true, &mut then_locals);
                let mut else_locals = locals.clone();
                self.apply_narrowing(&when_false, &mut else_locals);
                let object_ty = self.conditional_result_hint(
                    then_expr,
                    else_expr,
                    &then_locals,
                    &else_locals,
                    expected_object,
                )?;

                let (_, then_member_ty) = self.type_member_result_consuming(
                    then_expr,
                    field,
                    member_span,
                    &mut then_locals,
                    Some(&object_ty),
                )?;

                self.type_member_result_consuming(
                    else_expr,
                    field,
                    member_span,
                    &mut else_locals,
                    Some(&object_ty),
                )?;
                self.merge_control_flow_moves(locals, &[&then_locals, &else_locals]);
                Ok((object_ty, then_member_ty))
            }
            ExprKind::Match {
                scrutinee,
                capability,
                arms,
            } => {
                let object_ty = self.type_of_match_expr(
                    MatchExprParts {
                        scrutinee,
                        borrow_mode: *capability,
                        arms,
                        span: object.span,
                    },
                    locals,
                    expected_object,
                    BranchResultUse::ProjectedField(ProjectedField {
                        name: field,
                        span: member_span,
                    }),
                )?;
                let member_ty = self.resolve_member_type(&object_ty, field, member_span)?;
                Ok((object_ty, member_ty))
            }
            _ => {
                let object_ty = self.type_of_member_object_expr(object, locals)?;
                if let Some(expected_object) = expected_object {
                    if object_ty != *expected_object {
                        return Ok((
                            object_ty.clone(),
                            self.resolve_member_type(&object_ty, field, member_span)?,
                        ));
                    }
                }
                let member_ty = self.resolve_member_type(&object_ty, field, member_span)?;
                let member_expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(object.clone()),
                        field: field.to_string(),
                    },
                    span: member_span,
                };
                if !self.is_payload_free_variant_expr(&member_expr) {
                    self.consume_typed_member_value_expr(
                        &member_expr,
                        object,
                        field,
                        &object_ty,
                        &member_ty,
                        locals,
                    )?;
                }
                Ok((object_ty, member_ty))
            }
        }
    }

    /// Whether a place rooted at a returned-view call selects a list element
    /// or dictionary entry. Fields and tuple positions are fixed projections
    /// of the returned view; an element selection needs a bound view first.
    fn selects_returned_view_element(
        &self,
        expr: &Expr,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<bool> {
        match &grouped_expr(expr).kind {
            ExprKind::Member { object, .. } => self.selects_returned_view_element(object, locals),
            ExprKind::Index { object, .. } => {
                if !matches!(
                    self.type_of_expr_without_move_state(object, locals, None)?,
                    Type::Tuple(_)
                ) {
                    return Ok(true);
                }
                self.selects_returned_view_element(object, locals)
            }
            _ => Ok(false),
        }
    }

    fn type_of_expr_without_move_state(
        &self,
        expr: &Expr,
        locals: &HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        let mut snapshot = locals.clone();
        for binding in snapshot.values_mut() {
            binding.moved = false;
            binding.moved_at = None;
            binding.moved_fields.clear();
            binding.stale_match_borrow_place = None;
        }
        let saved_entries = std::mem::take(&mut *self.expr_result_entries.borrow_mut());
        let result = self.type_of_expr_hint(expr, &mut snapshot, expected);
        *self.expr_result_entries.borrow_mut() = saved_entries;
        result
    }

    fn is_contextual_none_expr(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Name(name) => name == "None",
            ExprKind::Group(inner) => Self::is_contextual_none_expr(inner),
            _ => false,
        }
    }

    fn is_integer_literal_expr(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Int(_) => true,
            ExprKind::Group(inner) => Self::is_integer_literal_expr(inner),
            ExprKind::Unary {
                op: UnaryOp::Neg,
                expr: inner,
            } => matches!(inner.kind, ExprKind::Int(_)),
            _ => false,
        }
    }

    fn is_literal_arithmetic_expr(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Int(_) | ExprKind::Float(_) => true,
            ExprKind::Group(inner) | ExprKind::Unary { expr: inner, .. } => {
                Self::is_literal_arithmetic_expr(inner)
            }
            ExprKind::Binary { left, right, .. } => {
                Self::is_literal_arithmetic_expr(left) && Self::is_literal_arithmetic_expr(right)
            }
            _ => false,
        }
    }

    fn is_float_literal_expr(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Float(_) => true,
            ExprKind::Group(inner) => Self::is_float_literal_expr(inner),
            _ => false,
        }
    }

    fn collect_pattern_binding_names(pattern: &Pattern, names: &mut BTreeSet<String>) {
        match pattern {
            Pattern::Type(pattern) => {
                names.insert(pattern.binding.name.clone());
            }
            Pattern::Or(pattern) => {
                for alternative in &pattern.alternatives {
                    Self::collect_pattern_binding_names(alternative, names);
                }
            }
            Pattern::Binding(binding) => {
                names.insert(binding.name.clone());
            }
            Pattern::Tuple(tuple) => {
                for element in &tuple.elements {
                    Self::collect_pattern_binding_names(element, names);
                }
            }
            Pattern::Variant(variant) => {
                for subpattern in &variant.subpatterns {
                    Self::collect_pattern_binding_names(subpattern, names);
                }
            }
            Pattern::Sequence(sequence) => {
                for element in &sequence.elements {
                    Self::collect_pattern_binding_names(element, names);
                }
            }
            Pattern::Class(class) => {
                for field in &class.fields {
                    Self::collect_pattern_binding_names(&field.pattern, names);
                }
            }
            Pattern::Rest(rest) => {
                if let Some(name) = &rest.name {
                    names.insert(name.clone());
                }
            }
            Pattern::Literal(_) | Pattern::Wildcard(_) => {}
        }
    }

    /// Infers one result type for a conditional expression's arms. Each arm
    /// is guessed under its own locals so `is None` narrowing facts from the
    /// condition apply to the arm they select.
    fn conditional_result_hint(
        &self,
        then_expr: &Expr,
        else_expr: &Expr,
        then_locals: &HashMap<String, LocalBinding>,
        else_locals: &HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if let Some(expected) = expected {
            return Ok(expected.clone());
        }

        if let ExprKind::Group(inner) = &then_expr.kind {
            return self.conditional_result_hint(inner, else_expr, then_locals, else_locals, None);
        }
        if let ExprKind::Group(inner) = &else_expr.kind {
            return self.conditional_result_hint(then_expr, inner, then_locals, else_locals, None);
        }
        if let (ExprKind::Tuple(then_elements), ExprKind::Tuple(else_elements)) =
            (&then_expr.kind, &else_expr.kind)
        {
            if then_elements.len() == else_elements.len() {
                let element_types = then_elements
                    .iter()
                    .zip(else_elements)
                    .map(|(then_element, else_element)| {
                        self.conditional_result_hint(
                            then_element,
                            else_element,
                            then_locals,
                            else_locals,
                            None,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                return Ok(Type::Tuple(element_types));
            }
        }
        if let (ExprKind::List(then_elements), ExprKind::List(else_elements)) =
            (&then_expr.kind, &else_expr.kind)
        {
            if !then_elements.is_empty() && then_elements.len() == else_elements.len() {
                let element_types = then_elements
                    .iter()
                    .zip(else_elements)
                    .map(|(then_element, else_element)| {
                        self.conditional_result_hint(
                            then_element,
                            else_element,
                            then_locals,
                            else_locals,
                            None,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                if let Some(element_ty) = element_types.first() {
                    if element_types.iter().all(|actual| actual == element_ty) {
                        return Ok(Type::Named("list".to_string(), vec![element_ty.clone()]));
                    }
                }
            }
        }
        if let (ExprKind::Set(then_elements), ExprKind::Set(else_elements)) =
            (&then_expr.kind, &else_expr.kind)
        {
            if !then_elements.is_empty() && then_elements.len() == else_elements.len() {
                let element_types = then_elements
                    .iter()
                    .zip(else_elements)
                    .map(|(then_element, else_element)| {
                        self.conditional_result_hint(
                            then_element,
                            else_element,
                            then_locals,
                            else_locals,
                            None,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                if let Some(element_ty) = element_types.first() {
                    if element_types.iter().all(|actual| actual == element_ty) {
                        return Ok(Type::Named("set".to_string(), vec![element_ty.clone()]));
                    }
                }
            }
        }
        if let (ExprKind::Map(then_entries), ExprKind::Map(else_entries)) =
            (&then_expr.kind, &else_expr.kind)
        {
            if !then_entries.is_empty() && then_entries.len() == else_entries.len() {
                let entry_types = then_entries
                    .iter()
                    .zip(else_entries)
                    .map(|(then_entry, else_entry)| {
                        Ok((
                            self.conditional_result_hint(
                                &then_entry.key,
                                &else_entry.key,
                                then_locals,
                                else_locals,
                                None,
                            )?,
                            self.conditional_result_hint(
                                &then_entry.value,
                                &else_entry.value,
                                then_locals,
                                else_locals,
                                None,
                            )?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                if let Some((key_ty, value_ty)) = entry_types.first() {
                    if entry_types.iter().all(|(actual_key, actual_value)| {
                        actual_key == key_ty && actual_value == value_ty
                    }) {
                        return Ok(Type::Named(
                            "dict".to_string(),
                            vec![key_ty.clone(), value_ty.clone()],
                        ));
                    }
                }
            }
        }

        let then_guess = self.type_of_expr_without_move_state(then_expr, then_locals, None);
        let else_guess = self.type_of_expr_without_move_state(else_expr, else_locals, None);
        let (then_ty, else_ty) = match (then_guess, else_guess) {
            (Ok(then_ty), Ok(else_ty)) => (then_ty, else_ty),
            (Err(_), Ok(else_ty)) => return Ok(else_ty),
            (Ok(then_ty), Err(_)) => return Ok(then_ty),
            (Err(error), Err(_)) => return Err(error),
        };

        if then_ty == else_ty {
            same_callable_contracts(&then_ty, &else_ty)
                .map_err(|reason| callable_contract_mismatch(else_expr.span, reason))?;
            return Ok(then_ty);
        }
        let then_adopts_else = self
            .type_of_expr_without_move_state(then_expr, then_locals, Some(&else_ty))
            .is_ok_and(|actual| actual == else_ty);
        let else_adopts_then = self
            .type_of_expr_without_move_state(else_expr, else_locals, Some(&then_ty))
            .is_ok_and(|actual| actual == then_ty);
        match (then_adopts_else, else_adopts_then) {
            (true, false) => return Ok(else_ty),
            (false, true) => return Ok(then_ty),
            _ => {}
        }
        if Self::is_contextual_none_expr(then_expr) {
            return Ok(else_ty);
        }
        if Self::is_contextual_none_expr(else_expr) {
            return Ok(then_ty);
        }
        if Self::is_integer_literal_expr(then_expr)
            && (is_float_type(&else_ty) || is_integer_type(&else_ty))
        {
            return Ok(else_ty);
        }
        if Self::is_integer_literal_expr(else_expr)
            && (is_float_type(&then_ty) || is_integer_type(&then_ty))
        {
            return Ok(then_ty);
        }
        if Self::is_float_literal_expr(then_expr)
            && !Self::is_float_literal_expr(else_expr)
            && is_float_type(&else_ty)
        {
            return Ok(else_ty);
        }
        if Self::is_float_literal_expr(else_expr)
            && !Self::is_float_literal_expr(then_expr)
            && is_float_type(&then_ty)
        {
            return Ok(then_ty);
        }
        Ok(then_ty)
    }

    /// Resolves a trait method on a union receiver (ADR-0052 A8): every
    /// member must implement the same trait specialization with one
    /// contract after substituting that member for `Self`. Dispatch then
    /// selects the active member at run time.
    fn union_trait_method(
        &self,
        union: &UnionType,
        receiver_ty: &Type,
        field: &str,
        span: crate::diag::Span,
    ) -> Result<Option<UnionTraitMethod>> {
        let mut resolved = Vec::new();
        let mut missing = Vec::new();
        for member in &union.members {
            match self.trait_method_for_concrete_type(member, field, span)? {
                Some((trait_impl, method, substitutions)) => {
                    resolved.push((member.clone(), trait_impl, method, substitutions));
                }
                None => missing.push(member.to_string()),
            }
        }
        if resolved.is_empty() {
            return Ok(None);
        }
        if !missing.is_empty() {
            return Err(Diagnostic::coded_at(
                "AU2999",
                span,
                format!(
                    "method `{field}` is not implemented by every member of `{receiver_ty}`: `{}` has no implementation",
                    missing.join("`, `")
                ),
            )
            .with_help("select the member with a type pattern first, or implement the trait for every member"));
        }
        let contract = |trait_impl: &TraitImplInfo,
                        method: &TraitImplMethodInfo,
                        substitutions: &HashMap<String, Type>| {
            (
                trait_impl.trait_name.clone(),
                trait_impl
                    .trait_args
                    .iter()
                    .map(|arg| substitute_type(arg, substitutions))
                    .collect::<Vec<_>>(),
                method.decl.receiver,
                method.signature.param_passings.clone(),
                method
                    .signature
                    .params
                    .iter()
                    .map(|param| substitute_type(param, substitutions))
                    .collect::<Vec<_>>(),
                substitute_type(&method.signature.return_type, substitutions),
            )
        };
        let (first_member, first_impl, first_method, first_substitutions) = &resolved[0];
        let first_contract = contract(first_impl, first_method, first_substitutions);
        for (member, trait_impl, method, substitutions) in &resolved[1..] {
            let candidate = contract(trait_impl, method, substitutions);
            if candidate != first_contract {
                return Err(Diagnostic::coded_at(
                    "AU2999",
                    span,
                    format!(
                        "method `{field}` on `{receiver_ty}` has different contracts for `{first_member}` and `{member}`; select the member with a type pattern first"
                    ),
                )
                .with_help("a union dispatches a trait method only when every member shares one trait specialization, receiver mode, parameter contract, and result type"));
            }
        }
        let (_, _, method, substitutions) = resolved.swap_remove(0);
        let (_, _, receiver, param_passings, param_types, return_type) = first_contract;
        Ok(Some(UnionTraitMethod {
            receiver,
            decl_type_params: method.decl.type_params.clone(),
            decl_params: method.decl.params.clone(),
            param_passings,
            param_types,
            return_type,
            type_param_bounds: method.type_param_bounds.clone(),
            rng_clone_safe_type_params: method.signature.rng_clone_safe_type_params.clone(),
            array_equality_safe_type_params: method
                .signature
                .array_equality_safe_type_params
                .clone(),
            substitutions,
        }))
    }

    /// Types one operand of a binary expression under its hint. For `==` and
    /// `!=` against a union, a member operand is injected for the comparison
    /// only; an operand that is not a member reports AU2003 as an
    /// incomparable pair rather than a failed injection (ADR-0052 A6).
    fn type_equality_operand(
        &self,
        op: BinaryOp,
        operand: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        hint: Option<&Type>,
    ) -> Result<Type> {
        // The hint types a literal; it is no requirement. In `[0] *
        // box.size()` and `gap * count()` the operands have different types,
        // so a call that gives another type than the hint keeps its own, and
        // the operator decides whether the two go together.
        let is_leaf = matches!(
            operand.kind,
            ExprKind::Name(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::String(_)
        );
        let before = (hint.is_some() && !is_leaf).then(|| locals.clone());
        match self.type_of_expr_hint(operand, locals, hint) {
            Err(error)
                if before.is_some()
                    && error.message.starts_with(callables::RESULT_MISMATCH)
                    && hint.is_some_and(|hint| {
                        error.message.ends_with(&format!("found `{hint}`"))
                    }) =>
            {
                let mut unhinted = before.expect("checked above");
                let Ok(ty) = self.type_of_expr_hint(operand, &mut unhinted, None) else {
                    return Err(error);
                };
                *locals = unhinted;
                Ok(ty)
            }
            Err(error)
                if matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
                    && error.code == "AU2010"
                    && matches!(hint, Some(Type::Union(_))) =>
            {
                let union_ty = hint.expect("checked union hint");
                let actual = self
                    .type_of_expr_without_move_state(operand, locals, None)
                    .map(|ty| ty.to_string())
                    .unwrap_or_else(|_| "the other operand".to_string());
                Err(Diagnostic::coded_at(
                    "AU2003",
                    operand.span,
                    format!(
                        "cannot compare `{union_ty}` and `{actual}`: expected the same union type or an eligible member"
                    ),
                )
                .with_help("compare a direct member value, or select the member with a type pattern first"))
            }
            other => other,
        }
    }

    /// Checks the index or key that selects the element a `view` lends, as
    /// a read of the element does. The place of a view names only which
    /// collection it selects from.
    fn check_viewed_selection(
        &self,
        source: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        match &source.kind {
            ExprKind::Group(inner) => self.check_viewed_selection(inner, locals),
            ExprKind::Member { object, .. } => self.check_viewed_selection(object, locals),
            ExprKind::Index { .. } => self.type_of_member_object_expr(source, locals).map(|_| ()),
            _ => Ok(()),
        }
    }

    fn equality_operand_hint(
        &self,
        left: &Expr,
        right: &Expr,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<Type> {
        self.conditional_result_hint(left, right, locals, locals, None)
            .ok()
    }

    fn result_consumption_needs_replay(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Member { object, .. } => Self::member_projects_branch_result(object),
            kind => matches!(
                kind,
                ExprKind::Group(_)
                    | ExprKind::Cast { .. }
                    | ExprKind::Tuple(_)
                    | ExprKind::List(_)
                    | ExprKind::Set(_)
                    | ExprKind::Map(_)
                    | ExprKind::Comprehension { .. }
                    | ExprKind::Conditional { .. }
                    | ExprKind::Match { .. }
                    | ExprKind::Try(_)
            ),
        }
    }

    /// A member access only needs branch-aware result consumption when its
    /// object is a branching expression whose owned result is produced by more
    /// than one arm. Ordinary member paths — including module-qualified and
    /// enum-variant paths, which are not value objects at all — keep using the
    /// direct consumption path.
    fn member_projects_branch_result(object: &Expr) -> bool {
        match &object.kind {
            ExprKind::Group(inner) => Self::member_projects_branch_result(inner),
            ExprKind::Conditional { .. } | ExprKind::Match { .. } => true,
            _ => false,
        }
    }

    /// Checks the target of a task start and the arguments that follow it,
    /// `args[target_index..]`: the target is a function, closure, or stored
    /// task target, every argument and capture is Transfer and moves into
    /// the child, and so is the result. Returns the child's result type.
    /// `control.recover` runs its function under the same rules.
    fn type_check_task_target(
        &self,
        args: &[Argument],
        target_index: usize,
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        let required_count = target_index + 1;
        let callable = match self.resolve_spawn_callable(&args[target_index].value) {
            Ok(callable) => callable,
            Err(named_target_error) => {
                if named_target_error.code == "AU2999"
                    && named_target_error.message.starts_with("extern function `")
                {
                    return Err(named_target_error);
                }
                let target_ty = self.type_of_expr(&args[target_index].value, locals)?;
                let (params, return_type, closure_captures) = match &target_ty {
                    Type::Function {
                        params,
                        return_type,
                    } => (params.clone(), return_type.clone(), None),
                    Type::Closure {
                        params,
                        return_type,
                        captures,
                        ..
                    } => (
                        params.as_ref().clone(),
                        return_type.clone(),
                        Some(captures.as_slice()),
                    ),
                    // A stored target is admitted only as a
                    // `TaskCallable`, whose packing proved every
                    // capture Transfer (C8); an ordinary erased
                    // `Callable` hides its environment.
                    Type::Callable(callable) => {
                        if !callable.task {
                            return Err(Diagnostic::coded_at(
                                                            "AU3008",
                                                            args[target_index].span,
                                                            format!(
                                                                "task target of type `{target_ty}` hides its environment and is not Transfer"
                                                            ),
                                                        )
                                                        .with_help(
                                                            "pack the closure as `TaskCallable[...]`, which proves every capture Transfer when it is created",
                                                        ));
                        }
                        (
                            callable.params.clone(),
                            Box::new(callable.return_type.clone()),
                            None,
                        )
                    }
                    _ => return Err(named_target_error),
                };
                if let Some(captures) = closure_captures {
                    if let Some(reason) = self.transfer_failure(&target_ty) {
                        let target_label = match &args[target_index].value.kind {
                            ExprKind::Name(name) => {
                                format!("task target `{name}`")
                            }
                            _ => "task closure target".to_string(),
                        };
                        let mut diagnostic = Diagnostic::coded_at(
                            "AU3008",
                            args[target_index].span,
                            format!("{target_label} cannot cross a task boundary because {reason}"),
                        );
                        if let Some(capture) = captures
                            .iter()
                            .find(|capture| self.transfer_failure(&capture.ty).is_some())
                        {
                            diagnostic = diagnostic.with_secondary(
                                capture.span,
                                format!("capture `{}` is created here", capture.name),
                            );
                        }
                        return Err(diagnostic.with_help(
                                                    "task closures may capture only owned Transfer data; keep capabilities and host resources on their owning worker",
                                                ));
                    }
                };
                if let Some(index) = params
                    .iter()
                    .position(|param| param.passing == ReceiverKind::BorrowMut)
                {
                    return Err(Diagnostic::coded_at(
                                                "AU3002",
                                                args[target_index].span,
                                                format!(
                                                    "task starting does not support mutable parameter {} on a function value; child tasks cannot write back through the starting call frame",
                                                    index + 1,
                                                ),
                                            ));
                }
                let spawn_args = &args[required_count..];
                let capture_params = params
                    .iter()
                    .map(|param| FunctionParamContract {
                        keyword_only: param.keyword_only,
                        name: param.name.clone(),
                        ty: param.ty.clone(),
                        passing: ReceiverKind::Value,
                        has_default: param.has_default,
                    })
                    .collect::<Vec<_>>();
                // A view result borrows the child's arguments; the
                // child's result must be an owned value (C8).
                if matches!(return_type.as_ref(), Type::ReturnedView(_)) {
                    return Err(Diagnostic::coded_at(
                                                "AU3008",
                                                args[target_index].span,
                                                format!(
                                                    "task target of type `{target_ty}` returns a view of its arguments; the child's result must be an owned value"
                                                ),
                                            )
                                            .with_help(
                                                "return an owned value or a clone from the task target",
                                            ));
                }
                let checked_return = self.type_check_function_value_args(
                    &capture_params,
                    &return_type,
                    spawn_args,
                    span,
                    locals,
                    None,
                )?;
                // Bind the supplied arguments to their contract slots
                // first: a named argument proves Transfer for the slot
                // it binds, and an omitted default still crosses the
                // boundary with its declared type.
                let contract_slots = params
                    .iter()
                    .map(|param| {
                        let slot = if param.has_default {
                            crate::call::CallableParam::optional(&param.name)
                        } else {
                            crate::call::CallableParam::required(&param.name)
                        };
                        if param.keyword_only {
                            slot.keyword_only()
                        } else {
                            slot
                        }
                    })
                    .collect::<Vec<_>>();
                let bound_slots = bind_call_arguments(
                    "function value",
                    &contract_slots,
                    spawn_args,
                    span,
                    CallConvention::PositionalOrNamed,
                )?;
                for (index, (param, argument)) in params.iter().zip(bound_slots).enumerate() {
                    let label = if param.name.is_empty() {
                        format!("task argument {} for function value", index + 1)
                    } else {
                        format!("task argument `{}`", param.name)
                    };
                    let value_span = argument
                        .map(|argument| argument.span)
                        .unwrap_or(args[target_index].span);
                    self.require_transfer(&param.ty, label, value_span)?;
                }
                self.require_transfer(
                    &checked_return,
                    format!("task result `{checked_return}`"),
                    args[target_index].span,
                )?;
                if closure_captures.is_some() || matches!(target_ty, Type::Callable(_)) {
                    self.consume_value_expr(&args[target_index].value, locals)?;
                }
                return Ok(checked_return);
            }
        };
        self.require_task_startable_function(
            &callable.display_name,
            &callable.decl.params,
            &callable.signature.param_passings,
            args[target_index].span,
        )?;
        let spawn_args = &args[required_count..];
        for (index, argument) in spawn_args.iter().enumerate() {
            if self
                .direct_view_value_kind(&argument.value, locals)?
                .is_some()
            {
                return Err(Diagnostic::coded_at(
                                            "AU3008",
                                            argument.span,
                                            format!(
                                                "view argument {} cannot cross a task boundary",
                                                index + 1
                                            ),
                                        )
                                        .with_help(
                                            "pass an explicit owned copy or clone whose lifetime is independent of the view",
                                        ));
            }
        }
        if callable.decl.view_return.is_some() {
            return Err(Diagnostic::coded_at(
                                        "AU3008",
                                        args[target_index].span,
                                        format!(
                                            "task target `{}` returns a view of its arguments; the child's result must be an owned value",
                                            callable.display_name
                                        ),
                                    )
                                    .with_secondary(
                                        callable.decl.return_type.span,
                                        "task target return type is declared here",
                                    )
                                    .with_help(
                                        "return an owned value or a clone from the task target",
                                    ));
        }
        let capture_passings = vec![ReceiverKind::Value; callable.signature.param_passings.len()];
        let checked_callable = self.type_check_callable_args_detailed(
            &callable.display_name,
            &callable.decl.type_params,
            &callable.decl.params,
            &capture_passings,
            &callable.signature.params,
            &callable.signature.return_type,
            &callable.type_param_bounds,
            &callable.signature.rng_clone_safe_type_params,
            &callable.signature.array_equality_safe_type_params,
            spawn_args,
            span,
            locals,
            None,
            callable.seed_substitutions,
            ClosureArgumentPolicy::Reject,
        )?;
        let transfer_args = bind_call_arguments(
            &callable.display_name,
            &callable_params_from_decl(&callable.decl.params),
            spawn_args,
            span,
            CallConvention::PositionalOrNamed,
        )?;
        for (index, (argument, param)) in transfer_args
            .into_iter()
            .zip(callable.decl.params.iter())
            .enumerate()
        {
            let value_span = argument
                .map(|argument| argument.span)
                .or_else(|| param.default.as_ref().map(|default| default.span))
                .unwrap_or(param.span);
            if argument.is_some_and(|argument| {
                self.borrow_call_place(&argument.value)
                    .and_then(|place| locals.get(&place.root))
                    .is_some_and(|binding| binding.view.is_some())
            }) {
                return Err(Diagnostic::coded_at(
                                            "AU3008",
                                            value_span,
                                            format!(
                                                "view argument `{}` cannot cross a task boundary",
                                                param.name
                                            ),
                                        )
                                        .with_help(
                                            "pass an explicit owned copy or clone whose lifetime is independent of the view",
                                        ));
            }
            let concrete_param = checked_callable.params.get(index).ok_or_else(|| {
                Diagnostic::at(span, "internal error: task parameter type is missing")
            })?;
            self.require_transfer(
                concrete_param,
                format!("task argument `{}`", param.name),
                value_span,
            )
            .map_err(|diagnostic| {
                diagnostic.with_secondary(
                    param.span,
                    format!("task parameter `{}` is declared here", param.name),
                )
            })?;
        }
        self.require_transfer(
            &checked_callable.return_type,
            format!("task result `{}`", checked_callable.return_type),
            args[target_index].span,
        )
        .map_err(|diagnostic| {
            diagnostic.with_secondary(
                callable.decl.return_type.span,
                "task target return type is declared here",
            )
        })?;
        Ok(checked_callable.return_type)
    }

    /// Checks one callable value against the owned storage type it packs
    /// into, for the explicit constructor and for a typed destination
    /// (ADR-0115). `actual` is the value's own type and `name` is how
    /// diagnostics spell the destination.
    fn check_callable_pack_value(
        &self,
        name: &str,
        callable: &CallableType,
        value: &Expr,
        actual: &Type,
    ) -> Result<()> {
        let contract = callable.contract();
        let (source_kind, source_task_ready) = match actual {
            Type::Callable(source) => {
                let source_contract = source.contract();
                if source_contract != contract {
                    return Err(callable_contract_mismatch(
                        value.span,
                        function_type_mismatch_message(&contract, &source_contract),
                    ));
                }
                check_callable_adapter_positions(&contract, &source_contract)
                    .map_err(|reason| callable_contract_mismatch(value.span, reason))?;
                (source.call_kind, source.task)
            }
            Type::Function { .. } => {
                if *actual != contract {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        value.span,
                        function_type_mismatch_message(&contract, actual),
                    ));
                }
                check_callable_adapter_positions(&contract, actual)
                    .map_err(|reason| callable_contract_mismatch(value.span, reason))?;
                (ClosureCallKind::Repeatable, true)
            }
            Type::Closure {
                captures,
                call_kind,
                ..
            } => {
                if !closure_signature_matches_function(actual, &contract) {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        value.span,
                        function_type_mismatch_message(&contract, actual),
                    ));
                }
                check_callable_adapter_positions(&contract, actual)
                    .map_err(|reason| callable_contract_mismatch(value.span, reason))?;
                if let Some(capture) = captures.iter().find(|capture| {
                    matches!(
                        capture.mode,
                        ClosureCaptureMode::SharedView | ClosureCaptureMode::MutableView
                    )
                }) {
                    return Err(Diagnostic::coded_at(
                        "AU3010",
                        capture.span,
                        format!(
                            "capture `{}` is a live {} loan and cannot be packed into `{}`",
                            capture.name,
                            if capture.mode == ClosureCaptureMode::MutableView {
                                "mutable"
                            } else {
                                "shared"
                            },
                            name
                        ),
                    )
                    .with_help(
                        "move or clone an owned value into the lambda, or keep the loan closure in a local and call it directly",
                    ));
                }
                if callable.task {
                    if let Some((capture, failure)) = captures.iter().find_map(|capture| {
                        self.transfer_failure(&capture.ty)
                            .map(|failure| (capture, failure))
                    }) {
                        return Err(Diagnostic::coded_at(
                            "AU3008",
                            capture.span,
                            format!(
                                "capture `{}` of type `{}` is not Transfer, so the closure cannot become `{}`: {failure}",
                                capture.name, capture.ty, name
                            ),
                        ));
                    }
                }
                (*call_kind, true)
            }
            _ => {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    value.span,
                    format!(
                        "`{}(...)` expects a function value, lambda, or packed callable, found `{actual}`",
                        name
                    ),
                ));
            }
        };
        if callable.task && !source_task_ready {
            return Err(Diagnostic::coded_at(
                "AU3008",
                value.span,
                format!(
                    "an erased `Callable` cannot become `{}`; its environment was never proven Transfer",
                    name
                ),
            ));
        }
        if !callable.call_kind.admits(source_kind) {
            return Err(callable_contract_mismatch(
                value.span,
                format!(
                    "a {} value cannot be packed as {} `{}`; a call kind may only weaken",
                    source_kind.label(),
                    callable.call_kind.label(),
                    name
                ),
            ));
        }
        Ok(())
    }

    /// Types a value written where owned callable storage is expected
    /// (ADR-0115). A function value, a lambda, a bound method or a closure
    /// packs there under the rules of the explicit constructor. A value that
    /// is packed already, or is not callable, keeps its own type for the
    /// destination to judge.
    fn type_callable_destination(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        callable: &CallableType,
    ) -> Result<Type> {
        let destination = Type::Callable(Box::new(callable.clone()));
        let contract = callable.contract();
        let hint = if matches!(
            expr.kind,
            ExprKind::Lambda { .. } | ExprKind::Member { .. } | ExprKind::Specialize { .. }
        ) {
            &contract
        } else {
            &destination
        };
        let actual = self.type_of_expr_hint_dispatched(expr, locals, Some(hint))?;
        if !matches!(actual, Type::Function { .. } | Type::Closure { .. }) {
            return Ok(actual);
        }
        self.check_callable_pack_value(callable.constructor_name(), callable, expr, &actual)?;
        // A typed destination takes the complete contract as it is. Hiding
        // a default or a name is a restriction, which the constructor makes.
        let exposed = match &actual {
            Type::Closure {
                params,
                return_type,
                ..
            } => Type::Function {
                params: params.as_ref().clone(),
                return_type: return_type.clone(),
            },
            _ => actual,
        };
        check_callable_positions(&contract, &exposed).map_err(|reason| {
            callable_contract_mismatch(
                expr.span,
                format!(
                    "{reason}; declare `type Adapter = {destination}` and use `Adapter(...)` to restrict the value"
                ),
            )
        })?;
        Ok(destination)
    }

    /// `Alias(value)` for a `Callable[...]`/`TaskCallable[...]` alias packs one
    /// callable value into owned erased storage (C1, C2, C8): the value's
    /// contract must be admitted, its call kind may only weaken, loan
    /// captures cannot be packed, and a task callable proves every capture
    /// Transfer. Erasure happens only here; the environment is the closure's
    /// own captured state.
    fn type_of_callable_pack(
        &self,
        name: &str,
        target: &Type,
        callable: &CallableType,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        let [argument] = args else {
            return Err(Diagnostic::coded_at(
                "AU2004",
                span,
                format!(
                    "`{}(...)` packs exactly one callable value, found {} argument{}",
                    name,
                    args.len(),
                    if args.len() == 1 { "" } else { "s" }
                ),
            ));
        };
        if argument.name.is_some() {
            return Err(Diagnostic::coded_at(
                "AU2004",
                argument.span,
                format!("`{}(...)` takes its callable value positionally", name),
            ));
        }
        let contract = callable.contract();
        // A lambda needs the contract as its typing context, and a method
        // value uses it to fix a generic method's type arguments (C6); every
        // other value carries its own callable type.
        let lambda_context = matches!(
            argument.value.kind,
            ExprKind::Lambda { .. } | ExprKind::Member { .. } | ExprKind::Specialize { .. }
        )
        .then_some(&contract);
        let actual =
            self.type_of_expr_hint_uncontracted(&argument.value, locals, lambda_context)?;
        self.check_callable_pack_value(name, callable, &argument.value, &actual)?;
        self.consume_value_expr(&argument.value, locals)?;
        Ok(target.clone())
    }

    /// `Alias(value)` for a thin `def(...)` alias adapts one function value or
    /// capture-free lambda to the alias's complete contract (C5): the value's
    /// contract must be admitted by the alias, and no environment is added.
    fn type_of_thin_alias_adapter(
        &self,
        name: &str,
        target: &Type,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        let [argument] = args else {
            return Err(Diagnostic::coded_at(
                "AU2004",
                span,
                format!(
                    "`{}(...)` adapts exactly one callable value, found {} argument{}",
                    name,
                    args.len(),
                    if args.len() == 1 { "" } else { "s" }
                ),
            ));
        };
        if argument.name.is_some() {
            return Err(Diagnostic::coded_at(
                "AU2004",
                argument.span,
                format!("`{}(...)` takes its callable value positionally", name),
            ));
        }
        let alias_ty = target.clone();
        let actual =
            self.type_of_expr_hint_uncontracted(&argument.value, locals, Some(&alias_ty))?;
        if actual != alias_ty {
            if let Type::Closure { captures, .. } = &actual {
                if !captures.is_empty() {
                    return Err(callable_contract_mismatch(
                        argument.value.span,
                        format!(
                            "thin alias `{}` cannot hold a capturing closure; an owned environment needs `Callable[...]` storage",
                            name
                        ),
                    ));
                }
            }
            if !closure_signature_matches_function(&actual, &alias_ty) {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    argument.value.span,
                    function_type_mismatch_message(&alias_ty, &actual),
                ));
            }
            check_callable_adapter_positions(&alias_ty, &actual)
                .map_err(|reason| callable_contract_mismatch(argument.value.span, reason))?;
        }
        check_callable_adapter_positions(&alias_ty, &actual)
            .map_err(|reason| callable_contract_mismatch(argument.value.span, reason))?;
        self.consume_value_expr(&argument.value, locals)?;
        Ok(alias_ty)
    }

    /// Types an expression against an expected destination type. When the
    /// value is ABI-equal to that destination, every callable position must
    /// have the identical complete contract (Q17 A). Restrictions require
    /// an explicit thin alias adapter or owned callable constructor.
    fn type_of_expr_hint(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        let inferred_hint = self.inferred_branch_hint.replace(false);
        reject_initializer_member(expr)?;
        self.reject_spec_reference(expr, locals)?;
        let actual = self.type_of_expr_hint_uncontracted(expr, locals, expected)?;
        if let Some(expected) = expected {
            self.enforce_callable_destination(expr, expected, &actual)?;
            if inferred_hint {
                return Ok(actual);
            }
            // A closure written where a `def` value is stored becomes that
            // value and shares its environment with every copy (ADR-0200).
            // A closure holding a loan keeps its own type, so the storage
            // rules for loan closures report where it would escape.
            if matches!(expected, Type::Function { .. })
                && closure_signature_matches_function(&actual, expected)
                && !closure_holds_loan(&actual)
            {
                self.check_closure_to_function(expr.span, &actual, expected)?;
                return Ok(expected.clone());
            }
        }
        Ok(actual)
    }

    /// Types the value of a local binding. A closure keeps its own type
    /// there, even under a `def` annotation, so calls through the local
    /// reach it directly; it becomes a `def` value when it is stored.
    fn type_of_binding_value(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        reject_initializer_member(expr)?;
        self.reject_spec_reference(expr, locals)?;
        let actual = self.type_of_expr_hint_uncontracted(expr, locals, expected)?;
        if let Some(expected) = expected {
            self.enforce_callable_destination(expr, expected, &actual)?;
        }
        Ok(actual)
    }

    /// Bare destinations preserve a callable value's complete contract
    /// (ADR-0058, C1): a safe restriction needs an explicit adapter, and
    /// erased storage needs its constructor. Union destinations apply the
    /// same rule against the member the value selects, so `T | None` never
    /// admits what a bare `T` refuses.
    pub(super) fn enforce_callable_destination(
        &self,
        expr: &Expr,
        expected: &Type,
        actual: &Type,
    ) -> Result<()> {
        {
            // A structural function annotation supplies a closure's exposed
            // call contract while the concrete closure retains its captures
            // and call kind. Existing method values cannot lose slot metadata.
            let exposed = match (expected, actual) {
                (
                    Type::Function { .. },
                    Type::Closure {
                        params,
                        return_type,
                        ..
                    },
                ) => Some(Type::Function {
                    params: params.as_ref().clone(),
                    return_type: return_type.clone(),
                }),
                _ => None,
            };
            let exposed = exposed.as_ref().unwrap_or(actual);
            if exposed == expected
                || matches!(
                    (expected, exposed),
                    (Type::Function { .. }, Type::Function { .. })
                        | (Type::Callable(_), Type::Callable(_))
                )
            {
                check_callable_positions(expected, exposed).map_err(|reason| {
                    let admissible = match (expected, actual) {
                        (Type::Callable(destination), Type::Callable(source)) => {
                            destination.call_kind.admits(source.call_kind)
                                && (!destination.task || source.task)
                                && check_callable_adapter_positions(
                                    &destination.contract(),
                                    &source.contract(),
                                )
                                .is_ok()
                        }
                        _ => check_callable_adapter_positions(expected, actual).is_ok(),
                    };
                    if !admissible {
                        return callable_contract_mismatch(expr.span, reason);
                    }
                    let adapter_type = match (expected, actual) {
                        (
                            Type::Function {
                                params,
                                return_type,
                            },
                            Type::Closure {
                                captures,
                                call_kind,
                                ..
                            },
                        ) if !captures.is_empty() => {
                            if captures.iter().any(|capture| {
                                matches!(
                                    capture.mode,
                                    ClosureCaptureMode::SharedView
                                        | ClosureCaptureMode::MutableView
                                )
                            }) {
                                return callable_contract_mismatch(expr.span, reason);
                            }
                            Type::Callable(Box::new(CallableType {
                                task: false,
                                call_kind: *call_kind,
                                params: params.clone(),
                                return_type: (**return_type).clone(),
                            }))
                        }
                        _ => expected.clone(),
                    };
                    let alias = self
                        .type_names
                        .checked_aliases
                        .values()
                        .chain(self.type_names.imported_aliases.values())
                        .find(|alias| alias.target.identical_contract(&adapter_type))
                        .map(|alias| alias.decl.name.as_str());
                    fn type_args_spelling(types: Result<Vec<Type>>) -> String {
                        match types {
                            Ok(types) => {
                                let names: Vec<String> =
                                    types.iter().map(ToString::to_string).collect();
                                names.join(", ")
                            }
                            Err(_) => "...".to_owned(),
                        }
                    }
                    fn spelling(checker: &FunctionChecker<'_>, expr: &Expr) -> String {
                        match &expr.kind {
                            ExprKind::Name(name) => name.clone(),
                            ExprKind::Member { object, field } => {
                                format!("{}.{field}", spelling(checker, object))
                            }
                            ExprKind::Group(inner) => format!("({})", spelling(checker, inner)),
                            ExprKind::Index { object, index } => format!(
                                "{}[{}]",
                                spelling(checker, object),
                                type_args_spelling(checker.explicit_type_args_from_index(index))
                            ),
                            _ => "value".to_owned(),
                        }
                    }
                    let value = spelling(self, expr);
                    let help = match alias {
                        Some(alias) => format!("use the explicit adapter `{alias}({value})`"),
                        None => format!(
                            "declare `type Adapter = {adapter_type}` and use `Adapter({value})`"
                        ),
                    };
                    callable_contract_mismatch(expr.span, format!("{reason}; {help}"))
                })?;
            } else if let (Type::Callable(callable), Type::Closure { .. } | Type::Function { .. }) =
                (expected, actual)
            {
                // Erasure into owned callable storage is explicit (C1): a
                // closure or function value reaches `Callable[...]` only
                // through the constructor call.
                return Err(callable_contract_mismatch(
                    expr.span,
                    format!(
                        "implicit erased storage; `{actual}` becomes `{expected}` only through an explicit `{}(...)` constructor call",
                        callable.constructor_name()
                    ),
                ));
            }
        }
        Ok(())
    }

    fn type_of_expr_hint_uncontracted(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        let depth = self.expr_typing_depth.get();
        if depth == 0 {
            self.mark_borrowed_receivers(expr);
        }
        self.expr_typing_depth.set(depth + 1);
        let result = self.type_of_expr_hint_marked(expr, locals, expected);
        self.expr_typing_depth.set(depth);
        if let Ok(actual) = &result {
            iterator_fast::note_type(self.module_name, expr, actual);
            self.note_iterator(expr, actual, locals);
        }
        result
    }

    fn type_of_expr_hint_marked(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if expected.and_then(Type::as_fixed_array).is_some()
            && fixed_arrays::initializer(expr).is_some()
        {
            if Self::result_consumption_needs_replay(expr) {
                self.expr_result_entries.borrow_mut().insert(
                    expr as *const Expr as usize,
                    ExprResultEntry {
                        locals: locals.clone(),
                        expected: expected.cloned(),
                    },
                );
            }
            if let Some(array) = self.fixed_literal_type(expr, locals, expected)? {
                return Ok(array);
            }
        }
        if let Some(Type::Union(union)) = expected {
            if !matches!(
                expr.kind,
                ExprKind::Group(_) | ExprKind::Conditional { .. } | ExprKind::Match { .. }
            ) {
                return self.type_union_injection(expr, locals, union);
            }
        }
        if let Some(trait_object) = expected.filter(|expected| expected.is_trait_object()) {
            if !matches!(
                expr.kind,
                ExprKind::Group(_) | ExprKind::Conditional { .. } | ExprKind::Match { .. }
            ) {
                return self.type_trait_object_conversion(expr, locals, trait_object);
            }
        }
        if let Some(Type::Callable(callable)) = expected {
            if !matches!(
                expr.kind,
                ExprKind::Group(_) | ExprKind::Conditional { .. } | ExprKind::Match { .. }
            ) {
                return self.type_callable_destination(expr, locals, callable);
            }
        }
        self.type_of_expr_hint_dispatched(expr, locals, expected)
    }

    /// Types an expression by its kind, after the conversions a typed
    /// destination applies have been considered.
    fn type_of_expr_hint_dispatched(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if Self::result_consumption_needs_replay(expr) {
            self.expr_result_entries.borrow_mut().insert(
                expr as *const Expr as usize,
                ExprResultEntry {
                    locals: locals.clone(),
                    expected: expected.cloned(),
                },
            );
        }
        match &expr.kind {
            ExprKind::IsNone {
                value,
                operator_span,
                ..
            } => {
                // Any expression may be tested; a place whose type cannot hold
                // `None` is a constant test with once-only evaluation. The
                // tested operand is read as its declared union.
                self.suppress_narrowing.set(true);
                let tested = self.type_of_expr(value, locals);
                self.suppress_narrowing.set(false);
                tested?;
                self.reject_mutable_returned_view_value(value, locals, false)?;
                // The test runs again in a loop, and reads the value anew.
                if let Some(binding) = self
                    .narrowable_place(value)
                    .and_then(|path| locals.get_mut(&path.root))
                {
                    binding
                        .stale_narrowing
                        .retain(|_, stale| stale.tested_at != *operator_span);
                }
                Ok(Type::named("bool"))
            }
            ExprKind::Lambda {
                captures,
                params,
                return_type,
                body,
            } => self.type_of_lambda(
                LambdaTypingRequest {
                    explicit_captures: captures.as_deref(),
                    params,
                    return_annotation: return_type.as_deref(),
                    body,
                    span: expr.span,
                    expected,
                    callable_context: None,
                },
                locals,
            ),
            ExprKind::Name(name) if name == "None" => Ok(Type::Unit),
            ExprKind::Name(name) => {
                if let Some(binding) = locals.get(name) {
                    if binding.local_function == Some(LocalFunctionBinding::RecursiveCall) {
                        return Err(Diagnostic::coded_at(
                            "AU2005",
                            expr.span,
                            "a local function can use itself only as the target of a direct call",
                        ));
                    }
                    self.ensure_pattern_binding_not_stale(name, expr.span, binding)?;
                    self.ensure_matched_place_not_read(
                        &PlacePath::root(name.clone()),
                        expr.span,
                        locals,
                    )?;
                    self.ensure_place_readable(
                        &PlacePath::root(name.clone()),
                        binding.view.as_ref().map(|_| name.as_str()),
                        expr.span,
                        locals,
                    )?;
                    if binding.moved {
                        return Err(self.moved_value_diagnostic(name, expr.span, binding));
                    }
                    if !binding.moved_fields.is_empty() {
                        let mut diagnostic = Diagnostic::at(
                            expr.span,
                            format!("use of partially moved value `{}`", name),
                        );
                        if let Some(origin) = binding.moved_fields.values().next().copied() {
                            diagnostic = diagnostic
                                .with_secondary(origin, "field moved here")
                                .with_help(
                                    "use shared access to the field when ownership is not needed, or call `.clone()` before moving it when an independent value is required",
                                );
                        }
                        return Err(diagnostic);
                    }
                    let declared = binding.ty.clone();
                    if let Some(member) =
                        self.narrowed_type_at(&PlacePath::root(name.clone()), locals)
                    {
                        self.record_narrowed_read(expr.span, name.clone(), &declared, &member);
                        return Ok(member);
                    }
                    return Ok(declared);
                }
                if let Some(function) = self.resolve_function_info(name) {
                    return self.function_value_type(
                        function,
                        expected,
                        None,
                        expr.span,
                        &format!("function `{name}`"),
                        true,
                    );
                }
                if self.resolve_extern_function_info(name).is_some() {
                    return Err(Diagnostic::coded_at(
                        "AU2999",
                        expr.span,
                        format!(
                            "extern function `{name}` is direct-call-only and cannot be used as a function value"
                        ),
                    )
                    .with_help(format!(
                        "call `{name}(...)` synchronously, or write a named Aura wrapper when a function value is required"
                    )));
                }
                if self.resolve_opaque_handle_info(name).is_some() {
                    return Err(Diagnostic::coded_at(
                        "AU2005",
                        expr.span,
                        format!(
                            "opaque FFI handle type `{name}` is not a value and cannot be constructed"
                        ),
                    )
                    .with_help(
                        "obtain opaque handles from extern function returns and pass them only according to the declared handle capability",
                    ));
                }
                if let Some(alias) = self
                    .current_module_namespace()
                    .and_then(|namespace| namespace.all_aliases.get(name))
                    .or_else(|| self.type_names.checked_aliases.get(name))
                    .or_else(|| self.type_names.imported_aliases.get(name))
                {
                    if let Type::Named(target, _) = &alias.target {
                        if self.resolve_class_info(target).is_some()
                            || self.resolve_enum_info(target).is_some()
                        {
                            return Ok(alias.target.clone());
                        }
                    }
                }
                if let Some(class_info) = self.resolve_class_info(name) {
                    return Ok(Type::named(self.canonical_class_name(name, class_info)));
                }
                if let Some(enum_info) = self.resolve_enum_info(name) {
                    return Ok(Type::named(self.canonical_enum_info_name(name, enum_info)));
                }
                match name.as_str() {
                    "True" => Err(Diagnostic::coded_at(
                        "AU2005",
                        expr.span,
                        "unknown name `True`; did you mean `true`?",
                    ).with_pending_fix(crate::diag::PendingFix::Name(name.clone(), Some(name.to_ascii_lowercase())))),
                    "False" => Err(Diagnostic::coded_at(
                        "AU2005",
                        expr.span,
                        "unknown name `False`; did you mean `false`?",
                    ).with_pending_fix(crate::diag::PendingFix::Name(name.clone(), Some(name.to_ascii_lowercase())))),
                    _ if locals.contains_key(&crate::parser::ghost_name(name)) => {
                        Err(Diagnostic::coded_at(
                            "AU2048",
                            expr.span,
                            format!(
                                "`{name}` is a `ghost` local; only `ghost` values, `assert`s, and loop clauses may read it"
                            ),
                        ))
                    }
                    _ => {
                        let candidates = locals.iter().filter(|(_, binding)| !binding.moved).map(|(key, _)| key.as_str());
                        Err(callables::suggest_name(Diagnostic::at(expr.span, format!("unknown name `{}`", name)), name, candidates, false))
                    }
                }
            }
            ExprKind::Int(value) => {
                if let Some(target_ty) = expected.filter(|ty| is_float_type(ty)) {
                    self.validate_float_context_integer_literal(
                        *value, false, target_ty, expr.span,
                    )?;
                    Ok(target_ty.clone())
                } else {
                    let target_ty = expected
                        .filter(|ty| is_integer_type(ty))
                        .cloned()
                        .unwrap_or_else(|| Type::named("int64"));
                    self.validate_integer_literal(*value, &target_ty, expr.span)?;
                    Ok(target_ty)
                }
            }
            ExprKind::DurationNanos(_) => Ok(Type::named("Duration")),
            ExprKind::BuiltinOmitted => Err(Diagnostic::at(
                expr.span,
                "internal builtin omitted-default marker cannot be used as a source expression",
            )),
            ExprKind::Float(_) => Ok(expected
                .filter(|ty| is_float_type(ty))
                .cloned()
                .unwrap_or_else(|| Type::named("float64"))),
            ExprKind::Bool(_) => Ok(Type::named("bool")),
            ExprKind::String(_) => Ok(Type::named("str")),
            ExprKind::FString(parts) => {
                for part in parts {
                    match part {
                        crate::ast::FormatPart::Expr(expr) => {
                            if let Some((value, spec)) = dynamic_format_parts(expr) {
                                self.check_dynamic_format_part(value, spec, locals)?;
                                continue;
                            }
                            let value_type = self.type_of_expr(expr, locals)?;
                            reject_rendered_span(&value_type, expr.span)?;
                        }
                        crate::ast::FormatPart::Formatted {
                            expr,
                            spec,
                            spec_span,
                        } => {
                            let value_type = self.type_of_expr(expr, locals)?;
                            reject_rendered_span(&value_type, expr.span)?;
                            let parsed = parse_format_spec(spec).map_err(|error| {
                                Diagnostic::coded_at("AU1101", *spec_span, error.message)
                            })?;
                            if self.has_custom_display(&value_type) {
                                display::validate_custom_display_format_spec(
                                    &parsed,
                                    &value_type,
                                    *spec_span,
                                )?;
                                continue;
                            }
                            validate_format_spec_for_type(&parsed, &value_type).map_err(|error| {
                                Diagnostic::coded_at("AU2002", *spec_span, error.message).with_help(
                                    "supported codes are d, f, e, x, X, b, o, %, and s; omit the code for ordinary rendering",
                                )
                            })?;
                        }
                        crate::ast::FormatPart::Literal(_) => {}
                    }
                }
                Ok(Type::named("str"))
            }
            ExprKind::Tuple(elements) => {
                let expected_elements = match expected {
                    Some(Type::Tuple(expected_elements))
                        if expected_elements.len() == elements.len() =>
                    {
                        Some(expected_elements.as_slice())
                    }
                    _ => None,
                };
                let element_types = elements
                    .iter()
                    .enumerate()
                    .map(|(index, element)| {
                        let ty = self.type_of_expr_hint(
                            element,
                            locals,
                            expected_elements.and_then(|types| types.get(index)),
                        )?;
                        if type_contains_loan_closure(&ty) {
                            return Err(Diagnostic::coded_at(
                                "AU3010",
                                element.span,
                                "a closure containing a live view cannot be stored in an aggregate",
                            )
                            .with_help(
                                "keep the loan closure in its matching inferred local and call it directly",
                            ));
                        }
                        self.consume_aggregate_literal_element(element, locals)?;
                        Ok(ty)
                    })
                    .collect::<Result<Vec<_>>>()?;
                let ty = Type::Tuple(element_types);
                self.type_names
                    .expansion_budget()
                    .check_inferred(&ty, expr.span)?;
                Ok(ty)
            }
            ExprKind::List(elements) => {
                let mut element_ty = expected.and_then(vec_element_type).cloned();
                for element in elements {
                    let has_contextual_element_type = element_ty.is_some();
                    let actual = if let Some(expected_element_ty) = element_ty.as_ref() {
                        self.type_of_expr_hint(element, locals, Some(expected_element_ty))?
                    } else {
                        self.type_of_expr(element, locals)?
                    };
                    if type_contains_loan_closure(&actual) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            element.span,
                            "a closure containing a live view cannot be stored in a collection",
                        )
                        .with_help(
                            "keep the loan closure in its matching inferred local and call it directly",
                        ));
                    }
                    if !has_contextual_element_type && type_contains_closure_value(&actual) {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            element.span,
                            "capturing closures cannot be stored in collection literals in this language version",
                        )
                        .with_help(
                            "keep the closure in an immutable local and call it directly, or use a named function or capture-free lambda",
                        ));
                    }
                    if let Some(expected_element_ty) = element_ty.as_ref() {
                        if actual != *expected_element_ty {
                            return Err(Diagnostic::at(
                                element.span,
                                format!(
                                    "list literal elements must all have type `{}`, found `{}`",
                                    expected_element_ty, actual
                                ),
                            ));
                        }
                    } else {
                        element_ty = Some(actual);
                    }
                    self.consume_aggregate_literal_element(element, locals)?;
                }
                let Some(element_ty) = element_ty else {
                    return Err(Diagnostic::at(
                        expr.span,
                        "empty list literals require an expected `list[T]` type annotation in the bootstrap compiler",
                    ));
                };
                Ok(Type::Named("list".to_string(), vec![element_ty.clone()]))
            }
            ExprKind::Set(elements) => {
                let mut element_ty = expected.and_then(set_element_type).cloned();
                for element in elements {
                    let has_contextual_element_type = element_ty.is_some();
                    let actual = if let Some(expected_element_ty) = element_ty.as_ref() {
                        self.type_of_expr_hint(element, locals, Some(expected_element_ty))?
                    } else {
                        self.type_of_expr(element, locals)?
                    };
                    if type_contains_loan_closure(&actual) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            element.span,
                            "a closure containing a live view cannot be stored in a collection",
                        ));
                    }
                    if !has_contextual_element_type && type_contains_closure_value(&actual) {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            element.span,
                            "capturing closures cannot be stored in collection literals in this language version",
                        )
                        .with_help(
                            "keep the closure in an immutable local and call it directly, or use a named function or capture-free lambda",
                        ));
                    }
                    if let Some(expected_element_ty) = element_ty.as_ref() {
                        if actual != *expected_element_ty {
                            return Err(Diagnostic::at(
                                element.span,
                                format!(
                                    "set literal elements must all have type `{}`, found `{}`",
                                    expected_element_ty, actual
                                ),
                            ));
                        }
                    } else {
                        element_ty = Some(actual);
                    }
                    self.consume_aggregate_literal_element(element, locals)?;
                }
                let Some(element_ty) = element_ty else {
                    return Err(Diagnostic::at(
                        expr.span,
                        "empty set literals require an expected `set[T]` type annotation in the bootstrap compiler",
                    ));
                };
                self.require_array_equality_eligible(
                    &element_ty,
                    format!("cannot use `{element_ty}` as a set element"),
                    expr.span,
                )?;
                Ok(Type::Named("set".to_string(), vec![element_ty.clone()]))
            }
            ExprKind::Map(entries) => {
                if entries.is_empty() {
                    if let Some(Type::Named(name, args)) = expected {
                        if name == "set" && args.len() == 1 {
                            self.require_array_equality_eligible(
                                &args[0],
                                format!("cannot use `{}` as a set element", args[0]),
                                expr.span,
                            )?;
                            return Ok(Type::Named("set".to_string(), vec![args[0].clone()]));
                        }
                    }
                }
                let mut key_ty = expected
                    .and_then(map_key_value_types)
                    .map(|(key_ty, _)| key_ty.clone());
                let mut value_ty = expected
                    .and_then(map_key_value_types)
                    .map(|(_, value_ty)| value_ty.clone());
                for entry in entries {
                    let has_contextual_key_type = key_ty.is_some();
                    let actual_key = if let Some(expected_key_ty) = key_ty.as_ref() {
                        self.type_of_expr_hint(&entry.key, locals, Some(expected_key_ty))?
                    } else {
                        self.type_of_expr(&entry.key, locals)?
                    };
                    if type_contains_loan_closure(&actual_key) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            entry.key.span,
                            "a closure containing a live view cannot be stored in a collection",
                        ));
                    }
                    if !has_contextual_key_type && type_contains_closure_value(&actual_key) {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            entry.key.span,
                            "capturing closures cannot be stored in collection literals in this language version",
                        )
                        .with_help(
                            "keep the closure in an immutable local and call it directly, or use a named function or capture-free lambda",
                        ));
                    }
                    if let Some(expected_key_ty) = key_ty.as_ref() {
                        if actual_key != *expected_key_ty {
                            return Err(Diagnostic::at(
                                entry.key.span,
                                format!(
                                    "map literal keys must all have type `{}`, found `{}`",
                                    expected_key_ty, actual_key
                                ),
                            ));
                        }
                    } else {
                        key_ty = Some(actual_key);
                    }
                    self.consume_aggregate_literal_element(&entry.key, locals)?;

                    let has_contextual_value_type = value_ty.is_some();
                    let actual_value = if let Some(expected_value_ty) = value_ty.as_ref() {
                        self.type_of_expr_hint(&entry.value, locals, Some(expected_value_ty))?
                    } else {
                        self.type_of_expr(&entry.value, locals)?
                    };
                    if type_contains_loan_closure(&actual_value) {
                        return Err(Diagnostic::coded_at(
                            "AU3010",
                            entry.value.span,
                            "a closure containing a live view cannot be stored in a collection",
                        ));
                    }
                    if !has_contextual_value_type && type_contains_closure_value(&actual_value) {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            entry.value.span,
                            "capturing closures cannot be stored in collection literals in this language version",
                        )
                        .with_help(
                            "keep the closure in an immutable local and call it directly, or use a named function or capture-free lambda",
                        ));
                    }
                    if let Some(expected_value_ty) = value_ty.as_ref() {
                        if actual_value != *expected_value_ty {
                            return Err(Diagnostic::at(
                                entry.value.span,
                                format!(
                                    "map literal values must all have type `{}`, found `{}`",
                                    expected_value_ty, actual_value
                                ),
                            ));
                        }
                    } else {
                        value_ty = Some(actual_value);
                    }
                    self.consume_aggregate_literal_element(&entry.value, locals)?;
                }
                let (Some(key_ty), Some(value_ty)) = (key_ty, value_ty) else {
                    return Err(Diagnostic::at(
                        expr.span,
                        "empty map literals require an expected `dict[K, V]` type annotation in the bootstrap compiler",
                    ));
                };
                self.require_array_equality_eligible(
                    &key_ty,
                    format!("cannot use `{key_ty}` as a dict key"),
                    expr.span,
                )?;
                Ok(Type::Named(
                    "dict".to_string(),
                    vec![key_ty.clone(), value_ty.clone()],
                ))
            }
            ExprKind::Comprehension { output, clauses } => {
                self.type_of_comprehension(output, clauses, expr.span, locals, expected)
            }
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                let condition_ty = self.type_of_expr(condition, locals)?;
                if condition_ty != Type::named("bool") {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        condition.span,
                        format!(
                            "conditional expression condition must have type `bool`, found `{}`",
                            condition_ty
                        ),
                    )
                    .with_help("Aura has no implicit truthiness; compare the value explicitly"));
                }

                let (when_true, when_false) = self.condition_narrowing(condition, locals)?;
                let mut then_locals = locals.clone();
                self.apply_narrowing(&when_true, &mut then_locals);
                let mut else_locals = locals.clone();
                self.apply_narrowing(&when_false, &mut else_locals);
                let result_ty = self.conditional_result_hint(
                    then_expr,
                    else_expr,
                    &then_locals,
                    &else_locals,
                    expected,
                )?;
                // A closure arm becomes a `def` value only for a written
                // destination; a type inferred from the other arm does not
                // convert it (ADR-0200).
                let then_ty = if expected.is_some() {
                    self.type_of_expr_hint(then_expr, &mut then_locals, Some(&result_ty))?
                } else {
                    self.type_of_binding_value(then_expr, &mut then_locals, Some(&result_ty))?
                };
                if then_ty != result_ty {
                    if capturing_closure_branch_mismatch(&result_ty, &then_ty) {
                        return Err(capturing_closure_branch_diagnostic(
                            "conditional",
                            "branch",
                            then_expr.span,
                        ));
                    }
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        then_expr.span,
                        format!(
                            "conditional expression arm expects `{}`, found `{}`",
                            result_ty, then_ty
                        ),
                    ));
                }

                let else_ty = if expected.is_some() {
                    self.type_of_expr_hint(else_expr, &mut else_locals, Some(&result_ty))?
                } else {
                    self.type_of_binding_value(else_expr, &mut else_locals, Some(&result_ty))?
                };
                if else_ty != result_ty {
                    if capturing_closure_branch_mismatch(&result_ty, &else_ty) {
                        return Err(capturing_closure_branch_diagnostic(
                            "conditional",
                            "branch",
                            else_expr.span,
                        ));
                    }
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        else_expr.span,
                        format!(
                            "conditional expression arms must have one type; expected `{}`, found `{}`",
                            result_ty, else_ty
                        ),
                    ));
                }
                self.merge_control_flow_moves(locals, &[&then_locals, &else_locals]);
                Ok(result_ty)
            }
            ExprKind::Match {
                scrutinee,
                capability,
                arms,
            } => self.type_of_match_expr(
                MatchExprParts {
                    scrutinee,
                    borrow_mode: *capability,
                    arms,
                    span: expr.span,
                },
                locals,
                expected,
                BranchResultUse::Inspected,
            ),
            ExprKind::Group(inner) => self.type_of_binding_value(inner, locals, expected),
            ExprKind::Specialize {
                expr: base,
                type_args,
            } => {
                let lowered = self.lower_explicit_type_args(type_args)?;
                match &base.kind {
                    ExprKind::Name(name) if self.resolve_function_info(name).is_some() => {
                        let function = self.resolve_function_info(name).expect(
                            "function lookup is stable during explicit type argument checking",
                        );
                        self.function_value_type(
                            function,
                            expected,
                            Some(&lowered),
                            expr.span,
                            &format!("function `{name}`"),
                            true,
                        )
                    }
                    ExprKind::Name(name)
                        if matches!(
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
                        ) =>
                    {
                        self.explicit_builtin_type(name, &lowered, expr.span)
                    }
                    ExprKind::Name(name) if name == "set" => {
                        if lowered.len() != 1 {
                            return Err(Diagnostic::at(
                                expr.span,
                                format!(
                                    "type `set` expects exactly one type argument, found {}",
                                    lowered.len()
                                ),
                            ));
                        }
                        Ok(Type::Named("set".to_string(), lowered))
                    }
                    ExprKind::Name(name) if name == "dict" => {
                        if lowered.len() != 2 {
                            return Err(Diagnostic::at(
                                expr.span,
                                format!(
                                    "type `dict` expects exactly two type arguments, found {}",
                                    lowered.len()
                                ),
                            ));
                        }
                        Ok(Type::Named("dict".to_string(), lowered))
                    }
                    ExprKind::Name(name) if self.resolve_class_info(name).is_some() => {
                        let Some(class) = self.resolve_class_info(name) else {
                            unreachable!(
                                "class lookup is stable during explicit type argument checking"
                            );
                        };
                        if lowered.len() != class.decl.type_params.len() {
                            return Err(Diagnostic::at(
                                expr.span,
                                format!(
                                    "class `{}` expects {} type argument{}, found {}",
                                    name,
                                    class.decl.type_params.len(),
                                    if class.decl.type_params.len() == 1 {
                                        ""
                                    } else {
                                        "s"
                                    },
                                    lowered.len()
                                ),
                            ));
                        }
                        Ok(Type::Named(self.canonical_class_name(name, class), lowered))
                    }
                    ExprKind::Name(name) if self.resolve_enum_info(name).is_some() => {
                        let Some(enum_info) = self.resolve_enum_info(name) else {
                            unreachable!(
                                "enum lookup is stable during explicit type argument checking"
                            );
                        };
                        if lowered.len() != enum_info.decl.type_params.len() {
                            return Err(Diagnostic::at(
                                expr.span,
                                format!(
                                    "enum `{}` expects {} type argument{}, found {}",
                                    name,
                                    enum_info.decl.type_params.len(),
                                    if enum_info.decl.type_params.len() == 1 {
                                        ""
                                    } else {
                                        "s"
                                    },
                                    lowered.len()
                                ),
                            ));
                        }
                        Ok(Type::Named(
                            self.canonical_enum_info_name(name, enum_info),
                            lowered,
                        ))
                    }
                    ExprKind::Member { object, field } => {
                        // `Class.method[T]` and `receiver.method[T]` fix a
                        // generic method's type arguments for its value (C6).
                        if let Some((class, method, owner)) =
                            self.associated_method_target(object, field, locals)
                        {
                            return self.associated_method_value_type(
                                class,
                                method,
                                &owner,
                                field,
                                object,
                                expected,
                                Some(&lowered),
                                expr.span,
                            );
                        }
                        let object_ty = self.type_of_member_object_expr(object, locals)?;
                        if let Some(bound) = self.type_of_bound_method(
                            base,
                            object,
                            field,
                            &object_ty,
                            locals,
                            expected,
                            Some(&lowered),
                        )? {
                            return Ok(bound);
                        }
                        self.type_of_expr_hint(base, locals, expected)
                    }
                    _ => self.type_of_expr_hint(base, locals, expected),
                }
            }
            ExprKind::Cast { expr: value, ty } => {
                let target_ty = lower_type(
                    ty,
                    self.type_names,
                    self.type_arities,
                    self.canonical_type_names,
                    &self.type_params,
                )?;
                if target_ty.as_raw_pointer().is_some() {
                    let address = Type::named("uint64");
                    let source = self.type_of_expr_hint(value, locals, Some(&address))?;
                    return raw_pointers::cast(&source, target_ty, expr.span);
                }
                if target_ty.is_trait_object() {
                    return self.type_trait_object_cast(expr, value, locals, &target_ty);
                }
                let source_ty = if is_float_type(&target_ty) && Self::is_integer_literal_expr(value)
                {
                    // An explicit integer-to-float cast retains its exactness-
                    // checked cast semantics; it is not contextual literal typing.
                    self.type_of_expr(value, locals)?
                } else if Self::is_literal_arithmetic_expr(value) {
                    self.type_of_expr_hint(value, locals, Some(&target_ty))?
                } else {
                    // The target type types literals only. A call result or a
                    // conditional keeps its own type and the cast converts it.
                    self.type_of_expr(value, locals)?
                };
                if source_ty.as_raw_pointer().is_some() {
                    self.type_names.uses_raw_pointer.set(true);
                    return raw_pointers::cast(&source_ty, target_ty, expr.span);
                }
                if let (Some(source_dtype), Some(target_dtype)) = (
                    array_element_type(&source_ty),
                    array_element_type(&target_ty),
                ) {
                    // `array as Array[T]` converts each element as the
                    // scalar cast does (ADR-0089).
                    if !ArrayDtypeClass::Numeric.admits(source_dtype)
                        || !ArrayDtypeClass::Numeric.admits(target_dtype)
                    {
                        return Err(Diagnostic::coded_at(
                            "AU2003",
                            expr.span,
                            format!(
                                "Array casts are only supported between numeric dtypes, found `{source_ty}` and `{target_ty}`"
                            ),
                        ));
                    }
                    return Ok(target_ty);
                }
                if !is_numeric_type(&source_ty) || !is_numeric_type(&target_ty) {
                    return Err(Diagnostic::at(
                        expr.span,
                        format!(
                            "casts are only supported between numeric types, found `{}` and `{}`",
                            source_ty, target_ty
                        ),
                    ));
                }
                Ok(target_ty)
            }
            ExprKind::Unary { op, expr: value } => match op {
                UnaryOp::Not => {
                    let value_ty = self.type_of_expr(value, locals)?;
                    if value_ty == Type::named("bool") {
                        Ok(Type::named("bool"))
                    } else if let Some(operator) =
                        self.type_of_unary_operator_via_trait(expr.span, *op, &value_ty)?
                    {
                        self.apply_operator_operand_passing(
                            value,
                            operator.receiver_passing,
                            "operator receiver",
                            locals,
                        )?;
                        Ok(operator.return_type)
                    } else {
                        Err(Diagnostic::at(
                            expr.span,
                            format!("`not` expects `bool`, found `{}`", value_ty),
                        ))
                    }
                }
                UnaryOp::Neg => {
                    let value_ty = match &value.kind {
                        ExprKind::Int(inner) => {
                            if let Some(target_ty) = expected.filter(|ty| is_float_type(ty)) {
                                self.validate_float_context_integer_literal(
                                    *inner, true, target_ty, expr.span,
                                )?;
                                target_ty.clone()
                            } else {
                                let target_ty = expected
                                    .filter(|ty| is_integer_type(ty))
                                    .cloned()
                                    .unwrap_or_else(|| Type::named("int64"));
                                self.validate_negative_integer_literal(
                                    *inner, &target_ty, expr.span,
                                )?;
                                target_ty
                            }
                        }
                        _ => self.type_of_expr_hint(value, locals, expected)?,
                    };
                    if self.is_opaque_handle_type(&value_ty) {
                        Err(Diagnostic::coded_at(
                            "AU2003",
                            expr.span,
                            format!(
                                "opaque FFI handle `{value_ty}` does not support unary operator `-`; FFI v0 does not expose raw pointer arithmetic"
                            ),
                        )
                        .with_help(
                            "declare a reviewed extern function for the native handle operation instead of manipulating its address",
                        ))
                    } else if is_integer_type(&value_ty) || is_float_type(&value_ty) {
                        Ok(value_ty)
                    } else if let Some(operator) =
                        self.type_of_unary_operator_via_trait(expr.span, *op, &value_ty)?
                    {
                        self.apply_operator_operand_passing(
                            value,
                            operator.receiver_passing,
                            "operator receiver",
                            locals,
                        )?;
                        Ok(operator.return_type)
                    } else {
                        Err(Diagnostic::coded_at(
                            "AU2003",
                            expr.span,
                            format!("unary `-` expects a numeric value, found `{}`", value_ty),
                        ))
                    }
                }
                UnaryOp::BitNot => {
                    let value_ty = self.type_of_expr_hint(value, locals, expected)?;
                    if is_integer_type(&value_ty) {
                        Ok(value_ty)
                    } else {
                        Err(Diagnostic::coded_at(
                            "AU2003",
                            expr.span,
                            format!("unary `~` expects an integer value, found `{value_ty}`"),
                        ))
                    }
                }
            },
            ExprKind::Try(inner) => {
                let current_return_type = self.current_return_type.as_ref().ok_or_else(|| {
                    Diagnostic::at(expr.span, "`try` is only allowed inside a function body")
                })?;
                let inner_ty = self.type_of_expr(inner, locals)?;
                let Type::Named(inner_name, inner_args) = &inner_ty else {
                    return Err(Diagnostic::at(
                        expr.span,
                        format!("`try` requires a `Result[T, E]`, found `{}`", inner_ty),
                    ));
                };
                if inner_name != "Result" || inner_args.len() != 2 {
                    return Err(Diagnostic::at(
                        expr.span,
                        format!("`try` requires a `Result[T, E]`, found `{}`", inner_ty),
                    ));
                }

                let Type::Named(return_name, return_args) = current_return_type else {
                    return Err(Diagnostic::at(
                        expr.span,
                        format!(
                            "`try` requires the enclosing function to return `Result`, found `{}`",
                            current_return_type
                        ),
                    ));
                };
                if return_name != "Result" || return_args.len() != 2 {
                    return Err(Diagnostic::at(
                        expr.span,
                        format!(
                            "`try` requires the enclosing function to return `Result`, found `{}`",
                            current_return_type
                        ),
                    ));
                }

                if inner_args[1] != return_args[1]
                    && !self.has_from_conversion(&inner_args[1], &return_args[1], expr.span)?
                {
                    return Err(Diagnostic::at(
                        expr.span,
                        format!(
                            "`try` error type `{}` does not match enclosing `Result` error type `{}`",
                            inner_args[1], return_args[1]
                        ),
                    ));
                }

                Ok(inner_args[0].clone())
            }
            ExprKind::Membership {
                value,
                container,
                negated: _,
                operator_span,
            } => {
                // The container decides the element type the value must have,
                // but the value is written and evaluated first, so the hint is
                // taken from a speculative pass that leaves move state alone.
                let needle_hint = self
                    .type_of_expr_without_move_state(container, locals, None)
                    .ok()
                    .and_then(|ty| membership_needle_type(&ty));
                let value_ty = self.type_of_expr_hint(value, locals, needle_hint.as_ref())?;
                let container_ty = self.type_of_expr(container, locals)?;
                self.check_membership_operands(
                    &value_ty,
                    &container_ty,
                    value.span,
                    *operator_span,
                )?;
                Ok(Type::named("bool"))
            }
            ExprKind::CompareChain { first, links } => {
                // Each operand is typed once, in source order, and a numeric
                // literal still adopts the type its neighbour establishes, the
                // same way a single comparison does.
                let first_hint = links
                    .first()
                    .and_then(|link| self.chain_operand_hint(first, link, locals));
                let mut left_expr: &Expr = first;
                let mut left_ty = self.type_of_expr_hint(first, locals, first_hint.as_ref())?;
                for link in links {
                    match link.op.as_binary_op() {
                        Some(op) => {
                            // The right operand is typed under the left
                            // operand's type, so only the left operand can
                            // still need to adopt its neighbour's. Every
                            // comparison operator produces `bool`, builtin or
                            // through an operator trait whose declaration
                            // already fixes that return type, so the link needs
                            // no further result check.
                            let locals_before_right = locals.clone();
                            let right_ty =
                                self.type_of_expr_hint(&link.operand, locals, Some(&left_ty))?;
                            if left_ty != right_ty && Self::is_numeric_literal_expr(left_expr) {
                                left_ty =
                                    self.type_of_expr_hint(left_expr, locals, Some(&right_ty))?;
                            }
                            if Self::binary_uses_builtin_value_semantics(op, &left_ty, &right_ty) {
                                let retained_left = self
                                    .retained_place_access(
                                        left_expr,
                                        &left_ty,
                                        ReceiverKind::Borrow,
                                        "left operand",
                                    )
                                    .into_iter()
                                    .collect::<Vec<_>>();
                                self.reject_retained_expr_overlap(
                                    &retained_left,
                                    &link.operand,
                                    &right_ty,
                                    None,
                                    &locals_before_right,
                                    locals,
                                    "right operand",
                                )?;
                            }
                            self.type_of_binary(
                                link.op_span,
                                op,
                                left_ty.clone(),
                                right_ty.clone(),
                            )?;
                            left_ty = right_ty;
                        }
                        None => {
                            let container_ty = self.type_of_expr(&link.operand, locals)?;
                            if let Some(needle_ty) = membership_needle_type(&container_ty) {
                                if left_ty != needle_ty && Self::is_numeric_literal_expr(left_expr)
                                {
                                    left_ty = self.type_of_expr_hint(
                                        left_expr,
                                        locals,
                                        Some(&needle_ty),
                                    )?;
                                }
                            }
                            self.check_membership_operands(
                                &left_ty,
                                &container_ty,
                                left_expr.span,
                                link.op_span,
                            )?;
                            left_ty = container_ty;
                        }
                    }
                    left_expr = &link.operand;
                }
                Ok(Type::named("bool"))
            }
            ExprKind::Binary { op, left, right } => {
                let locals_before = locals.clone();
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let left_ty = self.type_of_expr(left, locals)?;
                    let locals_after_left = locals.clone();
                    let mut right_locals = locals_after_left.clone();
                    // The right operand only runs when the left operand took
                    // the corresponding edge, so its refinements apply there.
                    let (left_true, left_false) =
                        self.condition_narrowing(left, &locals_after_left)?;
                    self.apply_narrowing(
                        if *op == BinaryOp::And {
                            &left_true
                        } else {
                            &left_false
                        },
                        &mut right_locals,
                    );
                    let right_ty = self.type_of_expr(right, &mut right_locals)?;
                    for (name, binding) in right_locals.iter_mut() {
                        if let Some(before) = locals_after_left.get(name) {
                            Self::keep_facts_after_branch(before, binding);
                        }
                    }
                    let borrow_locals = locals_before.clone();
                    let mut left_borrowed_places = Vec::new();
                    self.collect_expr_borrowed_places(
                        left,
                        &borrow_locals,
                        &mut left_borrowed_places,
                    )?;
                    let left_moved_places =
                        self.newly_moved_places(&locals_before, &locals_after_left);
                    let mut right_borrowed_places = Vec::new();
                    self.collect_expr_borrowed_places(
                        right,
                        &*self.locals_after_test(left, *op == BinaryOp::And, &borrow_locals)?,
                        &mut right_borrowed_places,
                    )?;
                    let right_moved_places =
                        self.newly_moved_places(&locals_after_left, &right_locals);
                    self.reject_expr_borrow_move_overlap(
                        &left_borrowed_places,
                        &right_moved_places,
                        expr.span,
                    )?;
                    self.reject_expr_borrow_move_overlap(
                        &right_borrowed_places,
                        &left_moved_places,
                        expr.span,
                    )?;
                    let right_reachable = match op {
                        BinaryOp::And => self.const_bool_value(left) != Some(false),
                        BinaryOp::Or => self.const_bool_value(left) != Some(true),
                        _ => true,
                    };
                    if right_reachable {
                        *locals = right_locals;
                    }
                    return self.type_of_binary(expr.span, *op, left_ty, right_ty);
                }
                let operand_expected = match op {
                    BinaryOp::Eq
                    | BinaryOp::NotEq
                    | BinaryOp::Less
                    | BinaryOp::LessEq
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEq => None,
                    _ => expected,
                };
                let contextual_left_expected = if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                    self.equality_operand_hint(left, right, locals)
                } else {
                    None
                };
                let mut left_ty = self.type_equality_operand(
                    *op,
                    left,
                    locals,
                    contextual_left_expected.as_ref().or(operand_expected),
                )?;
                // `span == other` compares the range element-wise against a
                // span or a list of equal length (ADR-0061, B2).
                let span_equality = matches!(op, BinaryOp::Eq | BinaryOp::NotEq);
                if span_equality {
                    left_ty = span_as_list_type(left_ty);
                }
                let locals_after_left = locals.clone();
                let right_hint = array_element_type(&left_ty).unwrap_or(&left_ty);
                let mut right_ty =
                    self.type_equality_operand(*op, right, locals, Some(right_hint))?;
                if span_equality {
                    right_ty = span_as_list_type(right_ty);
                }
                if let Some(right_element) = array_element_type(&right_ty) {
                    if Self::is_numeric_literal_expr(left) {
                        left_ty = self.type_of_expr_hint(left, locals, Some(right_element))?;
                    }
                }
                if left_ty != right_ty
                    && array_element_type(&right_ty).is_none()
                    && (Self::is_integer_literal_expr(left)
                        || matches!(left.kind, ExprKind::Float(_)))
                {
                    left_ty = self.type_of_expr_hint(left, locals, Some(&right_ty))?;
                }
                if left_ty != right_ty
                    && array_element_type(&left_ty).is_none()
                    && (Self::is_integer_literal_expr(right)
                        || matches!(right.kind, ExprKind::Float(_)))
                {
                    right_ty = self.type_of_expr_hint(right, locals, Some(&left_ty))?;
                }
                if *op == BinaryOp::Pow
                    && is_integer_type(&left_ty)
                    && matches!(
                        &right.kind,
                        ExprKind::Unary {
                            op: UnaryOp::Neg,
                            expr: inner,
                        } if matches!(inner.kind, ExprKind::Int(_))
                    )
                {
                    return Err(Diagnostic::coded_at(
                        "AU2003",
                        right.span,
                        "integer power does not accept a negative exponent",
                    )
                    .with_help(
                        "use explicit floating operands such as `base.to_float() ** exponent.to_float()` for fractional power",
                    ));
                }
                let operator_access =
                    if Self::binary_uses_builtin_value_semantics(*op, &left_ty, &right_ty) {
                        None
                    } else {
                        self.type_of_binary_operator_via_trait(expr.span, *op, &left_ty, &right_ty)?
                    };
                let borrow_locals = locals_before.clone();
                let mut left_borrowed_places = Vec::new();
                self.collect_expr_borrowed_places(left, &borrow_locals, &mut left_borrowed_places)?;
                let mut right_borrowed_places = Vec::new();
                self.collect_expr_borrowed_places(
                    right,
                    &borrow_locals,
                    &mut right_borrowed_places,
                )?;
                let left_moved_places = self.newly_moved_places(&locals_before, &locals_after_left);
                let right_moved_places = self.newly_moved_places(&locals_after_left, locals);
                let retained_left_access = match &operator_access {
                    Some(operator) => self.retained_call_place_access(
                        left,
                        &left_ty,
                        operator.receiver_passing,
                        "left operand",
                    ),
                    None => self.retained_place_access(
                        left,
                        &left_ty,
                        ReceiverKind::Borrow,
                        "left operand",
                    ),
                };
                let retained_left = retained_left_access.into_iter().collect::<Vec<_>>();
                if let Some(operator) = &operator_access {
                    if let Some(access) = self.retained_call_place_access(
                        right,
                        &right_ty,
                        operator.rhs_passing,
                        "right operand",
                    ) {
                        right_borrowed_places.push(access);
                    }
                }
                self.collect_expr_place_reads(
                    right,
                    &borrow_locals,
                    "right operand read",
                    &mut right_borrowed_places,
                );
                self.reject_retained_access_overlap(&retained_left, &right_borrowed_places)?;
                let right_moved_accesses = self.newly_moved_place_accesses(
                    &locals_after_left,
                    locals,
                    "right operand",
                    right.span,
                );
                self.reject_retained_access_overlap(&retained_left, &right_moved_accesses)?;
                self.reject_expr_borrow_move_overlap(
                    &left_borrowed_places,
                    &right_moved_places,
                    expr.span,
                )?;
                self.reject_expr_borrow_move_overlap(
                    &right_borrowed_places,
                    &left_moved_places,
                    expr.span,
                )?;
                if let Some(operator) = operator_access {
                    self.apply_operator_operand_passing(
                        left,
                        operator.receiver_passing,
                        "operator receiver",
                        locals,
                    )?;
                    self.apply_operator_operand_passing(
                        right,
                        operator.rhs_passing,
                        "operator right operand",
                        locals,
                    )?;
                }
                self.type_of_binary(expr.span, *op, left_ty, right_ty)
            }
            ExprKind::Member { object, field } => {
                if let Some((class, method, owner)) =
                    self.associated_method_target(object, field, locals)
                {
                    return self.associated_method_value_type(
                        class, method, &owner, field, object, expected, None, expr.span,
                    );
                }
                if let Some(path) = self.member_access_path(expr) {
                    if let Some(binding) = locals.get(&path.root) {
                        if Self::field_path_is_moved(binding, &path.projections) {
                            let mut diagnostic = Diagnostic::at(
                                expr.span,
                                format!(
                                    "use of moved field `{}` from `{}`",
                                    path.projections, path.root
                                ),
                            );
                            if let Some(origin) =
                                Self::moved_field_origin(binding, &path.projections)
                            {
                                diagnostic = diagnostic
                                    .with_secondary(origin, "field moved here")
                                    .with_help(
                                        "use shared access to the field when ownership is not needed, or call `.clone()` before moving it when an independent value is required",
                                    );
                            }
                            return Err(diagnostic);
                        }
                    }
                    let through_view = locals
                        .get(&path.root)
                        .and_then(|binding| binding.view.as_ref())
                        .map(|_| path.root.as_str());
                    self.ensure_matched_place_not_read(&path, expr.span, locals)?;
                    self.ensure_place_readable(&path, through_view, expr.span, locals)?;
                }
                if let Some((module_path, function_name)) = self.qualified_module_item(expr) {
                    if self
                        .module_namespace(&module_path)
                        .is_some_and(|namespace| {
                            namespace.extern_functions.contains_key(&function_name)
                        })
                    {
                        return Err(Diagnostic::coded_at(
                            "AU2999",
                            expr.span,
                            format!(
                                "extern function `{module_path}.{function_name}` is direct-call-only and cannot be used as a function value"
                            ),
                        )
                        .with_help(format!(
                            "call `{module_path}.{function_name}(...)` synchronously, or write a named Aura wrapper"
                        )));
                    }
                    if let Some(function) =
                        self.module_namespace(&module_path).and_then(|namespace| {
                            namespace
                                .functions
                                .get(&function_name)
                                .or_else(|| namespace.all_functions.get(&function_name))
                        })
                    {
                        return self.function_value_type(
                            function,
                            expected,
                            None,
                            expr.span,
                            &format!("function `{module_path}.{function_name}`"),
                            true,
                        );
                    }
                }
                if let ExprKind::Specialize {
                    expr: inner,
                    type_args,
                } = &object.kind
                {
                    if let ExprKind::Name(enum_name) = &inner.kind {
                        let explicit_args = self.lower_explicit_type_args(type_args)?;
                        if let Ok(explicit_ty) =
                            self.explicit_builtin_type(enum_name, &explicit_args, expr.span)
                        {
                            if let Some(payload_tys) =
                                self.builtin_enum_variant_payload(&explicit_ty, enum_name, field)
                            {
                                if !payload_tys.is_empty() {
                                    return Err(Diagnostic::at(
                                        expr.span,
                                        format!(
                                            "variant `{}` of enum `{}` requires a payload",
                                            field, enum_name
                                        ),
                                    ));
                                }
                                return Ok(explicit_ty);
                            }
                        }
                        if let Some(enum_info) = self.resolve_enum_info(enum_name) {
                            if explicit_args.len() != enum_info.decl.type_params.len() {
                                return Err(Diagnostic::at(
                                    expr.span,
                                    format!(
                                        "enum `{}` expects {} type argument{}, found {}",
                                        enum_name,
                                        enum_info.decl.type_params.len(),
                                        if enum_info.decl.type_params.len() == 1 {
                                            ""
                                        } else {
                                            "s"
                                        },
                                        explicit_args.len()
                                    ),
                                ));
                            }
                            let variant = enum_info.variants.get(field).ok_or_else(|| {
                                Diagnostic::at(
                                    expr.span,
                                    format!("enum `{}` has no variant `{}`", enum_name, field),
                                )
                            })?;
                            if !variant.payloads.is_empty() {
                                return Err(Diagnostic::at(
                                    expr.span,
                                    format!(
                                        "variant `{}` of enum `{}` requires a payload",
                                        field, enum_name
                                    ),
                                ));
                            }
                            return Ok(Type::Named(
                                self.canonical_enum_info_name(enum_name, enum_info),
                                explicit_args,
                            ));
                        }
                    }
                }
                if let Some((module_path, enum_name)) = self.qualified_module_item(object) {
                    if let Some(namespace) = self.module_namespace(&module_path) {
                        if let Some(enum_info) = namespace.enums.get(&enum_name) {
                            let variant = enum_info.variants.get(field).ok_or_else(|| {
                                Diagnostic::at(
                                    expr.span,
                                    format!("enum `{}` has no variant `{}`", enum_name, field),
                                )
                            })?;
                            if !variant.payloads.is_empty() {
                                return Err(Diagnostic::at(
                                    expr.span,
                                    format!(
                                        "variant `{}` of enum `{}` requires a payload",
                                        field, enum_name
                                    ),
                                ));
                            }
                            let type_name = self.module_enum_type_name(&module_path, enum_info);
                            if enum_info.decl.type_params.is_empty() {
                                return Ok(Type::named(type_name));
                            }
                            // A generic unit variant takes its type arguments
                            // from the expected type, as an unqualified one does.
                            if let Some(Type::Named(expected_name, expected_args)) = expected {
                                if self.canonical_enum_name(expected_name)
                                    == self.canonical_enum_name(&type_name)
                                {
                                    return Ok(Type::Named(type_name, expected_args.clone()));
                                }
                            }
                            let missing = enum_info
                                .decl
                                .type_params
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "T".to_string());
                            return Err(Diagnostic::at(
                                expr.span,
                                format!(
                                    "cannot infer type parameter `{missing}` for enum variant `{module_path}.{enum_name}.{field}`"
                                ),
                            ));
                        }
                    }
                }
                if let ExprKind::Name(enum_name) = &object.kind {
                    if let Some(expected_ty) = expected {
                        if let Some(payload_tys) =
                            self.builtin_enum_variant_payload(expected_ty, enum_name, field)
                        {
                            if !payload_tys.is_empty() {
                                return Err(Diagnostic::at(
                                    expr.span,
                                    format!(
                                        "variant `{}` of enum `{}` requires a payload",
                                        field, enum_name
                                    ),
                                ));
                            }
                            return Ok(expected_ty.clone());
                        }
                    }
                    if let Some(enum_info) = self.resolve_enum_info(enum_name) {
                        let variant = enum_info.variants.get(field).ok_or_else(|| {
                            Diagnostic::at(
                                expr.span,
                                format!("enum `{}` has no variant `{}`", enum_name, field),
                            )
                        })?;
                        if !variant.payloads.is_empty() {
                            return Err(Diagnostic::at(
                                expr.span,
                                format!(
                                    "variant `{}` of enum `{}` requires a payload",
                                    field, enum_name
                                ),
                            ));
                        }
                        if let Some(Type::Named(expected_name, expected_args)) = expected {
                            if self.canonical_enum_name(expected_name)
                                == self.canonical_enum_name(enum_name)
                            {
                                return Ok(Type::Named(
                                    self.canonical_enum_info_name(enum_name, enum_info),
                                    expected_args.clone(),
                                ));
                            }
                        }
                        if enum_info.decl.type_params.is_empty() {
                            return Ok(Type::named(
                                self.canonical_enum_info_name(enum_name, enum_info),
                            ));
                        }
                        let missing = enum_info
                            .decl
                            .type_params
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "T".to_string());
                        return Err(Diagnostic::at(
                            expr.span,
                            format!(
                                "cannot infer type parameter `{}` for enum variant `{}.{}`",
                                missing, enum_name, field
                            ),
                        ));
                    }
                }
                let object_ty = self.type_of_member_object_expr(object, locals)?;
                if matches!(object_ty, Type::Union(_)) {
                    if let Some(path) = self.member_access_path(object) {
                        self.reject_stale_narrowing(&path, expr.span, locals)?;
                    }
                }
                if let Some(property) = self.property_read_type(&object_ty, field, expr.span)? {
                    return Ok(property);
                }
                if let Some(bound) = self
                    .type_of_bound_method(expr, object, field, &object_ty, locals, expected, None)?
                {
                    return Ok(bound);
                }
                let member_ty = self.resolve_member_type(&object_ty, field, expr.span)?;
                if let Some(path) = self.member_access_path(expr) {
                    if let Some(narrowed) = self.narrowed_type_at(&path, locals) {
                        self.record_narrowed_read(
                            expr.span,
                            narrowed_read_place(expr),
                            &member_ty,
                            &narrowed,
                        );
                        return Ok(narrowed);
                    }
                }
                Ok(member_ty)
            }
            ExprKind::Index { object, index } => {
                let function_target = match &object.kind {
                    ExprKind::Name(name) if !locals.contains_key(name) => self
                        .resolve_function_info(name)
                        .map(|function| (function, format!("function `{name}`"))),
                    ExprKind::Member { .. } => self.qualified_module_item(object).and_then(
                        |(module_path, function_name)| {
                            self.module_namespace(&module_path)
                                .and_then(|namespace| {
                                    namespace
                                        .functions
                                        .get(&function_name)
                                        .or(namespace.all_functions.get(&function_name))
                                })
                                .map(|function| {
                                    (
                                        function,
                                        format!("function `{module_path}.{function_name}`"),
                                    )
                                })
                        },
                    ),
                    _ => None,
                };
                if let Some((function, display_name)) = function_target {
                    let type_arg_exprs = match &index.kind {
                        ExprKind::Tuple(elements) => elements.as_slice(),
                        _ => std::slice::from_ref(&**index),
                    };
                    let type_refs = type_arg_exprs
                        .iter()
                        .map(Self::spawn_type_ref_from_expr)
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| {
                            Diagnostic::at(
                                index.span,
                                "function specialization expects type arguments",
                            )
                        })?;
                    let lowered = self.lower_explicit_type_args(&type_refs)?;
                    return self.function_value_type(
                        function,
                        expected,
                        Some(&lowered),
                        expr.span,
                        &display_name,
                        true,
                    );
                }
                // `Class.method[T]` and `receiver.method[T]` outside call
                // position fix a generic method's type arguments (C6).
                if let ExprKind::Member {
                    object: receiver,
                    field,
                } = &object.kind
                {
                    if let Some((class, method, owner)) =
                        self.associated_method_target(receiver, field, locals)
                    {
                        let lowered = self.explicit_type_args_from_index(index)?;
                        return self.associated_method_value_type(
                            class,
                            method,
                            &owner,
                            field,
                            receiver,
                            expected,
                            Some(&lowered),
                            expr.span,
                        );
                    }
                    if !self.qualified_module_item(receiver).is_some_and(|_| true)
                        && !matches!(&receiver.kind, ExprKind::Name(name) if !locals.contains_key(name))
                    {
                        let receiver_ty = self.type_of_member_object_expr(receiver, locals)?;
                        // `value.property[i]` indexes the property's result;
                        // a property never takes type arguments.
                        if self.member_names_receiver_method(&receiver_ty, field)
                            && self.property_getter(&receiver_ty, field).is_none()
                        {
                            let lowered = self.explicit_type_args_from_index(index)?;
                            if let Some(bound) = self.type_of_bound_method(
                                object,
                                receiver,
                                field,
                                &receiver_ty,
                                locals,
                                expected,
                                Some(&lowered),
                            )? {
                                return Ok(bound);
                            }
                        }
                    }
                }
                // A list element or dictionary entry is read at its own place: a
                // live mutable view of `users[0]` leaves `users[1]` readable
                // (ADR-0061, 2026-09-21 section, literal-only disjointness).
                let element_path = self
                    .member_access_path(expr)
                    .filter(|_| self.member_access_path(object).is_some());
                // A computed receiver can move an argument. If this index is a
                // library method call, its ordinary checker must see those
                // moves exactly once.
                let before_computed_base = (element_path.is_none()
                    && self
                        .module_namespace("collections")
                        .is_some_and(|module| module.classes.contains_key("Deque")))
                .then(|| locals.clone());
                let object_ty = match &element_path {
                    Some(_) => self.type_of_member_object_expr(object, locals)?,
                    None => self.type_of_expr(object, locals)?,
                };
                // A span element is an element of the base list.
                let object_ty = span_as_list_type(object_ty);
                if let Some(path) = &element_path {
                    // `rows[0].name` reads one field, checked where it is
                    // named, not the element.
                    if self.index_place_read.get() != Some(expr.span) {
                        self.ensure_matched_place_not_read(path, expr.span, locals)?;
                    }
                    if vec_element_type(&object_ty).is_some()
                        || map_key_value_types(&object_ty).is_some()
                    {
                        let through_view = locals
                            .get(&path.root)
                            .and_then(|binding| binding.view.as_ref())
                            .map(|_| path.root.as_str());
                        self.ensure_place_readable(path, through_view, expr.span, locals)?;
                    } else {
                        let root = PlacePath::root(path.root.clone());
                        let through_view = locals
                            .get(&path.root)
                            .and_then(|binding| binding.view.as_ref())
                            .map(|_| path.root.as_str());
                        self.ensure_place_readable(&root, through_view, expr.span, locals)?;
                    }
                }
                let locals_before_index = locals.clone();
                self.reject_slice_index_outside_array(index, &object_ty, false)?;
                if let Type::Tuple(element_types) = &object_ty {
                    let tuple_index = match &index.kind {
                        ExprKind::Int(value) => usize::try_from(*value).ok(),
                        ExprKind::Group(inner) => match &inner.kind {
                            ExprKind::Int(value) => usize::try_from(*value).ok(),
                            _ => None,
                        },
                        _ => None,
                    }
                    .ok_or_else(|| {
                        Diagnostic::coded_at(
                            "AU2003",
                            index.span,
                            "tuple indices must be non-negative integer literals",
                        )
                    })?;
                    let element_ty = element_types.get(tuple_index).cloned().ok_or_else(|| {
                        Diagnostic::at(
                            index.span,
                            format!(
                                "tuple index {} is out of bounds for a {}-element tuple",
                                tuple_index,
                                element_types.len()
                            ),
                        )
                    })?;
                    let element_ty = match self.member_access_path(object).and_then(|path| {
                        self.narrowed_type_at(&path.with_tuple(tuple_index), locals)
                    }) {
                        Some(narrowed) => {
                            self.record_narrowed_read(
                                expr.span,
                                narrowed_read_place(expr),
                                &element_ty,
                                &narrowed,
                            );
                            narrowed
                        }
                        None => element_ty,
                    };
                    if !self.is_copy_type(&element_ty) {
                        return Err(Diagnostic::coded_at(
                            "AU3005",
                            expr.span,
                            format!(
                                "cannot consume non-copy tuple element `{}` by indexing; unpack the tuple to move its elements",
                                element_ty
                            ),
                        ));
                    }
                    return Ok(element_ty);
                }
                if matches!(&object_ty, Type::Named(name, _) if self.resolve_class_info(name).is_some_and(ClassInfo::is_deque))
                {
                    if let Some(before) = before_computed_base {
                        *locals = before;
                    }
                    let call = Expr::indexed_member(object, index, "at", expr.span);
                    return self.type_of_expr_hint(&call, locals, expected);
                }
                if object_ty == Type::named("str") {
                    // `text[index]` is `text.char_at(index)`: a fresh
                    // one-character string, never a place.
                    self.check_index_domain_type(index, index.span, "str indices", locals)?;
                    return Ok(object_ty);
                }
                if let Some(element_ty) = array_element_type(&object_ty).cloned() {
                    let selects = self.check_array_index_type(index, locals)?;
                    let retained_base = self
                        .retained_place_access(
                            object,
                            &object_ty,
                            ReceiverKind::Borrow,
                            "index base",
                        )
                        .into_iter()
                        .collect::<Vec<_>>();
                    let mut index_borrowed_places = Vec::new();
                    self.collect_expr_borrowed_places(
                        index,
                        &locals_before_index,
                        &mut index_borrowed_places,
                    )?;
                    self.reject_retained_access_overlap(&retained_base, &index_borrowed_places)?;
                    // An index with a slice among its components selects
                    // an Array that shares the source's elements.
                    return Ok(if selects { object_ty } else { element_ty });
                }
                if let Some(element_ty) = vec_element_type(&object_ty)
                    .or_else(|| object_ty.as_fixed_array().map(|(element, _)| element))
                    .cloned()
                {
                    self.check_vec_index_type(index, index.span, locals)?;
                    let retained_base = self
                        .retained_place_access(
                            object,
                            &object_ty,
                            ReceiverKind::Borrow,
                            "index base",
                        )
                        .into_iter()
                        .collect::<Vec<_>>();
                    let mut index_borrowed_places = Vec::new();
                    self.collect_expr_borrowed_places(
                        index,
                        &locals_before_index,
                        &mut index_borrowed_places,
                    )?;
                    self.reject_retained_access_overlap(&retained_base, &index_borrowed_places)?;
                    let index_moved_places = self.newly_moved_places(&locals_before_index, locals);
                    self.reject_expr_borrow_move_overlap(
                        &retained_base,
                        &index_moved_places,
                        expr.span,
                    )?;
                    if !self.is_copy_type(&element_ty)
                        && self.index_place_read.get() != Some(expr.span)
                        && (self.index_owned_read.get() == Some(expr.span)
                            || !(self.element_read_is_clone_safe(&element_ty)
                                || self.borrows_trait_object_element(expr, &element_ty)))
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3005",
                            expr.span,
                            self.indexed_read_guidance("list", "index", &element_ty),
                        ));
                    }
                    return Ok(element_ty);
                }
                if let Some((key_ty, value_ty)) = map_key_value_types(&object_ty) {
                    self.require_array_equality_eligible(
                        key_ty,
                        format!("cannot use dict indexing with `{key_ty}`"),
                        index.span,
                    )?;
                    let index_ty = self.type_of_expr_hint(index, locals, Some(key_ty))?;
                    if index_ty != *key_ty {
                        return Err(Diagnostic::at(
                            index.span,
                            format!("map keys must have type `{}`, found `{}`", key_ty, index_ty),
                        ));
                    }
                    let retained_base = self
                        .retained_place_access(
                            object,
                            &object_ty,
                            ReceiverKind::Borrow,
                            "index base",
                        )
                        .into_iter()
                        .collect::<Vec<_>>();
                    let mut index_borrowed_places = Vec::new();
                    self.collect_expr_borrowed_places(
                        index,
                        &locals_before_index,
                        &mut index_borrowed_places,
                    )?;
                    self.reject_retained_access_overlap(&retained_base, &index_borrowed_places)?;
                    let index_moved_places = self.newly_moved_places(&locals_before_index, locals);
                    self.reject_expr_borrow_move_overlap(
                        &retained_base,
                        &index_moved_places,
                        expr.span,
                    )?;
                    if !self.is_copy_type(value_ty)
                        && self.index_place_read.get() != Some(expr.span)
                        && (self.index_owned_read.get() == Some(expr.span)
                            || !(self.element_read_is_clone_safe(value_ty)
                                || self.borrows_trait_object_element(expr, value_ty)))
                    {
                        return Err(Diagnostic::coded_at(
                            "AU3005",
                            expr.span,
                            self.indexed_read_guidance("dict", "key", value_ty),
                        ));
                    }
                    return Ok(value_ty.clone());
                }
                Err(Diagnostic::at(
                    expr.span,
                    format!(
                        "cannot index non-Array, list, or dict value `{}`",
                        object_ty
                    ),
                ))
            }
            ExprKind::Slice {
                object,
                start,
                end,
                colon_span,
            } => {
                // Slicing observes the source rather than consuming it. Keep
                // that shared access live while each present endpoint is
                // checked in source order so endpoint calls cannot mutate or
                // move the retained place.
                let object_expected = expected.filter(|ty| {
                    array_element_type(ty).is_some()
                        || vec_element_type(ty).is_some()
                        || **ty == Type::named("str")
                });
                let object_ty = self.type_of_expr_hint(object, locals, object_expected)?;
                // A slice of a span in value position is an owned list copy.
                let object_ty = span_as_list_type(object_ty);
                let vec_element = vec_element_type(&object_ty).cloned();
                let is_array = array_element_type(&object_ty).is_some();
                let is_string = object_ty == Type::named("str");
                if vec_element.is_none() && !is_array && !is_string {
                    return Err(Diagnostic::coded_at(
                        "AU2003",
                        expr.span,
                        format!(
                            "owned slicing is available only for `Array[T]`, `list[T]`, and `str`, found `{object_ty}`"
                        ),
                    )
                    .with_help(
                        "use indexing or a collection method supported by the base type, or convert the value to an Array, list, or str before slicing",
                    ));
                }

                let retained_base = self
                    .retained_place_access(object, &object_ty, ReceiverKind::Borrow, "slice base")
                    .into_iter()
                    .collect::<Vec<_>>();
                for endpoint in [start.as_deref(), end.as_deref()].into_iter().flatten() {
                    let locals_before_endpoint = locals.clone();
                    let endpoint_ty = self.check_slice_endpoint_type(endpoint, locals)?;
                    self.reject_retained_expr_overlap(
                        &retained_base,
                        endpoint,
                        &endpoint_ty,
                        None,
                        &locals_before_endpoint,
                        locals,
                        "slice endpoint",
                    )?;
                }

                if let Some(element_ty) = vec_element {
                    self.reject_rng_duplication("list slice", &element_ty, *colon_span)?;
                }
                Ok(object_ty)
            }
            ExprKind::Call { callee, args } => {
                let ty = self.type_of_call(callee, args, expr.span, locals, expected)?;
                if types::span_element_type(&ty).is_some()
                    && !self.bound_span_calls.borrow().contains(&expr.span)
                {
                    return Err(Diagnostic::coded_at(
                        "AU3010",
                        expr.span,
                        format!("a call that returns `{ty}` must be bound with `view`"),
                    )
                    .with_help("write `view part = f(...)` and use `part`"));
                }
                Ok(ty)
            }
        }
    }

    fn binary_uses_builtin_value_semantics(op: BinaryOp, left_ty: &Type, right_ty: &Type) -> bool {
        if array_element_type(left_ty).is_some() || array_element_type(right_ty).is_some() {
            return true;
        }
        if is_duration_type(left_ty) || is_duration_type(right_ty) {
            return true;
        }
        if matches!(
            op,
            BinaryOp::Eq
                | BinaryOp::NotEq
                | BinaryOp::Less
                | BinaryOp::LessEq
                | BinaryOp::Greater
                | BinaryOp::GreaterEq
        ) && (matches!(left_ty, Type::Tuple(_)) || matches!(right_ty, Type::Tuple(_)))
        {
            return true;
        }
        if left_ty != right_ty {
            return false;
        }
        match op {
            BinaryOp::And | BinaryOp::Or => *left_ty == Type::named("bool"),
            BinaryOp::Add => {
                is_integer_type(left_ty) || is_float_type(left_ty) || *left_ty == Type::named("str")
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::FloorDiv | BinaryOp::Mod => {
                is_integer_type(left_ty) || is_float_type(left_ty)
            }
            BinaryOp::Pow => is_integer_type(left_ty) || is_float_type(left_ty),
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => is_integer_type(left_ty),
            BinaryOp::Eq | BinaryOp::NotEq => true,
            BinaryOp::Less | BinaryOp::LessEq | BinaryOp::Greater | BinaryOp::GreaterEq => {
                is_integer_type(left_ty) || is_float_type(left_ty)
            }
        }
    }

    /// Rejects an Array member on a dtype it is not available for.
    fn require_array_dtype(
        &self,
        field: &str,
        dtype: &Type,
        class: ArrayDtypeClass,
        span: crate::diag::Span,
    ) -> Result<()> {
        if class.admits(dtype) {
            return Ok(());
        }
        Err(Diagnostic::coded_at(
            "AU2003",
            span,
            format!(
                "`Array.{field}` is available only for {}, found `Array[{dtype}]`",
                class.describe()
            ),
        ))
    }

    /// Checks the operand of an elementwise Array member: an Array of the
    /// receiver's type, or one element. A numeric literal takes the dtype.
    fn check_array_operand(
        &self,
        field: &str,
        receiver_ty: &Type,
        dtype: &Type,
        operand: Option<&Argument>,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<()> {
        let operand = operand.expect("Array member binding should retain its operand");
        let operand_ty = if Self::is_numeric_literal_expr(&operand.value) {
            self.type_of_expr_hint(&operand.value, locals, Some(dtype))?
        } else {
            self.type_of_expr(&operand.value, locals)?
        };
        if operand_ty != *receiver_ty && operand_ty != *dtype {
            return Err(Diagnostic::coded_at(
                "AU2002",
                operand.span,
                format!(
                    "`Array.{field}` expects `{receiver_ty}` or `{dtype}`, found `{operand_ty}`"
                ),
            ));
        }
        Ok(())
    }

    fn is_numeric_literal_expr(expr: &Expr) -> bool {
        Self::is_integer_literal_expr(expr) || matches!(expr.kind, ExprKind::Float(_))
    }

    /// The expected type a chain's left operand can adopt from its first link.
    fn chain_operand_hint(
        &self,
        left: &Expr,
        link: &CompareLink,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<Type> {
        match link.op.as_binary_op() {
            Some(BinaryOp::Eq | BinaryOp::NotEq) => {
                self.equality_operand_hint(left, &link.operand, locals)
            }
            Some(_) => None,
            None => self
                .type_of_expr_without_move_state(&link.operand, locals, None)
                .ok()
                .and_then(|operand_ty| membership_needle_type(&operand_ty)),
        }
    }

    fn check_membership_operands(
        &self,
        value_ty: &Type,
        container_ty: &Type,
        value_span: crate::diag::Span,
        operator_span: crate::diag::Span,
    ) -> Result<()> {
        let Some(needle_ty) = membership_needle_type(container_ty) else {
            return Err(Diagnostic::coded_at(
                "AU2003",
                operator_span,
                format!(
                    "`in` requires a `list[T]`, `set[T]`, `dict[K, V]`, or `str` container, found `{}`",
                    container_ty
                ),
            )
            .with_help(
                "membership tests read `list` and `set` elements, `dict` keys, and `str` substrings",
            ));
        };
        if *value_ty != needle_ty {
            let subject = match container_ty {
                Type::Named(name, _) if name == "dict" => "key",
                Type::Named(name, _) if name == "str" => "substring",
                _ => "element",
            };
            return Err(Diagnostic::coded_at(
                "AU2002",
                value_span,
                format!(
                    "`in` expects a `{}` {}, found `{}`",
                    needle_ty, subject, value_ty
                ),
            ));
        }
        self.require_array_equality_eligible(
            &needle_ty,
            format!("cannot test membership for `{needle_ty}`"),
            operator_span,
        )?;
        Ok(())
    }

    /// The method that makes an independent owned copy of a value:
    /// collections spell it `copy()`, strings and other cloneable builtins
    /// `clone()`. User classes have neither.
    fn explicit_copy_method(&self, ty: &Type) -> Option<&'static str> {
        match ty {
            Type::Named(name, _) if matches!(name.as_str(), "list" | "dict" | "set") => {
                Some("copy")
            }
            Type::Named(name, _)
                if self.resolve_class_info(name).is_some()
                    || self.resolve_enum_info(name).is_some() =>
            {
                None
            }
            _ => Some("clone"),
        }
    }

    fn type_of_binary(
        &self,
        span: crate::diag::Span,
        op: BinaryOp,
        left_ty: Type,
        right_ty: Type,
    ) -> Result<Type> {
        let left_array_dtype = array_element_type(&left_ty);
        let right_array_dtype = array_element_type(&right_ty);
        if left_array_dtype.is_some() || right_array_dtype.is_some() {
            if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    span,
                    "Array equality is not supported",
                ));
            }
            if !matches!(
                op,
                BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
            ) {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    span,
                    format!(
                        "operator `{}` is not supported for Array values",
                        unsupported_array_operator_name(op)
                    ),
                ));
            }
            let dtype = match (left_array_dtype, right_array_dtype) {
                (Some(left_dtype), Some(right_dtype)) => {
                    if left_dtype != right_dtype {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            span,
                            format!(
                                "Array arithmetic requires matching dtypes, found `{left_ty}` and `{right_ty}`"
                            ),
                        ));
                    }
                    left_dtype
                }
                (Some(dtype), None) => {
                    if right_ty != *dtype {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            span,
                            format!(
                                "Array arithmetic requires scalar dtype `{dtype}`, found `{right_ty}`"
                            ),
                        ));
                    }
                    dtype
                }
                (None, Some(dtype)) => {
                    if left_ty != *dtype {
                        return Err(Diagnostic::coded_at(
                            "AU2002",
                            span,
                            format!(
                                "Array arithmetic requires scalar dtype `{dtype}`, found `{left_ty}`"
                            ),
                        ));
                    }
                    dtype
                }
                (None, None) => unreachable!("Array operand guard should retain one dtype"),
            };
            if !ArrayDtypeClass::Numeric.admits(dtype) {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    span,
                    format!("Array arithmetic is not supported for `Array[{dtype}]`"),
                )
                .with_help("combine masks with `logical_and`, `logical_or`, and `logical_not`"));
            }
            if op == BinaryOp::Div
                && matches!(
                    dtype,
                    Type::Named(name, args)
                        if args.is_empty() && matches!(name.as_str(), "int32" | "int64")
                )
            {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    span,
                    "integer Array `/` is not supported",
                )
                .with_help("map the values to `float32` or `float64` before using true division"));
            }
            return Ok(Type::Named("Array".to_string(), vec![dtype.clone()]));
        }
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
            && (matches!(left_ty, Type::Function { .. } | Type::Closure { .. })
                || matches!(right_ty, Type::Function { .. } | Type::Closure { .. }))
        {
            return Err(Diagnostic::coded_at(
                "AU2008",
                span,
                "callable equality is not supported; compare results or use an explicit discriminant",
            )
            .with_note(NO_IDENTITY_EQUALITY_NOTE));
        }
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
            self.require_array_equality_eligible(
                &left_ty,
                format!("cannot compare `{left_ty}`"),
                span,
            )?;
            if right_ty != left_ty {
                self.require_array_equality_eligible(
                    &right_ty,
                    format!("cannot compare `{right_ty}`"),
                    span,
                )?;
            }
        }
        if left_ty.as_raw_pointer().is_some() || right_ty.as_raw_pointer().is_some() {
            self.type_names.uses_raw_pointer.set(true);
            return if left_ty == right_ty && matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                Ok(Type::named("bool"))
            } else {
                Err(Diagnostic::coded_at(
                    "AU2083",
                    span,
                    "pointers support equality between matching pointer types",
                ))
            };
        }
        if let Some(result) = builtin_duration_binary_result(op, &left_ty, &right_ty) {
            return Ok(result);
        }
        if let Some(method) = crate::call::set_binary_method(op, &left_ty, &right_ty) {
            // A new set holds copies of elements.
            self.reject_rng_duplication(&format!("set.{method}"), &left_ty, span)?;
            return Ok(left_ty);
        }
        let opaque_operand = if self.is_opaque_handle_type(&left_ty) {
            Some(&left_ty)
        } else if self.is_opaque_handle_type(&right_ty) {
            Some(&right_ty)
        } else {
            None
        };
        if let Some(handle_ty) = opaque_operand {
            let arithmetic_operator = match op {
                BinaryOp::Add => Some("+"),
                BinaryOp::Sub => Some("-"),
                BinaryOp::Mul => Some("*"),
                BinaryOp::Div => Some("/"),
                BinaryOp::FloorDiv => Some("//"),
                BinaryOp::Mod => Some("%"),
                _ => None,
            };
            if let Some(operator) = arithmetic_operator {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    span,
                    format!(
                        "opaque FFI handle `{handle_ty}` does not support operator `{operator}`; FFI v0 does not expose raw pointer arithmetic"
                    ),
                )
                .with_help(
                    "declare a reviewed extern function for the native handle operation instead of manipulating its address",
                ));
            }
            let ordering_operator = match op {
                BinaryOp::Less => Some("<"),
                BinaryOp::LessEq => Some("<="),
                BinaryOp::Greater => Some(">"),
                BinaryOp::GreaterEq => Some(">="),
                _ => None,
            };
            if let Some(operator) = ordering_operator {
                return Err(Diagnostic::coded_at(
                    "AU2003",
                    span,
                    format!(
                        "opaque FFI handle `{handle_ty}` does not support operator `{operator}`; FFI v0 does not define ordering for foreign addresses"
                    ),
                )
                .with_help(
                    "compare a stable scalar or str ordering key exposed by the binding instead of a foreign address",
                ));
            }
        }
        if matches!(
            op,
            BinaryOp::Less | BinaryOp::LessEq | BinaryOp::Greater | BinaryOp::GreaterEq
        ) && (matches!(left_ty, Type::Tuple(_)) || matches!(right_ty, Type::Tuple(_)))
        {
            // Tuples of one type whose elements all have a built-in order
            // compare lexicographically (ADR-0296).
            if left_ty == right_ty && crate::mir::is_builtin_ordered_tuple(&left_ty) {
                return Ok(Type::named("bool"));
            }
            if left_ty != right_ty {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    span,
                    format!(
                        "tuple ordering operands must have the same type, found `{left_ty}` and `{right_ty}`"
                    ),
                ));
            }
            return Err(Diagnostic::coded_at(
                "AU2003",
                span,
                format!(
                    "tuple `{left_ty}` has no order: tuple ordering needs every element to be an integer, float, `str`, `Duration`, or such a tuple"
                ),
            )
            .with_help("compare the elements explicitly, or sort with a `key` that returns an orderable value"));
        }
        if matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
            && left_ty != right_ty
            && (matches!(left_ty, Type::Tuple(_)) || matches!(right_ty, Type::Tuple(_)))
        {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "tuple equality operands must have the same type, found `{}` and `{}`",
                    left_ty, right_ty
                ),
            ));
        }
        if is_duration_type(&left_ty) || is_duration_type(&right_ty) {
            return Err(Diagnostic::coded_at(
                "AU2003",
                span,
                format!(
                    "unsupported Duration operands: `{}` and `{}`; supported forms are `Duration + Duration`, `Duration - Duration`, `Duration * int64`, `int64 * Duration`, `Duration // int64`, and comparisons between two Duration values",
                    left_ty, right_ty
                ),
            ));
        }
        if op == BinaryOp::Div && left_ty == right_ty && is_integer_type(&left_ty) {
            return Err(Diagnostic::at(
                span,
                "integer `/` is not supported; use `//` for floor division, or call `.to_float()` on both operands for true division",
            ));
        }
        let is_set =
            |ty: &Type| matches!(ty, Type::Named(name, args) if name == "set" && args.len() == 1);
        if matches!(
            op,
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::Sub
        ) && is_set(&left_ty)
            && is_set(&right_ty)
        {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "set operators need two sets of one element type, found `{left_ty}` and `{right_ty}`"
                ),
            ));
        }
        if matches!(
            op,
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::Shl | BinaryOp::Shr
        ) && (!is_integer_type(&left_ty) || !is_integer_type(&right_ty))
        {
            return Err(Diagnostic::coded_at(
                "AU2003",
                span,
                format!(
                    "bitwise and shift operators require integer operands, found `{left_ty}` and `{right_ty}`"
                ),
            ));
        }
        if op == BinaryOp::Pow && (!is_numeric_type(&left_ty) || !is_numeric_type(&right_ty)) {
            return Err(Diagnostic::coded_at(
                "AU2003",
                span,
                format!("power requires numeric operands, found `{left_ty}` and `{right_ty}`"),
            ));
        }
        if matches!(
            op,
            BinaryOp::Pow
                | BinaryOp::BitAnd
                | BinaryOp::BitOr
                | BinaryOp::BitXor
                | BinaryOp::Shl
                | BinaryOp::Shr
        ) && left_ty != right_ty
        {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "binary operator operands must match exactly, found `{left_ty}` and `{right_ty}`"
                ),
            ));
        }
        if let Some(list_ty) = list_binary_result_type(op, &left_ty, &right_ty) {
            let operation = if op == BinaryOp::Add {
                "list concatenation"
            } else {
                "list repetition"
            };
            if let Some(element_ty) = vec_element_type(&list_ty) {
                self.reject_rng_duplication(operation, element_ty, span)?;
            }
            return Ok(list_ty);
        }
        let list_like = |ty: &Type| matches!(ty, Type::Named(name, args) if matches!(name.as_str(), "list" | "Span") && args.len() == 1);
        if op == BinaryOp::Add && list_like(&left_ty) && list_like(&right_ty) {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "list concatenation needs two lists of one element type, found `{left_ty}` and `{right_ty}`"
                ),
            ));
        }
        if op == BinaryOp::Mul && (list_like(&left_ty) || list_like(&right_ty)) {
            return Err(Diagnostic::coded_at(
                "AU2002",
                span,
                format!(
                    "list repetition needs a list and an integer count, found `{left_ty}` and `{right_ty}`"
                ),
            )
            .with_help("the count is an `int64` or a losslessly narrower integer"));
        }
        match (op, &left_ty, &right_ty) {
            (BinaryOp::And | BinaryOp::Or, Type::Named(name, args), _)
                if args.is_empty() && name == "bool" && left_ty == right_ty =>
            {
                Ok(Type::named("bool"))
            }
            (BinaryOp::Add, Type::Named(name, args), _)
                if args.is_empty()
                    && left_ty == right_ty
                    && (is_integer_type(&left_ty) || is_float_type(&left_ty) || name == "str") =>
            {
                Ok(left_ty)
            }
            (
                BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::FloorDiv | BinaryOp::Mod,
                _,
                _,
            ) if left_ty == right_ty && (is_integer_type(&left_ty) || is_float_type(&left_ty)) => {
                Ok(left_ty)
            }
            (BinaryOp::Pow, _, _)
                if left_ty == right_ty
                    && (is_integer_type(&left_ty) || is_float_type(&left_ty)) =>
            {
                Ok(left_ty)
            }
            (
                BinaryOp::BitAnd
                | BinaryOp::BitOr
                | BinaryOp::BitXor
                | BinaryOp::Shl
                | BinaryOp::Shr,
                _,
                _,
            ) if left_ty == right_ty && is_integer_type(&left_ty) => Ok(left_ty),
            (BinaryOp::Eq | BinaryOp::NotEq, _, _) if left_ty == right_ty => {
                Ok(Type::named("bool"))
            }
            (BinaryOp::Less | BinaryOp::LessEq | BinaryOp::Greater | BinaryOp::GreaterEq, _, _)
                if left_ty == right_ty
                    && (is_integer_type(&left_ty)
                        || is_float_type(&left_ty)
                        || left_ty == Type::named("str")) =>
            {
                Ok(Type::named("bool"))
            }
            _ => {
                if let Some(operator) =
                    self.type_of_binary_operator_via_trait(span, op, &left_ty, &right_ty)?
                {
                    Ok(operator.return_type)
                } else if left_ty != right_ty {
                    let non_optional_none_type = if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                        match (&left_ty, &right_ty) {
                            (Type::Unit, other) if !type_admits_none(other) => Some(other),
                            (other, Type::Unit) if !type_admits_none(other) => Some(other),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(non_optional_ty) = non_optional_none_type {
                        return Err(Diagnostic::at(
                            span,
                            format!(
                                "type `{}` is not optional; only `T | None` values can be compared with `None`",
                                non_optional_ty
                            ),
                        ));
                    }
                    Err(Diagnostic::at(
                        span,
                        format!(
                            "binary operator operands must match, found `{}` and `{}`",
                            left_ty, right_ty
                        ),
                    ))
                } else if matches!(left_ty, Type::Union(_)) {
                    // Unions have no ordering or arithmetic even when every
                    // member does (ADR-0052 A6).
                    Err(Diagnostic::coded_at(
                        "AU2003",
                        span,
                        format!(
                            "operator `{}` is not supported for union `{}`: unions have no ordering or arithmetic",
                            binary_operator_symbol(op),
                            left_ty
                        ),
                    )
                    .with_help("select one member with a type pattern before comparing or computing"))
                } else {
                    Err(Diagnostic::at(
                        span,
                        format!("unsupported operands for binary expression: `{}`", left_ty),
                    ))
                }
            }
        }
    }

    fn type_of_unary_operator_via_trait(
        &self,
        span: crate::diag::Span,
        op: UnaryOp,
        value_ty: &Type,
    ) -> Result<Option<ResolvedUnaryOperatorAccess>> {
        let Some((trait_name, method_name)) = unary_operator_trait(op) else {
            return Ok(None);
        };
        if let Type::TypeParam(type_param_name) = value_ty {
            let Some(method) = self.operator_method_from_type_param(
                type_param_name,
                trait_name,
                method_name,
                None,
            )?
            else {
                return Ok(None);
            };
            let operation = format!("operator trait `{}.{}`", trait_name, method_name);
            self.enforce_resolved_rng_clone_obligations_before_method_inference(
                &operation,
                &method.rng_clone_safe_types,
                &method.decl.type_params,
                span,
            )?;
            self.enforce_resolved_array_equality_obligations_before_method_inference(
                &operation,
                &method.array_equality_safe_types,
                span,
            )?;
            let substitutions = self.infer_method_type_substitutions(
                &operation,
                &method.decl.type_params,
                &method.signature.params,
                &method.type_param_bounds,
                &method.signature.rng_clone_safe_type_params,
                &method.signature.array_equality_safe_type_params,
                &[],
                HashMap::new(),
                span,
            )?;
            let receiver_passing = method.decl.receiver.unwrap_or(ReceiverKind::Value);
            let return_type = substitute_type(&method.signature.return_type, &substitutions);
            return Ok(Some(ResolvedUnaryOperatorAccess {
                return_type,
                receiver_passing,
            }));
        }
        let Some((method, substitutions)) =
            self.operator_method_for_concrete_type(span, value_ty, trait_name, method_name, None)?
        else {
            return Ok(None);
        };
        let operation = format!("operator trait `{}.{}`", trait_name, method_name);
        self.enforce_resolved_rng_clone_obligations_before_method_inference(
            &operation,
            &method.rng_clone_safe_types,
            &method.decl.type_params,
            span,
        )?;
        self.enforce_resolved_array_equality_obligations_before_method_inference(
            &operation,
            &method.array_equality_safe_types,
            span,
        )?;
        let substitutions = self.infer_method_type_substitutions(
            &operation,
            &method.decl.type_params,
            &method.signature.params,
            &method.type_param_bounds,
            &method.signature.rng_clone_safe_type_params,
            &method.signature.array_equality_safe_type_params,
            &[],
            substitutions,
            span,
        )?;
        let receiver_passing = method.decl.receiver.unwrap_or(ReceiverKind::Value);
        let return_type = substitute_type(&method.signature.return_type, &substitutions);
        Ok(Some(ResolvedUnaryOperatorAccess {
            return_type,
            receiver_passing,
        }))
    }

    fn type_of_binary_operator_via_trait(
        &self,
        span: crate::diag::Span,
        op: BinaryOp,
        left_ty: &Type,
        right_ty: &Type,
    ) -> Result<Option<ResolvedBinaryOperatorAccess>> {
        let Some((trait_name, method_name)) = binary_operator_trait(op) else {
            return Ok(None);
        };
        if let Type::TypeParam(type_param_name) = left_ty {
            let Some(method) = self.operator_method_from_type_param(
                type_param_name,
                trait_name,
                method_name,
                Some(right_ty),
            )?
            else {
                return Ok(None);
            };
            let operation = format!("operator trait `{}.{}`", trait_name, method_name);
            self.enforce_resolved_rng_clone_obligations_before_method_inference(
                &operation,
                &method.rng_clone_safe_types,
                &method.decl.type_params,
                span,
            )?;
            self.enforce_resolved_array_equality_obligations_before_method_inference(
                &operation,
                &method.array_equality_safe_types,
                span,
            )?;
            let substitutions = self.infer_method_type_substitutions(
                &operation,
                &method.decl.type_params,
                &method.signature.params,
                &method.type_param_bounds,
                &method.signature.rng_clone_safe_type_params,
                &method.signature.array_equality_safe_type_params,
                std::slice::from_ref(right_ty),
                HashMap::new(),
                span,
            )?;
            let receiver_passing = method.decl.receiver.unwrap_or(ReceiverKind::Value);
            let rhs_passing = method
                .signature
                .param_passings
                .first()
                .copied()
                .unwrap_or(ReceiverKind::Value);
            let return_type = substitute_type(&method.signature.return_type, &substitutions);
            return Ok(Some(ResolvedBinaryOperatorAccess {
                return_type,
                receiver_passing,
                rhs_passing,
            }));
        }
        let Some((method, substitutions)) = self.operator_method_for_concrete_type(
            span,
            left_ty,
            trait_name,
            method_name,
            Some(right_ty),
        )?
        else {
            return Ok(None);
        };
        let operation = format!("operator trait `{}.{}`", trait_name, method_name);
        self.enforce_resolved_rng_clone_obligations_before_method_inference(
            &operation,
            &method.rng_clone_safe_types,
            &method.decl.type_params,
            span,
        )?;
        self.enforce_resolved_array_equality_obligations_before_method_inference(
            &operation,
            &method.array_equality_safe_types,
            span,
        )?;
        let substitutions = self.infer_method_type_substitutions(
            &operation,
            &method.decl.type_params,
            &method.signature.params,
            &method.type_param_bounds,
            &method.signature.rng_clone_safe_type_params,
            &method.signature.array_equality_safe_type_params,
            std::slice::from_ref(right_ty),
            substitutions,
            span,
        )?;
        let receiver_passing = method.decl.receiver.unwrap_or(ReceiverKind::Value);
        let rhs_passing = method
            .signature
            .param_passings
            .first()
            .copied()
            .unwrap_or(ReceiverKind::Value);
        let return_type = substitute_type(&method.signature.return_type, &substitutions);
        if matches!(
            op,
            BinaryOp::Less | BinaryOp::LessEq | BinaryOp::Greater | BinaryOp::GreaterEq
        ) && return_type != Type::named("bool")
        {
            return Err(Diagnostic::at(
                span,
                format!(
                    "operator trait `{}` for `{}` must return `bool`",
                    trait_name, method_name
                ),
            ));
        }
        Ok(Some(ResolvedBinaryOperatorAccess {
            return_type,
            receiver_passing,
            rhs_passing,
        }))
    }

    fn type_check_builtin_class_constructor(
        &self,
        constructor: BuiltinClassConstructor,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        has_explicit_type_args: bool,
        result_type: Type,
    ) -> Result<Type> {
        if has_explicit_type_args {
            return Err(Diagnostic::at(
                span,
                format!(
                    "`{}` does not take explicit type arguments",
                    constructor.qualified_name()
                ),
            ));
        }
        let ordered_args = constructor.bind_args(args, span)?;
        let seed_arg = required_ordered_arg(
            &ordered_args,
            0,
            span,
            "internal error: random.Rng should bind one seed argument",
        )?;
        let actual =
            self.type_of_expr_hint(&seed_arg.value, locals, Some(&Type::named("int64")))?;
        if actual != Type::named("int64") {
            return Err(Diagnostic::coded_at(
                "AU2002",
                seed_arg.span,
                format!(
                    "`{}` expects `int64` for `seed`, found `{}`",
                    constructor.qualified_name(),
                    actual
                ),
            ));
        }
        Ok(result_type)
    }

    #[allow(clippy::too_many_arguments)]
    fn type_check_user_class_constructor(
        &self,
        class: &ClassInfo,
        surface_name: &str,
        constructor_name: &str,
        class_type_name: String,
        explicit_type_args: Option<&[TypeRef]>,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if let Some(initializer) = class.initializer() {
            return self.type_check_initializer_call(
                class,
                initializer,
                surface_name,
                class_type_name,
                explicit_type_args,
                args,
                span,
                locals,
                expected,
            );
        }
        let mut substitutions = if let Some(type_args) = explicit_type_args {
            self.explicit_type_substitutions(
                &class.decl.type_params,
                type_args,
                span,
                &format!("class constructor `{}`", constructor_name),
            )?
        } else {
            match expected {
                Some(Type::Named(expected_name, expected_args))
                    if expected_name == &class_type_name
                        && expected_args.len() == class.decl.type_params.len() =>
                {
                    substitutions_from_decl_type_args(&class.decl.type_params, expected_args)
                }
                _ => HashMap::new(),
            }
        };
        let mut provided = HashMap::new();
        let mut next_positional_field = 0usize;
        let mut saw_named = false;
        for argument in args {
            let field_name = if let Some(field_name) = argument.name.as_ref() {
                saw_named = true;
                field_name
            } else {
                if saw_named {
                    return Err(Diagnostic::at(
                        argument.span,
                        "positional class constructor arguments must come before named arguments",
                    ));
                }
                let Some(field_decl) = class.decl.fields.get(next_positional_field) else {
                    return Err(Diagnostic::at(
                        argument.span,
                        format!(
                            "class constructor `{}` received too many positional arguments",
                            surface_name
                        ),
                    ));
                };
                next_positional_field += 1;
                &field_decl.name
            };
            let Some(field_info) = class.fields.get(field_name) else {
                return Err(Diagnostic::at(
                    argument.span,
                    format!(
                        "class `{}` has no field named `{}`",
                        surface_name, field_name
                    ),
                ));
            };
            if self.is_external_module(&class.module_name) && !field_info.public {
                return Err(Diagnostic::at(
                    argument.span,
                    format!("field `{}` is private on `{}`", field_name, class.decl.name),
                ));
            }
            if provided.insert(field_name.clone(), ()).is_some() {
                return Err(Diagnostic::at(
                    argument.span,
                    format!("field `{}` was provided more than once", field_name),
                ));
            }

            let hinted_field_ty = substitute_type(&field_info.ty, &substitutions);
            // An empty literal gives no element type, so a class parameter it
            // stands for would stay unresolved and reach the runtime.
            let empty_literal = matches!(
                &argument.value.kind,
                ExprKind::List(elements) | ExprKind::Set(elements) if elements.is_empty()
            ) || matches!(&argument.value.kind, ExprKind::Map(entries) if entries.is_empty());
            if empty_literal {
                if let Some(type_param) = class.decl.type_params.iter().find(|type_param| {
                    !substitutions.contains_key(*type_param)
                        && type_mentions_type_param(&hinted_field_ty, type_param)
                }) {
                    return Err(Diagnostic::coded_at(
                        "AU2002",
                        argument.value.span,
                        format!(
                            "cannot infer type parameter `{type_param}` for class constructor `{constructor_name}` from an empty literal"
                        ),
                    )
                    .with_help(format!(
                        "annotate the binding, as in `value: {}[...] = ...`, or write the type arguments on the constructor",
                        class.decl.name
                    )));
                }
            }
            if self
                .direct_view_value_kind(&argument.value, locals)?
                .is_some()
            {
                return Err(Diagnostic::coded_at(
                    "AU3010",
                    argument.value.span,
                    format!("view cannot be stored in field `{field_name}` of `{surface_name}`"),
                )
                .with_help("store an explicit owned clone instead"));
            }
            let actual =
                match self.type_of_expr_hint(&argument.value, locals, Some(&hinted_field_ty)) {
                    Ok(actual) => actual,
                    Err(error)
                        if has_unresolved_type_params(&hinted_field_ty)
                            && !self.expr_can_use_partial_expected_hint(&argument.value) =>
                    {
                        match self.type_of_expr(&argument.value, locals) {
                            Ok(actual) => actual,
                            Err(_) => return Err(error),
                        }
                    }
                    Err(error) => return Err(error),
                };
            if let Err(error) = unify_type_pattern(&field_info.ty, &actual, &mut substitutions) {
                let message = format!(
                    "field `{}` expects `{}`, found `{}` ({})",
                    field_name, hinted_field_ty, actual, error.message
                );
                return Err(if error.code == "AU2010" {
                    Diagnostic::coded_at("AU2010", argument.span, message)
                } else {
                    Diagnostic::at(argument.span, message)
                });
            }
            let resolved_field_ty = substitute_type(&field_info.ty, &substitutions);
            if type_contains_loan_closure(&actual) {
                return Err(Diagnostic::coded_at(
                    "AU3010",
                    argument.value.span,
                    "a closure containing a live view cannot be stored in a class field",
                )
                .with_help(
                    "keep the loan closure in its matching inferred local and call it directly",
                ));
            }
            if type_contains_closure_value(&actual) {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    argument.value.span,
                    format!("expected `{resolved_field_ty}`, found `{actual}`"),
                )
                .with_help(
                    "capturing closures cannot be stored in fields because a written `def` type erases capture metadata; use a named function or a capture-free lambda",
                ));
            }
            // Replay even Copy-valued constructor arguments. The replay is a
            // no-op for ordinary Copy values, but it recursively rejects a
            // returned-view result hidden behind a conditional or match arm.
            self.consume_value_expr(&argument.value, locals)?;
        }

        for field in &class.decl.fields {
            if !provided.contains_key(&field.name) && field.default.is_none() {
                if self.is_external_module(&class.module_name) && !field.public {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "class constructor `{}` cannot initialize private field `{}` from another module",
                            class.decl.name, field.name
                        ),
                    ));
                }
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "class constructor `{}` is missing required field `{}`",
                        surface_name, field.name
                    ),
                ));
            }
        }

        // A type parameter that only a bound names, as `T` in
        // `Pipe[T, S: IntoIterator[T]]`, comes from the implementation for `S`.
        let mut bound_params = class.decl.type_params.clone();
        bound_params.extend(hidden_bound_type_params(
            &class.decl.type_params,
            &class.type_param_bounds,
        ));
        self.infer_bound_only_type_args(
            &bound_params,
            &class.type_param_bounds,
            &mut substitutions,
        );
        let mut resolved_args = Vec::with_capacity(class.decl.type_params.len());
        for type_param in &class.decl.type_params {
            let Some(resolved) = substitutions.get(type_param).cloned() else {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "cannot infer type parameter `{}` for class constructor `{}`",
                        type_param, constructor_name
                    ),
                ));
            };
            resolved_args.push(resolved);
        }
        let mut resolved_substitutions =
            substitutions_from_decl_type_args(&class.decl.type_params, &resolved_args);
        // A class bound such as `S: IntoIterator[T]` names a hidden `S.Iter`
        // that the implementation for the resolved `S` fixes.
        self.infer_bound_only_type_args(
            &bound_params,
            &class.type_param_bounds,
            &mut resolved_substitutions,
        );
        for (index, type_param) in class.decl.type_params.iter().enumerate() {
            let Some(bounds) = class.type_param_bounds.get(type_param) else {
                continue;
            };
            let mut resolved_bounds = Vec::with_capacity(bounds.len());
            for bound in bounds {
                resolved_bounds.push(substitute_trait_bound(bound, &resolved_substitutions));
            }
            self.assert_type_satisfies_bounds(&resolved_args[index], &resolved_bounds, span)?;
        }

        Ok(Type::Named(class_type_name, resolved_args))
    }

    /// Checks a class call against the class's `__init__` contract with the
    /// receiver removed (ADR-0059). The class's type parameters are the
    /// call's type parameters, so the call infers them from the initializer
    /// arguments or takes them explicitly.
    #[allow(clippy::too_many_arguments)]
    fn type_check_initializer_call(
        &self,
        class: &ClassInfo,
        initializer: &MethodInfo,
        surface_name: &str,
        class_type_name: String,
        explicit_type_args: Option<&[TypeRef]>,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if self.is_external_module(&class.module_name) && !initializer.decl.public {
            return Err(Diagnostic::coded_at(
                "AU2001",
                span,
                format!(
                    "the initializer of `{}` is private to its module",
                    class.decl.name
                ),
            )
            .with_help(format!(
                "construct `{}` through one of its public associated functions, or declare `public def __init__`",
                class.decl.name
            )));
        }
        let seed_substitutions = if let Some(type_args) = explicit_type_args {
            self.explicit_type_substitutions(
                &class.decl.type_params,
                type_args,
                span,
                &format!("class `{}`", surface_name),
            )?
        } else {
            HashMap::new()
        };
        let result_type = Type::Named(
            class_type_name,
            class
                .decl
                .type_params
                .iter()
                .cloned()
                .map(Type::TypeParam)
                .collect(),
        );
        self.type_check_callable_args(
            &format!("class `{}`", surface_name),
            &class.decl.type_params,
            &initializer.decl.params,
            &initializer.signature.param_passings,
            &initializer.signature.params,
            &result_type,
            &initializer.type_param_bounds,
            &initializer.signature.rng_clone_safe_type_params,
            &initializer.signature.array_equality_safe_type_params,
            args,
            span,
            locals,
            expected,
            seed_substitutions,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn type_check_user_enum_variant_constructor(
        &self,
        enum_info: &EnumInfo,
        enum_name: &str,
        enum_type_name: String,
        variant_name: &str,
        explicit_type_args: Option<&[TypeRef]>,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        let Some(variant) = enum_info.variants.get(variant_name) else {
            return Err(Diagnostic::at(
                span,
                format!("enum `{}` has no variant `{}`", enum_name, variant_name),
            ));
        };
        let mut substitutions = if let Some(type_args) = explicit_type_args {
            self.explicit_type_substitutions(
                &enum_info.decl.type_params,
                type_args,
                span,
                &format!("enum `{}`", enum_name),
            )?
        } else {
            match expected {
                Some(Type::Named(expected_name, expected_args))
                    if expected_name == &enum_type_name
                        && expected_args.len() == enum_info.decl.type_params.len() =>
                {
                    substitutions_from_decl_type_args(&enum_info.decl.type_params, expected_args)
                }
                _ => HashMap::new(),
            }
        };
        let ordered_args = self.variant_payload_arguments(
            args,
            span,
            variant_name,
            enum_name,
            &variant.payloads,
            variant.named_payloads,
        )?;
        for (argument, payload) in ordered_args.iter().zip(variant.payloads.iter()) {
            self.reject_owned_view_value(&argument.value, locals, "an enum payload")?;
            let hinted_payload_ty = substitute_type(&payload.ty, &substitutions);
            let actual = if has_unresolved_type_params(&hinted_payload_ty) {
                self.type_of_expr(&argument.value, locals)?
            } else {
                self.type_of_expr_hint(&argument.value, locals, Some(&hinted_payload_ty))?
            };
            if let Err(error) = unify_type_pattern(&payload.ty, &actual, &mut substitutions) {
                return Err(Diagnostic::at(
                    argument.span,
                    format!(
                        "variant `{}` of enum `{}` expects `{}`, found `{}` ({})",
                        variant_name, enum_name, hinted_payload_ty, actual, error.message
                    ),
                ));
            }
            if type_contains_loan_closure(&actual) {
                return Err(Diagnostic::coded_at(
                    "AU3010",
                    argument.value.span,
                    "a closure containing a live view cannot be stored in an enum payload",
                )
                .with_help(
                    "keep the loan closure in its matching inferred local and call it directly",
                ));
            }
            // Replaying Copy payloads is normally a no-op, but a view of a
            // Copy pointee is still a descriptor and must not decay into an
            // owned enum snapshot.
            self.consume_value_expr(&argument.value, locals)?;
        }

        // A type parameter that only a bound names, as `T` in
        // `Source[T, S: IntoIterator[T]]`, comes from the implementation for `S`.
        let mut bound_params = enum_info.decl.type_params.clone();
        bound_params.extend(hidden_bound_type_params(
            &enum_info.decl.type_params,
            &enum_info.type_param_bounds,
        ));
        self.infer_bound_only_type_args(
            &bound_params,
            &enum_info.type_param_bounds,
            &mut substitutions,
        );
        let mut resolved_args = Vec::with_capacity(enum_info.decl.type_params.len());
        for type_param in &enum_info.decl.type_params {
            let Some(resolved) = substitutions.get(type_param).cloned() else {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "cannot infer type parameter `{}` for enum variant `{}.{}`",
                        type_param, enum_name, variant_name
                    ),
                ));
            };
            resolved_args.push(resolved);
        }
        let mut resolved_substitutions =
            substitutions_from_decl_type_args(&enum_info.decl.type_params, &resolved_args);
        // An enum bound such as `S: IntoIterator[T]` names a hidden `S.Iter`
        // that the implementation for the resolved `S` fixes.
        self.infer_bound_only_type_args(
            &bound_params,
            &enum_info.type_param_bounds,
            &mut resolved_substitutions,
        );
        for (index, type_param) in enum_info.decl.type_params.iter().enumerate() {
            let Some(bounds) = enum_info.type_param_bounds.get(type_param) else {
                continue;
            };
            let mut resolved_bounds = Vec::with_capacity(bounds.len());
            for bound in bounds {
                resolved_bounds.push(substitute_trait_bound(bound, &resolved_substitutions));
            }
            self.assert_type_satisfies_bounds(&resolved_args[index], &resolved_bounds, span)?;
        }

        Ok(Type::Named(enum_type_name, resolved_args))
    }

    /// A task group exists only as a `with` item, so leaving the block
    /// always waits for its children and none can outlive the function.
    fn require_task_group_in_with(&self, span: crate::diag::Span) -> Result<()> {
        if self.with_task_group_call.get() == Some(span) {
            return Ok(());
        }
        Err(Diagnostic::coded_at(
            "AU2019",
            span,
            "a `TaskGroup` must be created as a `with` item",
        )
        .with_help(
            "write `with group = TaskGroup():` so the block waits for every task the group starts",
        ))
    }

    fn type_of_call(
        &self,
        callee: &Expr,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if let Some(result) = self.c_layout_query(callee, args, locals) {
            return result.map(|_| Type::named("uint64"));
        }
        if let Some(ty) = self.check_delegated_call(callee, args, span, locals, expected)? {
            return Ok(ty);
        }
        let indexed = callee.indexed_collection_callee(|object| {
            self.type_of_expr_without_move_state(object, locals, None)
                .is_ok_and(|ty| {
                    vec_element_type(&ty).is_some() || map_key_value_types(&ty).is_some()
                })
        });
        let callee = indexed.as_ref().unwrap_or(callee);
        // The parser preserves `f[T](...)` as `Specialize`, while a grouping
        // boundary necessarily leaves `(f[T])(...)` as `Group(Index(...))`.
        // Recover the same direct-call specialization only when the indexed
        // object is known to be a returned-view callable; ordinary runtime
        // indexing remains untouched.
        if let Some(binding) = grouped_name(callee).and_then(|name| locals.get(name)) {
            if binding.local_function == Some(LocalFunctionBinding::RecursiveCall) {
                let Type::Function {
                    params,
                    return_type,
                } = binding.ty.clone()
                else {
                    unreachable!("a recursive local function has its declared signature");
                };
                return self.type_check_function_value_args(
                    &params,
                    &return_type,
                    args,
                    span,
                    locals,
                    expected,
                );
            }
        }
        self.check_recursive_call(callee, args, locals)?;
        let grouped = grouped_expr(callee);
        let mut grouped_specialization_base = None;
        let mut grouped_specialization_args = None;
        if matches!(&callee.kind, ExprKind::Group(_)) {
            if let ExprKind::Index { object, index } = &grouped.kind {
                if self
                    .returned_view_callee(object, locals)?
                    .is_some_and(|(decl, _, _)| decl.view_return.is_some())
                {
                    let type_arg_exprs = match &index.kind {
                        ExprKind::Tuple(elements) => elements.as_slice(),
                        _ => std::slice::from_ref(&**index),
                    };
                    let type_refs = type_arg_exprs
                        .iter()
                        .map(Self::spawn_type_ref_from_expr)
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| {
                            Diagnostic::at(
                                index.span,
                                "function specialization expects type arguments",
                            )
                        })?;
                    grouped_specialization_base = Some(object.as_ref());
                    grouped_specialization_args = Some(type_refs);
                }
            }
        }
        let (base_callee, explicit_type_args) = match (
            grouped_specialization_base,
            grouped_specialization_args.as_deref(),
        ) {
            (Some(base), Some(type_args)) => (base, Some(type_args)),
            _ => self.peel_specialization(callee),
        };

        let resolve_alias = |expr: &Expr| match &expr.kind {
            ExprKind::Name(name) if !locals.contains_key(name) => self
                .current_module_namespace()
                .and_then(|namespace| namespace.all_aliases.get(name))
                .or_else(|| self.type_names.checked_aliases.get(name))
                .or_else(|| self.type_names.imported_aliases.get(name)),
            ExprKind::Member { .. } => {
                self.qualified_module_item(expr).and_then(|(module, name)| {
                    self.module_namespace(&module)
                        .and_then(|namespace| namespace.aliases.get(&name))
                })
            }
            _ => None,
        };
        let inferred_alias = resolve_alias(grouped_expr(callee));
        if let Some(alias) = inferred_alias {
            let bare_alias_callee = matches!(
                grouped_expr(callee).kind,
                ExprKind::Name(_) | ExprKind::Member { .. }
            );
            let callable_alias = matches!(alias.target, Type::Function { .. } | Type::Callable(_));
            if callable_alias && bare_alias_callee && !alias.decl.type_params.is_empty() {
                return Err(Diagnostic::coded_at(
                    "AU2002",
                    span,
                    format!(
                        "callable alias `{}` is generic; write its type arguments, as in `{}[...](value)`",
                        alias.decl.name, alias.decl.name
                    ),
                ));
            }
            if matches!(alias.target, Type::Function { .. }) && bare_alias_callee {
                return self.type_of_thin_alias_adapter(
                    &alias.decl.name,
                    &alias.target,
                    args,
                    span,
                    locals,
                );
            }
            if let Type::Callable(callable) = &alias.target {
                if bare_alias_callee {
                    return self.type_of_callable_pack(
                        &alias.decl.name,
                        &alias.target,
                        callable,
                        args,
                        span,
                        locals,
                    );
                }
            }
        }
        // `Alias[T, ...](value)` packs or adapts through a generic callable
        // alias with its type arguments written out.
        if let Some((base, type_args)) = specialized_alias_callee(grouped_expr(callee)) {
            if let Some(alias) = resolve_alias(base)
                .filter(|alias| matches!(alias.target, Type::Function { .. } | Type::Callable(_)))
            {
                let (name, target) = self.specialize_callable_alias(alias, &type_args, span)?;
                return match &target {
                    Type::Callable(callable) => {
                        self.type_of_callable_pack(&name, &target, callable, args, span, locals)
                    }
                    _ => self.type_of_thin_alias_adapter(&name, &target, args, span, locals),
                };
            }
        }
        if let Some(expanded) = expand_alias_callee(
            callee,
            &resolve_alias,
            &|ty| {
                lower_type(
                    ty,
                    self.type_names,
                    self.type_arities,
                    self.canonical_type_names,
                    &self.type_params,
                )
            },
            &|alias, types, span| {
                self.check_alias_constructor_bounds(
                    alias,
                    &substitutions_from_decl_type_args(&alias.decl.type_params, types),
                    span,
                )
            },
            self.module_name,
            self.canonical_type_names,
            self.type_names.expansion_budget(),
        )? {
            let result = self.type_of_call(&expanded, args, span, locals, expected)?;
            if let Some(alias) = inferred_alias {
                let mut substitutions = HashMap::new();
                unify_type_pattern(&alias.target, &result, &mut substitutions).map_err(
                    |error| {
                        Diagnostic::coded_at(
                            "AU2002",
                            span,
                            format!(
                                "constructor for alias `{}`: {}",
                                alias.decl.name, error.message
                            ),
                        )
                    },
                )?;
                self.check_alias_constructor_bounds(alias, &substitutions, span)?;
            }
            return Ok(result);
        }

        let extern_target = match &base_callee.kind {
            ExprKind::Name(name) if !locals.contains_key(name) => self
                .resolve_extern_function_info(name)
                .map(|function| (function, format!("extern function `{name}`"))),
            ExprKind::Member { .. } => {
                self.qualified_module_item(base_callee)
                    .and_then(|(module_path, function_name)| {
                        self.module_namespace(&module_path).and_then(|namespace| {
                            namespace
                                .extern_functions
                                .get(&function_name)
                                .map(|function| {
                                    (
                                        function,
                                        format!("extern function `{module_path}.{function_name}`"),
                                    )
                                })
                        })
                    })
            }
            _ => None,
        };
        if let Some((function, display_name)) = extern_target {
            if explicit_type_args.is_some() {
                return Err(Diagnostic::coded_at(
                    "AU2005",
                    span,
                    format!("{display_name} does not take type arguments"),
                ));
            }
            let function = function.with_raw_arguments(args, span, |arg| {
                self.type_of_expr_without_move_state(arg, locals, None).ok()
            })?;
            // C gets the address of code, so a callback argument is a
            // named function, which has no captured environment.
            for (index, param) in function.decl.params.iter().enumerate() {
                if !matches!(function.signature.params[index], Type::Function { .. }) {
                    continue;
                }
                let argument = args
                    .iter()
                    .find(|argument| argument.name.as_deref() == Some(param.name.as_str()))
                    .or_else(|| args.get(index).filter(|argument| argument.name.is_none()));
                let Some(argument) = argument else {
                    continue;
                };
                let named = match &argument.value.kind {
                    ExprKind::Name(name) if !locals.contains_key(name) => {
                        self.resolve_function_info(name)
                    }
                    _ => None,
                };
                if !named.is_some_and(|callback| callback.decl.type_params.is_empty()) {
                    return Err(Diagnostic::coded_at(
                        "AU2005",
                        argument.span,
                        format!(
                            "callback argument `{}` of {display_name} must name a top-level function",
                            param.name
                        ),
                    )
                    .with_help(
                        "C receives a plain function pointer, so the callback cannot be a lambda, a closure, a method, a generic function, or a function held in a variable",
                    ));
                }
            }
            return self.type_check_callable_args(
                &display_name,
                &[],
                &function.decl.params,
                &function.signature.param_passings,
                &function.signature.params,
                &function.signature.return_type,
                &BTreeMap::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
                args,
                span,
                locals,
                expected,
                HashMap::new(),
            );
        }

        if let ExprKind::Name(name) = &base_callee.kind {
            if self.resolve_opaque_handle_info(name).is_some() {
                return Err(Diagnostic::coded_at(
                    "AU2005",
                    span,
                    format!(
                        "opaque FFI handle `{name}` cannot be constructed by Aura code"
                    ),
                )
                .with_help(
                    "opaque handles are returned by an extern function and have no Aura-visible layout or constructor",
                ));
            }
        }

        if matches!(&base_callee.kind, ExprKind::Name(name) if name == "TaskGroup")
            && explicit_type_args.is_none()
        {
            if !args.is_empty() {
                return Err(Diagnostic::at(
                    span,
                    "`TaskGroup` does not take constructor arguments",
                ));
            }
            self.require_task_group_in_with(span)?;
            return Ok(Type::named("TaskGroup"));
        }

        if let (ExprKind::Name(name), Some(type_args)) = (&base_callee.kind, explicit_type_args) {
            if name == "Queue" {
                let explicit_args = self.lower_explicit_type_args(type_args)?;
                if explicit_args.len() != 1 {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "class `{}` expects exactly one type argument, found {}",
                            name,
                            explicit_args.len()
                        ),
                    ));
                }
                self.require_queue_payload_transfer(&explicit_args[0], span)?;
                let capacity_params = [crate::call::CallableParam::optional("capacity")];
                let ordered_args = bind_call_arguments(
                    &format!("class `{}`", name),
                    &capacity_params,
                    args,
                    span,
                    CallConvention::PositionalOrNamed,
                )?;
                if let Some(capacity_arg) = ordered_args[0] {
                    let actual = self.type_of_expr_hint(
                        &capacity_arg.value,
                        locals,
                        Some(&Type::named("int32")),
                    )?;
                    if actual != Type::named("int32") {
                        return Err(Diagnostic::at(
                            capacity_arg.span,
                            format!("field `capacity` expects `int32`, found `{}`", actual),
                        ));
                    }
                }
                return Ok(Type::Named("Queue".to_string(), explicit_args));
            }
            if name == "list" {
                let explicit_args = self.lower_explicit_type_args(type_args)?;
                if explicit_args.len() != 1 {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "class `{}` expects exactly one type argument, found {}",
                            name,
                            explicit_args.len()
                        ),
                    ));
                }
                if !args.is_empty() {
                    return Err(Diagnostic::at(
                        span,
                        "class `list` does not take constructor arguments; use a list literal or `append(...)`",
                    ));
                }
                return Ok(Type::Named("list".to_string(), explicit_args));
            }
            if name == "set" {
                let explicit_args = self.lower_explicit_type_args(type_args)?;
                if explicit_args.len() != 1 {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "class `{}` expects exactly one type argument, found {}",
                            name,
                            explicit_args.len()
                        ),
                    ));
                }
                self.require_array_equality_eligible(
                    &explicit_args[0],
                    format!("cannot use `{}` as a set element", explicit_args[0]),
                    span,
                )?;
                if !args.is_empty() {
                    return Err(Diagnostic::at(
                        span,
                        "class `set` does not take constructor arguments; use a set literal or `add(...)`",
                    ));
                }
                return Ok(Type::Named("set".to_string(), explicit_args));
            }
            if name == "dict" {
                let explicit_args = self.lower_explicit_type_args(type_args)?;
                if explicit_args.len() != 2 {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "class `{}` expects exactly two type arguments, found {}",
                            name,
                            explicit_args.len()
                        ),
                    ));
                }
                self.require_array_equality_eligible(
                    &explicit_args[0],
                    format!("cannot use `{}` as a dict key", explicit_args[0]),
                    span,
                )?;
                if !args.is_empty() {
                    return Err(Diagnostic::at(
                        span,
                        "class `dict` does not take constructor arguments; use a dict literal or indexed assignment",
                    ));
                }
                return Ok(Type::Named("dict".to_string(), explicit_args));
            }
            if name == "TaskGroup" {
                if !type_args.is_empty() {
                    return Err(Diagnostic::at(
                        span,
                        "`TaskGroup` does not take type arguments",
                    ));
                }
                if !args.is_empty() {
                    return Err(Diagnostic::at(
                        span,
                        "`TaskGroup` does not take constructor arguments",
                    ));
                }
                self.require_task_group_in_with(span)?;
                return Ok(Type::named("TaskGroup"));
            }
        }

        if let ExprKind::Member { object, field } = &base_callee.kind {
            if let ExprKind::Name(type_name) = &object.kind {
                if !locals.contains_key(type_name) {
                    if let Some(constructor) = BuiltinAssociatedFunction::resolve(type_name, field)
                    {
                        if explicit_type_args.is_some() {
                            return Err(Diagnostic::at(
                                span,
                                format!(
                                    "`{}.{}` does not take explicit type arguments",
                                    constructor.owner_name(),
                                    constructor.name()
                                ),
                            ));
                        }
                        let ordered_args = constructor.bind_args(args, span)?;
                        self.reject_builtin_associated_argument_sibling_overlap(
                            constructor,
                            args,
                            &ordered_args,
                            locals,
                        )?;
                        match constructor {
                            BuiltinAssociatedFunction::DurationMilliseconds
                            | BuiltinAssociatedFunction::DurationSeconds
                            | BuiltinAssociatedFunction::DurationMinutes => {
                                let value_arg = required_ordered_arg(
                                &ordered_args,
                                0,
                                span,
                                "internal error: Duration constructor should bind one value argument",
                            )?;
                                let actual = self.type_of_expr_hint(
                                    &value_arg.value,
                                    locals,
                                    Some(&Type::named("int64")),
                                )?;
                                if actual != Type::named("int64") {
                                    return Err(Diagnostic::at(
                                        value_arg.span,
                                        format!(
                                            "`Duration.{}` expects `int64`, found `{}`",
                                            constructor.name(),
                                            actual
                                        ),
                                    ));
                                }
                                return Ok(Type::named("Duration"));
                            }
                            BuiltinAssociatedFunction::StringFromBytes => {
                                let bytes_arg = required_ordered_arg(
                                    &ordered_args,
                                    0,
                                    span,
                                    "internal error: str.from_bytes should bind one bytes argument",
                                )?;
                                let expected =
                                    Type::Named("list".to_string(), vec![Type::named("uint8")]);
                                let actual = self.type_of_expr_hint(
                                    &bytes_arg.value,
                                    locals,
                                    Some(&expected),
                                )?;
                                if actual != expected {
                                    return Err(Diagnostic::at(
                                        bytes_arg.span,
                                        format!(
                                        "`str.from_bytes` expects `list[uint8]`, found `{actual}`"
                                    ),
                                    ));
                                }
                                return Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![Type::named("str"), Type::named("bytes.Error")],
                                ));
                            }
                            BuiltinAssociatedFunction::ArrayZeros
                            | BuiltinAssociatedFunction::ArrayFull
                            | BuiltinAssociatedFunction::ArrayFromVec => {
                                return Err(Diagnostic::coded_at(
                                    "AU2005",
                                    object.span,
                                    "Array associated functions require an explicit dtype such as `Array[int32]`",
                                ));
                            }
                            BuiltinAssociatedFunction::ListWithCapacity
                            | BuiltinAssociatedFunction::DictWithCapacity
                            | BuiltinAssociatedFunction::SetWithCapacity => {
                                return Err(Diagnostic::coded_at(
                                    "AU2005",
                                    object.span,
                                    format!(
                                        "`{type_name}.with_capacity` requires explicit type arguments"
                                    ),
                                ));
                            }
                        }
                    }
                }
            }
        }

        match &base_callee.kind {
            // A local binding shadows a builtin function name, so calling a
            // local function value named `sum` or `min` calls that value.
            ExprKind::Name(name)
                if !locals.contains_key(name) && BuiltinFunction::from_name(name).is_some() =>
            {
                let Some(builtin) = BuiltinFunction::from_name(name) else {
                    unreachable!("builtin lookup is stable during call checking");
                };
                let ordered_args = builtin.bind_args(args, span)?;
                self.reject_builtin_function_argument_sibling_overlap(
                    builtin,
                    args,
                    &ordered_args,
                    locals,
                )?;
                match builtin {
                    _ if builtin.is_collection_reduction(ordered_args.len()) => {
                        let values_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            format!(
                                "internal error: `{}` should bind one collection",
                                builtin.name()
                            ),
                        )?;
                        if generator_exprs::scalar_reduction(self, &values_arg.value, locals) {
                            return Err(self.record_generator(
                                values_arg.value.span,
                                generator_exprs::GeneratorSource::Reduction { clone: false },
                            ));
                        }
                        generator_exprs::note_eager(
                            self.module_name,
                            &values_arg.value,
                            // `any(g)` of a variable reads every item.
                            match (&values_arg.value.kind, builtin) {
                                (
                                    ExprKind::Name(_),
                                    BuiltinFunction::Any | BuiltinFunction::All,
                                ) => iterator_loops::EagerForm::List,
                                _ => iterator_loops::EagerForm::Reduction,
                            },
                        );
                        if matches!(builtin, BuiltinFunction::Any | BuiltinFunction::All) {
                            generator_exprs::note_lazy_reducer(
                                self.module_name,
                                &values_arg.value,
                                builtin.name(),
                            );
                        }
                        let values_ty =
                            span_as_list_type(self.type_of_expr(&values_arg.value, locals)?);
                        if let Some(collected) =
                            self.discover_collected_iterator_argument(&values_arg.value, &values_ty)
                        {
                            return Err(collected);
                        }
                        self.apply_builtin_function_argument_passing(
                            builtin, 0, values_arg, locals,
                        )?;
                        let element_ty = match &values_ty {
                            Type::Named(name, args) if name == "Range" && args.is_empty() => {
                                Some(Type::named("int64"))
                            }
                            Type::Named(name, args)
                                if matches!(name.as_str(), "list" | "set" | "Array")
                                    && args.len() == 1 =>
                            {
                                Some(args[0].clone())
                            }
                            _ => None,
                        };
                        let is_array = matches!(
                            &values_ty,
                            Type::Named(name, _) if name == "Array"
                        );
                        match (builtin, element_ty) {
                            (BuiltinFunction::Any | BuiltinFunction::All, Some(element))
                                if !is_array && element == Type::named("bool") =>
                            {
                                Ok(element)
                            }
                            (BuiltinFunction::Any | BuiltinFunction::All, _) => {
                                Err(Diagnostic::coded_at(
                                    "AU2002",
                                    values_arg.span,
                                    format!(
                                        "`{}(...)` expects `list[bool]` or `set[bool]`, found `{values_ty}`",
                                        builtin.name()
                                    ),
                                ))
                            }
                            (_, Some(element)) if is_numeric_type(&element) => Ok(element),
                            (BuiltinFunction::Min | BuiltinFunction::Max, Some(element))
                                if !is_array && element == Type::named("str") =>
                            {
                                Ok(element)
                            }
                            _ => Err(Diagnostic::coded_at(
                                "AU2002",
                                values_arg.span,
                                format!(
                                    "`{}(...)` expects a list, set, Range, or Array of numbers{}, found `{values_ty}`",
                                    builtin.name(),
                                    if builtin == BuiltinFunction::Sum {
                                        ""
                                    } else {
                                        ", or a list or set of `str`"
                                    }
                                ),
                            )
                            .with_help(if builtin == BuiltinFunction::Sum {
                                "`sum` adds up a collection of one numeric type; to join strings, use `\"\".join(values)`".to_string()
                            } else {
                                format!(
                                    "`{}` reduces a collection of one numeric type or of `str`; pass two or more numbers to compare values directly",
                                    builtin.name()
                                )
                            })),
                        }
                    }
                    BuiltinFunction::Sum | BuiltinFunction::Any | BuiltinFunction::All => {
                        unreachable!("`sum`, `any`, and `all` always reduce a collection")
                    }
                    BuiltinFunction::Sorted | BuiltinFunction::Reversed | BuiltinFunction::List => {
                        let values_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            format!(
                                "internal error: `{}` should bind one collection",
                                builtin.name()
                            ),
                        )?;
                        generator_exprs::note_eager(
                            self.module_name,
                            &values_arg.value,
                            iterator_loops::EagerForm::List,
                        );
                        let values_ty = self.type_of_expr(&values_arg.value, locals)?;
                        if let Some(collected) =
                            self.discover_collected_iterator_argument(&values_arg.value, &values_ty)
                        {
                            return Err(collected);
                        }
                        self.apply_builtin_function_argument_passing(
                            builtin, 0, values_arg, locals,
                        )?;
                        let ordered_only = builtin == BuiltinFunction::Reversed;
                        let Some(element_ty) =
                            sequence_builtin_element_type(&values_ty, !ordered_only)
                        else {
                            let accepted = if ordered_only {
                                "a list, Span, or Range"
                            } else {
                                "a list, Span, set, or Range"
                            };
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                values_arg.span,
                                format!(
                                    "`{}(...)` expects {accepted}, found `{values_ty}`",
                                    builtin.name()
                                ),
                            ));
                        };
                        self.reject_rng_duplication(builtin.name(), &element_ty, values_arg.span)?;
                        if builtin == BuiltinFunction::Sorted {
                            if let Some(compare_arg) = ordered_args[3] {
                                if let Some(key_arg) = ordered_args[1] {
                                    return Err(both_key_and_compare(key_arg.span));
                                }
                                self.comparator_callback_return_type(
                                    "list",
                                    compare_arg,
                                    &element_ty,
                                    locals,
                                )?;
                                self.apply_builtin_function_argument_passing(
                                    builtin,
                                    3,
                                    compare_arg,
                                    locals,
                                )?;
                            } else if let Some(key_arg) = ordered_args[1] {
                                let key_ty = self.vec_callback_return_type(
                                    "sort",
                                    key_arg,
                                    &element_ty,
                                    locals,
                                )?;
                                self.require_orderable(
                                    "sorted",
                                    "key type",
                                    &key_ty,
                                    key_arg.span,
                                )?;
                                self.apply_builtin_function_argument_passing(
                                    builtin, 1, key_arg, locals,
                                )?;
                            } else {
                                self.require_orderable(
                                    "sorted",
                                    "element type",
                                    &element_ty,
                                    values_arg.span,
                                )?;
                            }
                            if let Some(reverse_arg) = ordered_args[2] {
                                let actual = self.type_of_expr_hint(
                                    &reverse_arg.value,
                                    locals,
                                    Some(&Type::named("bool")),
                                )?;
                                if actual != Type::named("bool") {
                                    return Err(Diagnostic::coded_at(
                                        "AU2002",
                                        reverse_arg.span,
                                        format!(
                                            "`sorted` expects `bool` for `reverse`, found `{actual}`"
                                        ),
                                    ));
                                }
                            }
                        }
                        Ok(Type::Named("list".to_string(), vec![element_ty]))
                    }
                    BuiltinFunction::SliceStep => {
                        let values_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: a stepped slice should bind its object",
                        )?;
                        if matches!(values_arg.value.kind, ExprKind::BuiltinOmitted) {
                            // A slice component outside an index: the
                            // parser writes one only between brackets.
                            return Err(Diagnostic::coded_at(
                                "AU2003",
                                span,
                                "a slice among the components of an index is available only for `Array[T]`",
                            ));
                        }
                        let object_ty =
                            span_as_list_type(self.type_of_expr(&values_arg.value, locals)?);
                        let element_ty = vec_element_type(&object_ty).cloned();
                        if element_ty.is_none()
                            && object_ty != Type::named("str")
                            && array_element_type(&object_ty).is_none()
                        {
                            return Err(Diagnostic::coded_at(
                                "AU2003",
                                values_arg.span,
                                format!(
                                    "stepped slicing is available only for `Array[T]`, `list[T]`, `Span[T]`, and `str`, found `{object_ty}`"
                                ),
                            )
                            .with_help(
                                "drop the step, or convert the value to an Array, list, or str before slicing",
                            ));
                        }
                        self.apply_builtin_function_argument_passing(
                            builtin, 0, values_arg, locals,
                        )?;
                        for argument in ordered_args.iter().skip(1).flatten() {
                            if matches!(argument.value.kind, ExprKind::BuiltinOmitted) {
                                continue;
                            }
                            self.check_index_domain_type(
                                &argument.value,
                                argument.value.span,
                                "slice endpoints and steps",
                                locals,
                            )?;
                        }
                        if let Some(element_ty) = element_ty {
                            self.reject_rng_duplication("list slice", &element_ty, span)?;
                        }
                        Ok(object_ty)
                    }
                    BuiltinFunction::Print | BuiltinFunction::Eprint => {
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `print` should bind exactly one argument",
                        )?;
                        let value_ty = self.type_of_expr(&value_arg.value, locals)?;
                        reject_rendered_span(&value_ty, value_arg.value.span)?;
                        Ok(Type::Unit)
                    }
                    BuiltinFunction::Range => {
                        for (index, argument) in ordered_args.into_iter().enumerate() {
                            let Some(argument) = argument else {
                                continue;
                            };
                            self.check_index_domain_type(
                                &argument.value,
                                argument.span,
                                "`range` arguments",
                                locals,
                            )?;
                            self.apply_builtin_function_argument_passing(
                                builtin, index, argument, locals,
                            )?;
                        }
                        Ok(Type::named("Range"))
                    }
                    BuiltinFunction::Cancelled => Ok(Type::named("bool")),
                    BuiltinFunction::YieldNow => Ok(Type::Unit),
                    BuiltinFunction::Sleep => {
                        let duration_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `sleep` should bind exactly one argument",
                        )?;
                        let duration_ty = self.type_of_expr(&duration_arg.value, locals)?;
                        if duration_ty != Type::named("Duration") {
                            return Err(Diagnostic::at(
                                duration_arg.span,
                                format!(
                                    "`sleep(...)` expects a `Duration`, found `{}`",
                                    duration_ty
                                ),
                            ));
                        }
                        Ok(Type::Unit)
                    }
                    BuiltinFunction::Select => {
                        let mut queue_payload: Option<Type> = None;
                        let mut task_result: Option<Type> = None;
                        let mut nonrepeatable_tasks = Vec::new();

                        for (index, argument) in args.iter().enumerate() {
                            let source_ty = self.type_of_expr(&argument.value, locals)?;
                            match &source_ty {
                                Type::Named(name, source_args)
                                    if name == "Queue" && source_args.len() == 1 =>
                                {
                                    if let Some(expected) = queue_payload.as_ref() {
                                        if expected != &source_args[0] {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                argument.span,
                                                format!(
                                                    "all Queue sources in one `select` call must have the same payload type `{expected}`, found `Queue[{}]` at source {index}",
                                                    source_args[0]
                                                ),
                                            )
                                            .with_help(
                                                "wrap heterogeneous queue payloads in one explicit enum before selecting",
                                            ));
                                        }
                                    } else {
                                        queue_payload = Some(source_args[0].clone());
                                    }
                                }
                                Type::Named(name, source_args)
                                    if name == "Task" && source_args.len() == 1 =>
                                {
                                    if let Some(expected) = task_result.as_ref() {
                                        if expected != &source_args[0] {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                argument.span,
                                                format!(
                                                    "all Task sources in one `select` call must have the same result type `{expected}`, found `Task[{}]` at source {index}",
                                                    source_args[0]
                                                ),
                                            )
                                            .with_help(
                                                "wrap heterogeneous task results in one explicit enum before selecting",
                                            ));
                                        }
                                    } else {
                                        task_result = Some(source_args[0].clone());
                                    }
                                    self.reject_rng_duplication(
                                        "select",
                                        &source_args[0],
                                        argument.span,
                                    )?;
                                    if !self.is_copy_type(&source_ty) {
                                        nonrepeatable_tasks.push((
                                            argument,
                                            source_args[0].clone(),
                                            self.borrow_call_place(&argument.value),
                                        ));
                                    }
                                }
                                Type::Named(name, source_args)
                                    if name == "Duration" && source_args.is_empty() => {}
                                _ => {
                                    return Err(Diagnostic::coded_at(
                                        "AU2002",
                                        argument.span,
                                        format!(
                                            "`select` sources must be `Queue[Q]`, `Task[T]`, or `Duration`; found `{source_ty}` at source {index}"
                                        ),
                                    )
                                    .with_help(
                                        "pass one or more queue handles, task handles, or relative Duration values as positional sources",
                                    ));
                                }
                            }
                        }

                        for current in 0..nonrepeatable_tasks.len() {
                            let Some(current_place) = nonrepeatable_tasks[current].2.as_ref()
                            else {
                                continue;
                            };
                            if nonrepeatable_tasks[..current]
                                .iter()
                                .filter_map(|(_, _, place)| place.as_ref())
                                .any(|prior_place| prior_place == current_place)
                            {
                                return Err(Diagnostic::coded_at(
                                    "AU3009",
                                    nonrepeatable_tasks[current].0.span,
                                    format!(
                                        "one `select` call cannot use the same non-repeatable Task source `{}` more than once",
                                        self.render_place_expr(
                                            &nonrepeatable_tasks[current].0.value
                                        )
                                    ),
                                )
                                .with_help(
                                    "`select` consumes every non-repeatable Task source at call entry and abandons losing observation rights; pass each unique handle once",
                                ));
                            }
                        }

                        for (argument, result_ty, _) in nonrepeatable_tasks {
                            if let Err(mut diagnostic) = self.consume_task_observation_right(
                                &argument.value,
                                &result_ty,
                                "select",
                                locals,
                            ) {
                                if diagnostic.code == "AU3002" {
                                    diagnostic.message = format!(
                                        "`select` consumes every non-repeatable Task source at call entry, but `{}` is available only through shared access",
                                        self.render_place_expr(&argument.value)
                                    );
                                    diagnostic.help = vec![
                                        "pass the Task through owned access; losing observation rights are deliberately abandoned and cannot be cloned"
                                            .to_string(),
                                    ];
                                }
                                return Err(diagnostic);
                            }
                        }

                        Ok(Type::Named(
                            "SelectOutcome".to_string(),
                            vec![
                                queue_payload.unwrap_or(Type::Unit),
                                task_result.unwrap_or(Type::Unit),
                            ],
                        ))
                    }
                    BuiltinFunction::WaitAny | BuiltinFunction::WaitAll => {
                        let tasks_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            format!(
                                "internal error: `{}` should bind the `tasks` argument",
                                builtin.name()
                            ),
                        )?;
                        let tasks_ty = self.type_of_expr(&tasks_arg.value, locals)?;
                        let Type::Named(ref container_name, ref container_args) = tasks_ty else {
                            return Err(Diagnostic::at(
                                tasks_arg.span,
                                format!(
                                    "`{}` expects `list[Task[T]]`, found `{}`",
                                    builtin.name(),
                                    tasks_ty
                                ),
                            ));
                        };
                        if container_name != "list" || container_args.len() != 1 {
                            return Err(Diagnostic::at(
                                tasks_arg.span,
                                format!(
                                    "`{}` expects `list[Task[T]]`, found `{}`",
                                    builtin.name(),
                                    tasks_ty
                                ),
                            ));
                        }
                        let Type::Named(task_name, task_args) = &container_args[0] else {
                            return Err(Diagnostic::at(
                                tasks_arg.span,
                                format!(
                                    "`{}` expects `list[Task[T]]`, found `{}`",
                                    builtin.name(),
                                    tasks_ty
                                ),
                            ));
                        };
                        if task_name != "Task" || task_args.len() != 1 {
                            return Err(Diagnostic::at(
                                tasks_arg.span,
                                format!(
                                    "`{}` expects `list[Task[T]]`, found `{}`",
                                    builtin.name(),
                                    tasks_ty
                                ),
                            ));
                        }
                        self.reject_rng_duplication(builtin.name(), &task_args[0], span)?;
                        let task_handle_ty =
                            Type::Named("Task".to_string(), vec![task_args[0].clone()]);
                        if !self.is_copy_type(&task_handle_ty) {
                            self.reject_conditional_value_argument_overlap(
                                &tasks_arg.value,
                                &tasks_ty,
                                &format!("`{}` tasks argument", builtin.name()),
                                args,
                                Some(tasks_arg),
                                locals,
                            )?;
                        }
                        if let Some(timeout_arg) = ordered_args[1] {
                            let actual = self.type_of_expr_hint(
                                &timeout_arg.value,
                                locals,
                                Some(&Type::named("Duration")),
                            )?;
                            if actual != Type::named("Duration") {
                                return Err(Diagnostic::at(
                                    timeout_arg.span,
                                    format!(
                                        "`{}(timeout=...)` expects `Duration`, found `{}`",
                                        builtin.name(),
                                        actual
                                    ),
                                ));
                            }
                        }
                        self.consume_task_collection_observation_right(
                            &tasks_arg.value,
                            &task_args[0],
                            builtin.name(),
                            locals,
                        )?;
                        Ok(Type::Named(
                            match builtin {
                                BuiltinFunction::WaitAny => "WaitAny".to_string(),
                                BuiltinFunction::WaitAll => "WaitAll".to_string(),
                                _ => unreachable!(),
                            },
                            vec![task_args[0].clone()],
                        ))
                    }
                    BuiltinFunction::Len => {
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `len` should bind exactly one argument",
                        )?;
                        let value_ty =
                            span_as_list_type(self.type_of_expr(&value_arg.value, locals)?);
                        let Type::Named(receiver_name, _) = &value_ty else {
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                value_arg.span,
                                format!("`len(...)` expects a value with a `len()` member, found `{value_ty}`"),
                            ));
                        };
                        if value_ty.as_fixed_array().is_none()
                            && BuiltinMember::resolve(receiver_name, "len").is_none()
                        {
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                value_arg.span,
                                format!("`len(...)` expects a value with a `len()` member, found `{value_ty}`"),
                            )
                            .with_help(
                                "`len` delegates to the value's own `len()`; `str`, `list[T]`, `dict[K, V]`, and `set[T]` provide it",
                            ));
                        }
                        Ok(Type::named("int64"))
                    }
                    BuiltinFunction::Str => {
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `str` should bind exactly one argument",
                        )?;
                        let value_ty = self.type_of_expr(&value_arg.value, locals)?;
                        reject_rendered_span(&value_ty, value_arg.value.span)?;
                        Ok(Type::named("str"))
                    }
                    BuiltinFunction::Abs => {
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `abs` should bind exactly one argument",
                        )?;
                        let value_ty = self.type_of_expr(&value_arg.value, locals)?;
                        if !is_numeric_type(&value_ty) {
                            return Err(Diagnostic::at(
                                value_arg.span,
                                format!(
                                    "`abs(...)` expects an integer or float value, found `{}`",
                                    value_ty
                                ),
                            ));
                        }
                        Ok(value_ty)
                    }
                    BuiltinFunction::Min | BuiltinFunction::Max => {
                        let left_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            format!(
                                "internal error: `{}` should bind a left argument",
                                builtin.name()
                            ),
                        )?;
                        let left_ty = self.type_of_expr(&left_arg.value, locals)?;
                        if !is_numeric_type(&left_ty) && left_ty != Type::named("str") {
                            return Err(Diagnostic::at(
                                left_arg.span,
                                format!(
                                    "`{}` expects numeric or `str` arguments, found `{}`",
                                    builtin.name(),
                                    left_ty
                                ),
                            ));
                        }
                        self.apply_builtin_function_argument_passing(builtin, 0, left_arg, locals)?;
                        required_ordered_arg(
                            &ordered_args,
                            1,
                            span,
                            format!(
                                "internal error: `{}` should bind a right argument",
                                builtin.name()
                            ),
                        )?;
                        for (index, right_arg) in ordered_args.iter().enumerate().skip(1) {
                            let Some(right_arg) = right_arg else {
                                continue;
                            };
                            let right_ty =
                                self.type_of_expr_hint(&right_arg.value, locals, Some(&left_ty))?;
                            if right_ty != left_ty {
                                return Err(Diagnostic::at(
                                    right_arg.span,
                                    format!(
                                        "`{}` arguments must match, found `{}` and `{}`",
                                        builtin.name(),
                                        left_ty,
                                        right_ty
                                    ),
                                ));
                            }
                            // Every argument after `left` passes like `right`.
                            self.apply_builtin_function_argument_passing(
                                builtin,
                                index.min(1),
                                right_arg,
                                locals,
                            )?;
                        }
                        Ok(left_ty)
                    }
                    BuiltinFunction::Sqrt => {
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `sqrt` should bind exactly one argument",
                        )?;
                        let value_ty = self.type_of_expr(&value_arg.value, locals)?;
                        if !matches!(
                            value_ty,
                            Type::Named(ref name, ref args)
                                if args.is_empty()
                                    && matches!(name.as_str(), "float32" | "float64")
                        ) {
                            return Err(Diagnostic::at(
                                value_arg.span,
                                format!(
                                    "`sqrt(...)` expects `float32` or `float64`, found `{}`",
                                    value_ty
                                ),
                            ));
                        }
                        Ok(value_ty)
                    }
                    BuiltinFunction::Round => {
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `round` should bind exactly one argument",
                        )?;
                        let value_ty = self.type_of_expr(&value_arg.value, locals)?;
                        if is_integer_type(&value_ty) {
                            Ok(value_ty)
                        } else if matches!(
                            value_ty,
                            Type::Named(ref name, ref args)
                                if args.is_empty()
                                    && matches!(name.as_str(), "float32" | "float64")
                        ) {
                            Ok(Type::named("int64"))
                        } else {
                            Err(Diagnostic::coded_at(
                                "AU2003",
                                value_arg.span,
                                format!(
                                    "`round(...)` expects an integer, `float32`, or `float64`, found `{value_ty}`"
                                ),
                            ))
                        }
                    }
                    BuiltinFunction::Divmod => {
                        let left_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `divmod` should bind a left argument",
                        )?;
                        let left_ty = self.type_of_expr(&left_arg.value, locals)?;
                        if !is_numeric_type(&left_ty) {
                            return Err(Diagnostic::coded_at(
                                "AU2003",
                                left_arg.span,
                                format!(
                                    "`divmod(...)` expects numeric arguments, found `{left_ty}`"
                                ),
                            ));
                        }
                        let right_arg = required_ordered_arg(
                            &ordered_args,
                            1,
                            span,
                            "internal error: `divmod` should bind a right argument",
                        )?;
                        let right_ty =
                            self.type_of_expr_hint(&right_arg.value, locals, Some(&left_ty))?;
                        if right_ty != left_ty {
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                right_arg.span,
                                format!(
                                    "`divmod(...)` arguments must have one exact type, found `{left_ty}` and `{right_ty}`"
                                ),
                            ));
                        }
                        Ok(Type::Tuple(vec![left_ty.clone(), left_ty]))
                    }
                    BuiltinFunction::ParseInt32 => {
                        let text_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `parse_int32` should bind exactly one argument",
                        )?;
                        let text_ty = self.type_of_expr_hint(
                            &text_arg.value,
                            locals,
                            Some(&Type::named("str")),
                        )?;
                        if text_ty != Type::named("str") {
                            return Err(Diagnostic::at(
                                text_arg.span,
                                format!("`parse_int32(...)` expects `str`, found `{}`", text_ty),
                            ));
                        }
                        Ok(Type::Named(
                            "Result".to_string(),
                            vec![Type::named("int32"), Type::named("str")],
                        ))
                    }
                    BuiltinFunction::ParseInt64 => {
                        let text_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `parse_int64` should bind exactly one argument",
                        )?;
                        let text_ty = self.type_of_expr_hint(
                            &text_arg.value,
                            locals,
                            Some(&Type::named("str")),
                        )?;
                        if text_ty != Type::named("str") {
                            return Err(Diagnostic::at(
                                text_arg.span,
                                format!("`parse_int64(...)` expects `str`, found `{}`", text_ty),
                            ));
                        }
                        Ok(Type::Named(
                            "Result".to_string(),
                            vec![Type::named("int64"), Type::named("str")],
                        ))
                    }
                    BuiltinFunction::ParseFloat64 => {
                        let text_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            "internal error: `parse_float64` should bind exactly one argument",
                        )?;
                        let text_ty = self.type_of_expr_hint(
                            &text_arg.value,
                            locals,
                            Some(&Type::named("str")),
                        )?;
                        if text_ty != Type::named("str") {
                            return Err(Diagnostic::at(
                                text_arg.span,
                                format!("`parse_float64(...)` expects `str`, found `{}`", text_ty),
                            ));
                        }
                        Ok(Type::Named(
                            "Result".to_string(),
                            vec![Type::named("float64"), Type::named("str")],
                        ))
                    }
                    BuiltinFunction::Ord | BuiltinFunction::Chr => {
                        let (expected, result) = if builtin == BuiltinFunction::Ord {
                            (Type::named("str"), Type::named("int64"))
                        } else {
                            (Type::named("int64"), Type::named("str"))
                        };
                        let value_arg = required_ordered_arg(
                            &ordered_args,
                            0,
                            span,
                            format!(
                                "internal error: `{}` should bind exactly one argument",
                                builtin.name()
                            ),
                        )?;
                        let value_ty =
                            self.type_of_expr_hint(&value_arg.value, locals, Some(&expected))?;
                        if value_ty != expected {
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                value_arg.span,
                                format!(
                                    "`{}(...)` expects `{expected}`, found `{value_ty}`",
                                    builtin.name()
                                ),
                            ));
                        }
                        Ok(result)
                    }
                }
            }
            ExprKind::Name(name)
                if !locals.contains_key(name) && self.resolve_function_info(name).is_some() =>
            {
                let Some(function) = self.resolve_function_info(name) else {
                    unreachable!("function lookup is stable during call checking");
                };
                let seed_substitutions = if let Some(type_args) = explicit_type_args {
                    self.explicit_type_substitutions(
                        &function.decl.type_params,
                        type_args,
                        span,
                        &format!("function `{}`", name),
                    )?
                } else {
                    HashMap::new()
                };
                self.type_check_recorded_function_call(
                    function,
                    &format!("function `{}`", name),
                    args,
                    span,
                    locals,
                    expected,
                    seed_substitutions,
                )
            }
            ExprKind::Name(name) if self.resolve_class_info(name).is_some() => {
                let class = self
                    .resolve_class_info(name)
                    .expect("class constructor guard should retain the resolved class");
                let class_type_name = self.canonical_class_name(name, class);
                if let Some(constructor) = class.builtin_constructor() {
                    return self.type_check_builtin_class_constructor(
                        constructor,
                        args,
                        span,
                        locals,
                        explicit_type_args.is_some(),
                        Type::named(constructor.qualified_name()),
                    );
                }
                self.type_check_user_class_constructor(
                    class,
                    name,
                    name,
                    class_type_name,
                    explicit_type_args,
                    args,
                    span,
                    locals,
                    expected,
                )
            }
            ExprKind::Name(name) if self.is_builtin_enum_variant_name(name) => {
                let Some(expected_ty) = expected else {
                    return Err(Diagnostic::at(
                        span,
                        "bare enum variants require an expected enum type or a qualified form such as `Result.Ok(...)`",
                    ));
                };
                let Type::Named(enum_name, _) = expected_ty else {
                    return Err(Diagnostic::at(
                        span,
                        "bare enum variants require an expected enum type or a qualified form such as `Result.Ok(...)`",
                    ));
                };
                if self
                    .builtin_enum_variant_payload(expected_ty, enum_name, name)
                    .is_none()
                {
                    return Err(Diagnostic::at(
                        span,
                        "bare enum variants require an expected enum type or a qualified form such as `Result.Ok(...)`",
                    ));
                }
                self.type_check_builtin_enum_variant_constructor(
                    enum_name,
                    name,
                    expected_ty,
                    args,
                    span,
                    locals,
                )
            }
            ExprKind::Member { object, field } => {
                if let Some(type_param) = self
                    .names_type_param(object, locals)
                    .or_else(|| self.associated_delegate_param(object, field, locals))
                {
                    return self.type_of_type_param_associated_call(
                        &type_param,
                        field,
                        explicit_type_args,
                        args,
                        span,
                        locals,
                        expected,
                    );
                }
                let (base_object, object_type_args) = self.peel_specialization(object);
                if let ExprKind::Name(type_name) = &base_object.kind {
                    if matches!(type_name.as_str(), "list" | "dict" | "set")
                        && !locals.contains_key(type_name)
                    {
                        if let Some(type_args) = object_type_args {
                            let explicit_args = self.lower_explicit_type_args(type_args)?;
                            let expected_arity = if type_name == "dict" { 2 } else { 1 };
                            if explicit_args.len() != expected_arity {
                                return Err(Diagnostic::coded_at(
                                    "AU2002",
                                    object.span,
                                    format!(
                                        "`{type_name}` expects exactly {expected_arity} type argument{}, found {}",
                                        if expected_arity == 1 { "" } else { "s" },
                                        explicit_args.len()
                                    ),
                                ));
                            }
                            let constructor =
                                BuiltinAssociatedFunction::resolve(type_name, field).ok_or_else(
                                    || {
                                        Diagnostic::coded_at(
                                            "AU2001",
                                            span,
                                            format!(
                                                "type `{type_name}` has no associated function `{field}`"
                                            ),
                                        )
                                    },
                                )?;
                            let ordered_args = constructor.bind_args(args, span)?;
                            let minimum = ordered_args[0]
                                .expect("with_capacity binding should retain its required minimum");
                            let actual = self.type_of_expr_hint(
                                &minimum.value,
                                locals,
                                Some(&Type::named("int64")),
                            )?;
                            if actual != Type::named("int64") {
                                return Err(Diagnostic::coded_at(
                                    "AU2002",
                                    minimum.span,
                                    format!(
                                        "`{type_name}.with_capacity` expects `int64`, found `{actual}`"
                                    ),
                                ));
                            }
                            return Ok(Type::Named(type_name.clone(), explicit_args));
                        }
                    }
                    if type_name == "Array" && !locals.contains_key(type_name) {
                        if let Some(type_args) = object_type_args {
                            let explicit_args = self.lower_explicit_type_args(type_args)?;
                            if explicit_args.len() != 1 {
                                return Err(Diagnostic::coded_at(
                                    "AU2002",
                                    object.span,
                                    format!(
                                        "`Array` expects exactly one type argument, found {}",
                                        explicit_args.len()
                                    ),
                                ));
                            }
                            let dtype = explicit_args[0].clone();
                            if !is_array_dtype(&dtype) {
                                return Err(Diagnostic::coded_at(
                                "AU2002",
                                object.span,
                                format!(
                                    "Array dtype must be one of `int32`, `int64`, `float32`, `float64`, or `bool`, found `{dtype}`"
                                ),
                            ));
                            }
                            let constructor = BuiltinAssociatedFunction::resolve("Array", field)
                                .ok_or_else(|| {
                                    Diagnostic::coded_at(
                                        "AU2001",
                                        span,
                                        format!(
                                            "type `Array` has no associated function `{field}`"
                                        ),
                                    )
                                })?;
                            if explicit_type_args.is_some() {
                                return Err(Diagnostic::coded_at(
                                    "AU2005",
                                    span,
                                    format!(
                                        "`Array.{field}` does not take explicit type arguments"
                                    ),
                                ));
                            }
                            let ordered_args = constructor.bind_args(args, span)?;
                            self.reject_builtin_associated_argument_sibling_overlap(
                                constructor,
                                args,
                                &ordered_args,
                                locals,
                            )?;
                            let shape_ty =
                                Type::Named("list".to_string(), vec![Type::named("int64")]);
                            let array_ty = Type::Named("Array".to_string(), vec![dtype.clone()]);
                            match constructor {
                                BuiltinAssociatedFunction::ArrayZeros => {
                                    let shape = ordered_args[0].expect(
                                        "Array.zeros binding should retain its shape argument",
                                    );
                                    let actual = self.type_of_expr_hint(
                                        &shape.value,
                                        locals,
                                        Some(&shape_ty),
                                    )?;
                                    if actual != shape_ty {
                                        return Err(Diagnostic::coded_at(
                                        "AU2002",
                                        shape.span,
                                        format!(
                                            "`Array.zeros` expects `list[int64]` for `shape`, found `{actual}`"
                                        ),
                                    ));
                                    }
                                }
                                BuiltinAssociatedFunction::ArrayFull => {
                                    for (index, expected_ty, label) in
                                        [(0, &shape_ty, "shape"), (1, &dtype, "value")]
                                    {
                                        let argument = ordered_args[index].expect(
                                            "Array.full binding should retain every argument",
                                        );
                                        let actual = self.type_of_expr_hint(
                                            &argument.value,
                                            locals,
                                            Some(expected_ty),
                                        )?;
                                        if actual != *expected_ty {
                                            return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            argument.span,
                                            format!(
                                                "`Array.full` expects `{expected_ty}` for `{label}`, found `{actual}`"
                                            ),
                                        ));
                                        }
                                    }
                                }
                                BuiltinAssociatedFunction::ArrayFromVec => {
                                    let values_ty =
                                        Type::Named("list".to_string(), vec![dtype.clone()]);
                                    for (index, expected_ty, label) in
                                        [(0, &values_ty, "values"), (1, &shape_ty, "shape")]
                                    {
                                        let argument = ordered_args[index].expect(
                                            "Array.from_list binding should retain every argument",
                                        );
                                        let actual = self.type_of_expr_hint(
                                            &argument.value,
                                            locals,
                                            Some(expected_ty),
                                        )?;
                                        if actual != *expected_ty {
                                            return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            argument.span,
                                            format!(
                                                "`Array.from_list` expects `{expected_ty}` for `{label}`, found `{actual}`"
                                            ),
                                        ));
                                        }
                                    }
                                }
                                BuiltinAssociatedFunction::DurationMilliseconds
                                | BuiltinAssociatedFunction::DurationSeconds
                                | BuiltinAssociatedFunction::DurationMinutes
                                | BuiltinAssociatedFunction::StringFromBytes
                                | BuiltinAssociatedFunction::ListWithCapacity
                                | BuiltinAssociatedFunction::DictWithCapacity
                                | BuiltinAssociatedFunction::SetWithCapacity => unreachable!(
                                    "Array associated lookup returned a non-Array constructor"
                                ),
                            }
                            return Ok(array_ty);
                        }
                    }
                }
                if let Some((module_path, item_name)) = self.qualified_module_item(object) {
                    if let Some(namespace) = self.module_namespace(&module_path) {
                        if let Some(class_info) = namespace.classes.get(&item_name) {
                            if let Some(method) = class_info.methods.get(field) {
                                if method.decl.receiver.is_none() {
                                    let seed_substitutions =
                                        if let Some(type_args) = object_type_args {
                                            self.explicit_type_substitutions(
                                                &class_info.decl.type_params,
                                                type_args,
                                                object.span,
                                                &format!("class `{}`", item_name),
                                            )?
                                        } else {
                                            HashMap::new()
                                        };
                                    return self.type_check_callable_args(
                                        &format!("method `{}`", field),
                                        &method.decl.type_params,
                                        &method.decl.params,
                                        &method.signature.param_passings,
                                        &method.signature.params,
                                        &method.signature.return_type,
                                        &method.type_param_bounds,
                                        &method.signature.rng_clone_safe_type_params,
                                        &method.signature.array_equality_safe_type_params,
                                        args,
                                        span,
                                        locals,
                                        expected,
                                        seed_substitutions,
                                    );
                                }
                            }
                        }
                        if let Some(enum_info) = namespace.enums.get(&item_name) {
                            let enum_type_name =
                                self.module_enum_type_name(&module_path, enum_info);
                            return self.type_check_user_enum_variant_constructor(
                                enum_info,
                                &item_name,
                                enum_type_name,
                                field,
                                object_type_args,
                                args,
                                span,
                                locals,
                                expected,
                            );
                        }
                    }
                }
                if let ExprKind::Name(class_name) = &base_object.kind {
                    if let Some(class_info) = self.resolve_class_info(class_name) {
                        if let Some(method) = class_info.methods.get(field) {
                            if method.decl.receiver.is_some() {
                                return Err(Diagnostic::at(
                                    span,
                                    format!(
                                        "method `{}` on class `{}` requires an instance receiver",
                                        field, class_name
                                    ),
                                ));
                            }
                            let seed_substitutions = if let Some(type_args) = object_type_args {
                                self.explicit_type_substitutions(
                                    &class_info.decl.type_params,
                                    type_args,
                                    object.span,
                                    &format!("class `{}`", class_name),
                                )?
                            } else {
                                HashMap::new()
                            };
                            return self.type_check_callable_args(
                                &format!("method `{}`", field),
                                &method.decl.type_params,
                                &method.decl.params,
                                &method.signature.param_passings,
                                &method.signature.params,
                                &method.signature.return_type,
                                &method.type_param_bounds,
                                &method.signature.rng_clone_safe_type_params,
                                &method.signature.array_equality_safe_type_params,
                                args,
                                span,
                                locals,
                                expected,
                                seed_substitutions,
                            );
                        }
                    }
                }

                if let ExprKind::Name(enum_name) = &base_object.kind {
                    if let Some(type_args) = object_type_args {
                        let explicit_args = self.lower_explicit_type_args(type_args)?;
                        if let Ok(explicit_ty) =
                            self.explicit_builtin_type(enum_name, &explicit_args, span)
                        {
                            return self.type_check_builtin_enum_variant_constructor(
                                enum_name,
                                field,
                                &explicit_ty,
                                args,
                                span,
                                locals,
                            );
                        }
                    }
                    if let Some(expected_ty) = expected {
                        if let Some(variant_payloads) =
                            self.builtin_enum_variant_payload(expected_ty, enum_name, field)
                        {
                            if variant_payloads.is_empty() {
                                return Err(Diagnostic::at(
                                    span,
                                    format!(
                                        "variant `{}` of enum `{}` does not take a payload",
                                        field, enum_name
                                    ),
                                ));
                            }
                            if args.len() != variant_payloads.len() {
                                return Err(Diagnostic::at(
                                    span,
                                    format!(
                                        "variant `{}` of enum `{}` expects {} payload argument{}, found {}",
                                        field,
                                        enum_name,
                                        variant_payloads.len(),
                                        if variant_payloads.len() == 1 { "" } else { "s" },
                                        args.len()
                                    ),
                                ));
                            }
                            for (payload_ty, argument) in variant_payloads.iter().zip(args) {
                                self.reject_owned_view_value(
                                    &argument.value,
                                    locals,
                                    "an enum payload",
                                )?;
                                let actual = self.type_of_expr_hint(
                                    &argument.value,
                                    locals,
                                    Some(payload_ty),
                                )?;
                                if actual != *payload_ty {
                                    return Err(Diagnostic::at(
                                        argument.span,
                                        format!(
                                            "variant `{}` of enum `{}` expects `{}`, found `{}`",
                                            field, enum_name, payload_ty, actual
                                        ),
                                    ));
                                }
                                if type_contains_loan_closure(&actual) {
                                    return Err(Diagnostic::coded_at(
                                        "AU3010",
                                        argument.value.span,
                                        "a closure containing a live view cannot be stored in an enum payload",
                                    ));
                                }
                                self.consume_value_expr(&argument.value, locals)?;
                            }
                            return Ok(expected_ty.clone());
                        }
                    }
                    if let Some(enum_info) = self.resolve_enum_info(enum_name) {
                        let enum_type_name = self.canonical_enum_info_name(enum_name, enum_info);
                        return self.type_check_user_enum_variant_constructor(
                            enum_info,
                            enum_name,
                            enum_type_name,
                            field,
                            object_type_args,
                            args,
                            span,
                            locals,
                            expected,
                        );
                    }
                }

                // A mutating list or dictionary method on a local collection
                // is checked as a collection operation by
                // `require_mutable_receiver` (ADR-0061 A3), not as a read of
                // the whole collection, so a disjoint `set` works beside a
                // live mutable element view and a structural call reports
                // `AU3011`.
                let collection_mutation =
                    self.is_collection_mutation_receiver(object, field, locals);
                let receiver_ty = if collection_mutation {
                    self.type_of_member_object_expr(object, locals)?
                } else {
                    self.type_of_expr(object, locals)?
                };
                if let Some(element) = receiver_ty.as_raw_pointer() {
                    self.type_names.uses_raw_pointer.set(true);
                    return self.check_raw_pointer_call(element, field, args, span, locals);
                }
                let receiver_ty = match types::span_element_type(&receiver_ty).cloned() {
                    Some(element) => {
                        if let Some(result) = self
                            .type_of_span_only_member(object, field, &element, args, span, locals)?
                        {
                            return Ok(result);
                        }
                        Type::Named("list".to_string(), vec![element])
                    }
                    None => receiver_ty,
                };
                if matches!(receiver_ty, Type::Union(_)) {
                    if let Some(path) = self.member_access_path(object) {
                        self.reject_stale_narrowing(&path, span, locals)?;
                    }
                }
                if let Type::Named(receiver_name, receiver_args) = &receiver_ty {
                    if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                        if explicit_type_args.is_some() && builtin_member != BuiltinMember::ArrayMap
                        {
                            return Err(Diagnostic::coded_at(
                                "AU2005",
                                span,
                                format!(
                                    "builtin method `{}.{field}` does not take explicit type arguments",
                                    receiver_name
                                ),
                            ));
                        }
                        self.reject_builtin_member_argument_sibling_overlap(
                            builtin_member,
                            args,
                            locals,
                            span,
                        )?;
                        self.reject_builtin_receiver_argument_overlap(
                            builtin_member,
                            object,
                            &receiver_ty,
                            args,
                            locals,
                        )?;
                        // ADR-0061 H1: every mutating file, process, and
                        // network resource method needs a mutable receiver
                        // place, the same table MIR validation enforces.
                        if is_builtin_io_resource_type(receiver_name, receiver_args)
                            && builtin_member.receiver_passing() == ReceiverKind::BorrowMut
                        {
                            self.require_mutable_receiver(object, field, span, locals)?;
                        }
                    }
                }
                if receiver_ty == Type::named("Duration") {
                    if let Some(
                        builtin_member @ (BuiltinMember::DurationToMilliseconds
                        | BuiltinMember::DurationToSeconds),
                    ) = BuiltinMember::resolve("Duration", field)
                    {
                        builtin_member.bind_args(args, span)?;
                        return Ok(Type::named("float64"));
                    }
                }
                if let Type::Module(module_path) = &receiver_ty {
                    let namespace = match &grouped_expr(object).kind {
                        ExprKind::Name(binding) if binding.contains('#') => self
                            .imported_modules
                            .get(binding)
                            .map(|namespace| &**namespace)
                            .or_else(|| self.module_namespace(module_path)),
                        _ => self.module_namespace(module_path),
                    }
                    .ok_or_else(|| {
                        Diagnostic::at(span, format!("unknown module namespace `{}`", module_path))
                    })?;
                    if namespace.path == "mem" && field == "address_of" {
                        return self.check_raw_address(args, span, locals);
                    }
                    if namespace.path == recover::MODULE && field == recover::RECOVER {
                        if explicit_type_args.is_some() {
                            return Err(Diagnostic::coded_at(
                                "AU2004",
                                span,
                                "`control.recover` takes no type arguments; its result type comes from the function it runs",
                            ));
                        }
                        // The call is two calls the checker already knows
                        // (see `sema::recover`).
                        let desugared = recover::desugar_recover_call(object, args, span);
                        return self.type_of_expr_hint(&desugared, locals, expected);
                    }
                    if namespace.path == recover::MODULE && field == recover::RECOVER_RAW {
                        if args.is_empty() {
                            return Err(Diagnostic::coded_at(
                                "AU2004",
                                span,
                                "`control.recover` expects a function followed by its arguments",
                            ));
                        }
                        if args[0].name.is_some() {
                            return Err(Diagnostic::coded_at(
                                "AU2004",
                                args[0].span,
                                "`control.recover` takes the function it runs as its first positional argument",
                            ));
                        }
                        let child_return = self.type_check_task_target(args, 0, span, locals)?;
                        return Ok(recover::raw_result_type(child_return));
                    }
                    if let Some(function) = namespace.functions.get(field) {
                        crate::machine_attributes::check_callable(function, span)?;
                        atomic_order::check(function, args, span)?;
                        let closure_argument_policy =
                            if namespace.path == "control" && field == "retry" {
                                ClosureArgumentPolicy::RepeatableParameter("worker")
                            } else {
                                ClosureArgumentPolicy::Reject
                            };
                        let seed_substitutions = if let Some(type_args) = explicit_type_args {
                            self.explicit_type_substitutions(
                                &function.decl.type_params,
                                type_args,
                                span,
                                &format!("function `{}`", function.decl.name),
                            )?
                        } else {
                            HashMap::new()
                        };
                        return self
                            .type_check_callable_args_detailed(
                                &format!("function `{}`", function.decl.name),
                                &function.decl.type_params,
                                &function.decl.params,
                                &function.signature.param_passings,
                                &function.signature.params,
                                &function.signature.return_type,
                                &function.type_param_bounds,
                                &function.signature.rng_clone_safe_type_params,
                                &function.signature.array_equality_safe_type_params,
                                args,
                                span,
                                locals,
                                expected,
                                seed_substitutions,
                                closure_argument_policy,
                            )
                            .map(|checked| {
                                self.record_generic_function_use(
                                    function,
                                    checked.type_args,
                                    span,
                                    GenericUse::Call,
                                );
                                checked.return_type
                            });
                    }
                    if let Some(class) = namespace.classes.get(field) {
                        if let Some(constructor) = class.builtin_constructor() {
                            return self.type_check_builtin_class_constructor(
                                constructor,
                                args,
                                span,
                                locals,
                                explicit_type_args.is_some(),
                                Type::named(constructor.qualified_name()),
                            );
                        }
                        if matches!(
                            (namespace.path.as_str(), class.decl.name.as_str()),
                            ("fs", "File")
                                | ("net", "TcpStream")
                                | ("net", "TcpListener")
                                | ("net", "UdpSocket")
                                | ("net", "UdpDatagram")
                                | ("net", "HttpListener")
                                | ("net", "HttpExchange")
                                | ("http", "Stream")
                                | ("tensor", "Node")
                                | ("sync", "Cell")
                                | ("sync", "Atom")
                                | ("net", "WebSocketListener")
                                | ("net", "WebSocket")
                                | ("net", "UnixListener")
                                | ("net", "UnixStream")
                                | ("net", "TlsListener")
                                | ("net", "TlsStream")
                        ) {
                            return Err(Diagnostic::at(
                                span,
                                format!(
                                    "builtin resource `{}.{}` must be created through its module functions",
                                    namespace.path, class.decl.name
                                ),
                            ));
                        }
                        let class_type_name = format!("{}.{}", namespace.path, class.decl.name);
                        return self.type_check_user_class_constructor(
                            class,
                            &class.decl.name,
                            &class_type_name,
                            class_type_name.clone(),
                            explicit_type_args,
                            args,
                            span,
                            locals,
                            expected,
                        );
                    }
                    // A shared callable constant, such as a decorated
                    // function, is called through a shared read of its slot.
                    if namespace.constants.contains_key(field) {
                        let callee_ty = self.type_of_expr(base_callee, locals)?;
                        let signature = match callee_ty {
                            Type::Callable(callable)
                                if callable.call_kind == ClosureCallKind::Repeatable =>
                            {
                                Some((callable.params.clone(), callable.return_type.clone()))
                            }
                            Type::Function {
                                params,
                                return_type,
                            } => Some((params, *return_type)),
                            _ => None,
                        };
                        if let Some((params, return_type)) = signature {
                            return self.type_check_function_value_args(
                                &params,
                                &return_type,
                                args,
                                span,
                                locals,
                                expected,
                            );
                        }
                    }
                    if namespace.all_functions.contains_key(field)
                        || namespace.all_extern_functions.contains_key(field)
                        || namespace.all_classes.contains_key(field)
                    {
                        return Err(Diagnostic::coded_at(
                            "AU2001",
                            span,
                            format!("item `{field}` is private in module `{module_path}`"),
                        )
                        .with_help(format!(
                            "mark `{field}` as `public` in `{module_path}` to call it from another module"
                        )));
                    }
                    crate::hardware::check_missing_member(&namespace.path, field, span)?;
                    return Err(Diagnostic::coded_at(
                        "AU2001",
                        span,
                        format!(
                            "module `{}` has no callable member `{}`",
                            module_path, field
                        ),
                    ));
                }
                if let Type::Named(receiver_name, receiver_args) = &receiver_ty {
                    if receiver_name == "random.Rng" && receiver_args.is_empty() {
                        if field == "clone" {
                            return self
                                .reject_rng_duplication("random.Rng.clone", &receiver_ty, span)
                                .map(|()| Type::Unit);
                        }
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            self.require_mutable_receiver(object, field, span, locals)?;
                            return match builtin_member {
                                BuiltinMember::RngNextInt => {
                                    for (index, label) in [(0, "lo"), (1, "hi")] {
                                        let argument = self.bound_argument(
                                            &ordered_args,
                                            index,
                                            span,
                                            format!("`next_int` requires a `{label}` argument"),
                                        )?;
                                        let actual = self.type_of_expr_hint(
                                            &argument.value,
                                            locals,
                                            Some(&Type::named("int64")),
                                        )?;
                                        if actual != Type::named("int64") {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                argument.span,
                                                format!(
                                                    "`next_int` expects `int64` for `{label}`, found `{actual}`"
                                                ),
                                            ));
                                        }
                                        self.apply_builtin_argument_passing(
                                            builtin_member,
                                            index,
                                            argument,
                                            locals,
                                        )?;
                                    }
                                    Ok(Type::named("int64"))
                                }
                                BuiltinMember::RngNextFloat => Ok(Type::named("float64")),
                                BuiltinMember::RngShuffle => {
                                    let values = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`shuffle` requires a `values` argument",
                                    )?;
                                    let actual = self.type_of_expr(&values.value, locals)?;
                                    if !matches!(
                                        &actual,
                                        Type::Named(name, args)
                                            if name == "list" && args.len() == 1
                                    ) {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            values.span,
                                            format!(
                                                "`shuffle` expects `list[T]`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        values,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                _ => unreachable!("unexpected random.Rng builtin member"),
                            };
                        }
                    }

                    if receiver_name == "Array" && receiver_args.len() == 1 {
                        let dtype = &receiver_args[0];
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::ArrayShape => {
                                    Ok(Type::Named("list".to_string(), vec![Type::named("int64")]))
                                }
                                BuiltinMember::ArrayLen => Ok(Type::named("int64")),
                                BuiltinMember::ArrayClone => Ok(receiver_ty.clone()),
                                BuiltinMember::ArrayGet => {
                                    let index = ordered_args[0].expect(
                                        "Array.get binding should retain its index argument",
                                    );
                                    let expected_index =
                                        Type::Named("list".to_string(), vec![Type::named("int64")]);
                                    let actual = self.type_of_expr_hint(
                                        &index.value,
                                        locals,
                                        Some(&expected_index),
                                    )?;
                                    if actual != expected_index {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            index.span,
                                            format!(
                                                "`Array.get` expects `list[int64]`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    Ok(optional_type(dtype.clone()))
                                }
                                BuiltinMember::ArraySet => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let index = ordered_args[0].expect(
                                        "Array.set binding should retain its index argument",
                                    );
                                    let expected_index =
                                        Type::Named("list".to_string(), vec![Type::named("int64")]);
                                    let actual = self.type_of_expr_hint(
                                        &index.value,
                                        locals,
                                        Some(&expected_index),
                                    )?;
                                    if actual != expected_index {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            index.span,
                                            format!(
                                                "`Array.set` expects `list[int64]`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    let value = ordered_args[1].expect(
                                        "Array.set binding should retain its value argument",
                                    );
                                    let actual =
                                        self.type_of_expr_hint(&value.value, locals, Some(dtype))?;
                                    if actual != *dtype {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            value.span,
                                            format!(
                                                "`Array.set` expects `{dtype}`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    Ok(optional_type(dtype.clone()))
                                }
                                BuiltinMember::ArrayFill => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let value = ordered_args[0].expect(
                                        "Array.fill binding should retain its value argument",
                                    );
                                    let actual =
                                        self.type_of_expr_hint(&value.value, locals, Some(dtype))?;
                                    if actual != *dtype {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            value.span,
                                            format!(
                                                "`Array.fill` expects `{dtype}`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::ArrayMap => {
                                    let callback = ordered_args[0]
                                        .expect("Array.map binding should retain its callback");
                                    let output_ty =
                                        self.array_callback_return_type(callback, dtype, locals)?;
                                    if !is_array_dtype(&output_ty) {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            callback.span,
                                            format!(
                                                "Array.map callback must return `int32`, `int64`, `float32`, `float64`, or `bool`, found `{output_ty}`"
                                            ),
                                        ));
                                    }
                                    if let Some(type_args) = explicit_type_args {
                                        let explicit_outputs =
                                            self.lower_explicit_type_args(type_args)?;
                                        if explicit_outputs.len() != 1 {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                span,
                                                format!(
                                                    "`Array.map` expects exactly one type argument, found {}",
                                                    explicit_outputs.len()
                                                ),
                                            ));
                                        }
                                        let explicit_output = &explicit_outputs[0];
                                        if !is_array_dtype(explicit_output) {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                span,
                                                format!(
                                                    "Array.map output dtype must be one of `int32`, `int64`, `float32`, `float64`, or `bool`, found `{explicit_output}`"
                                                ),
                                            ));
                                        }
                                        if *explicit_output != output_ty {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                callback.span,
                                                format!(
                                                    "Array.map type argument `{explicit_output}` does not match callback result `{output_ty}`"
                                                ),
                                            ));
                                        }
                                    }
                                    Ok(Type::Named("Array".to_string(), vec![output_ty]))
                                }
                                BuiltinMember::ArraySum
                                | BuiltinMember::ArrayMin
                                | BuiltinMember::ArrayMax
                                | BuiltinMember::ArrayFastSum
                                | BuiltinMember::ArrayMean
                                | BuiltinMember::ArrayFastMean => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Numeric,
                                        span,
                                    )?;
                                    let scalar = if matches!(
                                        builtin_member,
                                        BuiltinMember::ArrayMean | BuiltinMember::ArrayFastMean
                                    ) {
                                        Type::named("float64")
                                    } else {
                                        dtype.clone()
                                    };
                                    let Some(axis) = ordered_args[0] else {
                                        return Ok(scalar);
                                    };
                                    let expected = Type::named("int64");
                                    let actual = self.type_of_expr_hint(
                                        &axis.value,
                                        locals,
                                        Some(&expected),
                                    )?;
                                    if actual != expected {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            axis.span,
                                            format!(
                                                "`Array.{field}` expects an `int64` axis, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    Ok(Type::Named("Array".to_string(), vec![scalar]))
                                }
                                BuiltinMember::ArrayAbs => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Numeric,
                                        span,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayMinimum | BuiltinMember::ArrayMaximum => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Numeric,
                                        span,
                                    )?;
                                    self.check_array_operand(
                                        field,
                                        &receiver_ty,
                                        dtype,
                                        ordered_args[0],
                                        locals,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArraySqrt
                                | BuiltinMember::ArrayExp
                                | BuiltinMember::ArrayLog
                                | BuiltinMember::ArrayLog2
                                | BuiltinMember::ArrayLog10
                                | BuiltinMember::ArraySin
                                | BuiltinMember::ArrayCos
                                | BuiltinMember::ArrayTan => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Float64,
                                        span,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayPow => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Float64,
                                        span,
                                    )?;
                                    self.check_array_operand(
                                        field,
                                        &receiver_ty,
                                        dtype,
                                        ordered_args[0],
                                        locals,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayFloor
                                | BuiltinMember::ArrayCeil
                                | BuiltinMember::ArrayTrunc => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Float64,
                                        span,
                                    )?;
                                    Ok(Type::Named("Array".to_string(), vec![Type::named("int64")]))
                                }
                                BuiltinMember::ArrayToFloat => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Integer,
                                        span,
                                    )?;
                                    Ok(Type::Named(
                                        "Array".to_string(),
                                        vec![Type::named("float64")],
                                    ))
                                }
                                BuiltinMember::ArrayLess
                                | BuiltinMember::ArrayLessEqual
                                | BuiltinMember::ArrayGreater
                                | BuiltinMember::ArrayGreaterEqual
                                | BuiltinMember::ArrayEqual
                                | BuiltinMember::ArrayNotEqual => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Numeric,
                                        span,
                                    )?;
                                    self.check_array_operand(
                                        field,
                                        &receiver_ty,
                                        dtype,
                                        ordered_args[0],
                                        locals,
                                    )?;
                                    Ok(Type::Named("Array".to_string(), vec![Type::named("bool")]))
                                }
                                BuiltinMember::ArrayAny | BuiltinMember::ArrayAll => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Bool,
                                        span,
                                    )?;
                                    Ok(Type::named("bool"))
                                }
                                BuiltinMember::ArrayCount => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Bool,
                                        span,
                                    )?;
                                    Ok(Type::named("int64"))
                                }
                                BuiltinMember::ArrayLogicalNot => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Bool,
                                        span,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayLogicalAnd | BuiltinMember::ArrayLogicalOr => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Bool,
                                        span,
                                    )?;
                                    self.check_array_operand(
                                        field,
                                        &receiver_ty,
                                        dtype,
                                        ordered_args[0],
                                        locals,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayChoose => {
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Bool,
                                        span,
                                    )?;
                                    let when_true = ordered_args[0]
                                        .expect("Array.choose binding should retain its values");
                                    let when_false = ordered_args[1]
                                        .expect("Array.choose binding should retain its values");
                                    // An Array argument names the result
                                    // dtype, and a literal beside it takes it.
                                    let first = self.type_of_expr(&when_true.value, locals)?;
                                    let second = self.type_of_expr(&when_false.value, locals)?;
                                    let chosen = array_element_type(&first)
                                        .or_else(|| array_element_type(&second))
                                        .unwrap_or(&first)
                                        .clone();
                                    if !is_array_dtype(&chosen) {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            when_true.span,
                                            format!(
                                                "`Array.choose` expects Array values or elements of one dtype, found `{first}`"
                                            ),
                                        ));
                                    }
                                    let chosen_array =
                                        Type::Named("Array".to_string(), vec![chosen.clone()]);
                                    self.check_array_operand(
                                        field,
                                        &chosen_array,
                                        &chosen,
                                        Some(when_true),
                                        locals,
                                    )?;
                                    self.check_array_operand(
                                        field,
                                        &chosen_array,
                                        &chosen,
                                        Some(when_false),
                                        locals,
                                    )?;
                                    Ok(chosen_array)
                                }
                                BuiltinMember::ArrayFlatten | BuiltinMember::ArrayTranspose => {
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayReshape | BuiltinMember::ArrayPermute => {
                                    let axes = ordered_args[0].expect(
                                        "Array shape operation binding should retain its argument",
                                    );
                                    let expected =
                                        Type::Named("list".to_string(), vec![Type::named("int64")]);
                                    let actual = self.type_of_expr_hint(
                                        &axes.value,
                                        locals,
                                        Some(&expected),
                                    )?;
                                    if actual != expected {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            axes.span,
                                            format!(
                                                "`Array.{field}` expects `list[int64]`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::ArrayDot | BuiltinMember::ArrayMatmul => {
                                    let other = ordered_args[0]
                                        .expect("Array product binding should retain its operand");
                                    self.require_array_dtype(
                                        field,
                                        dtype,
                                        ArrayDtypeClass::Numeric,
                                        span,
                                    )?;
                                    let other_ty = self.type_of_expr(&other.value, locals)?;
                                    if other_ty != receiver_ty {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            other.span,
                                            format!(
                                                "`Array.{field}` expects `{receiver_ty}`, found `{other_ty}`"
                                            ),
                                        ));
                                    }
                                    if builtin_member == BuiltinMember::ArrayDot {
                                        Ok(dtype.clone())
                                    } else {
                                        Ok(receiver_ty.clone())
                                    }
                                }
                                BuiltinMember::ArrayWrappingAdd
                                | BuiltinMember::ArrayWrappingSub
                                | BuiltinMember::ArrayWrappingMul
                                | BuiltinMember::ArraySaturatingAdd
                                | BuiltinMember::ArraySaturatingSub
                                | BuiltinMember::ArraySaturatingMul => {
                                    if !matches!(
                                        dtype,
                                        Type::Named(name, args)
                                            if args.is_empty()
                                                && matches!(name.as_str(), "int32" | "int64")
                                    ) {
                                        return Err(Diagnostic::coded_at(
                                            "AU2003",
                                            span,
                                            format!(
                                                "`Array.{field}` is available only for integer Arrays"
                                            ),
                                        ));
                                    }
                                    let rhs = ordered_args[0].expect(
                                        "Array integer arithmetic binding should retain its rhs",
                                    );
                                    let rhs_ty = if Self::is_numeric_literal_expr(&rhs.value) {
                                        self.type_of_expr_hint(&rhs.value, locals, Some(dtype))?
                                    } else {
                                        self.type_of_expr(&rhs.value, locals)?
                                    };
                                    if rhs_ty != receiver_ty && rhs_ty != *dtype {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            rhs.span,
                                            format!(
                                                "`Array.{field}` expects `{receiver_ty}` or `{dtype}`, found `{rhs_ty}`"
                                            ),
                                        ));
                                    }
                                    Ok(receiver_ty.clone())
                                }
                                _ => unreachable!("unexpected Array builtin member"),
                            };
                        }
                    }

                    if receiver_name == "list" && receiver_args.len() == 1 {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::VecLen => Ok(Type::named("int64")),
                                BuiltinMember::VecIsEmpty => Ok(Type::named("bool")),
                                BuiltinMember::VecClone => {
                                    self.reject_rng_duplication("list.copy", &receiver_ty, span)?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::VecPush => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let push_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`append` requires exactly one argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &push_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            push_arg.span,
                                            format!(
                                                "`append` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        push_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::VecPop => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    if let Some(index_arg) = ordered_args[0] {
                                        self.check_vec_index_type(
                                            &index_arg.value,
                                            index_arg.span,
                                            locals,
                                        )?;
                                    }
                                    Ok(receiver_args[0].clone())
                                }
                                BuiltinMember::VecGet => {
                                    let index_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`get` requires exactly one argument",
                                    )?;
                                    self.check_vec_index_type(
                                        &index_arg.value,
                                        index_arg.span,
                                        locals,
                                    )?;
                                    self.reject_rng_duplication(
                                        "list.get",
                                        &receiver_args[0],
                                        span,
                                    )?;
                                    Ok(lookup_type(receiver_args[0].clone()))
                                }
                                BuiltinMember::VecSet => {
                                    // `set` moves the old element out; beside
                                    // a live element view that is only an
                                    // element-level write for a Copy element.
                                    let element_index = self
                                        .bound_argument(
                                            &ordered_args,
                                            0,
                                            span,
                                            "`set` requires an `index` argument",
                                        )
                                        .ok()
                                        .filter(|_| self.is_copy_type(&receiver_args[0]))
                                        .map(|argument| &argument.value);
                                    self.require_mutable_receiver_at(
                                        object,
                                        field,
                                        element_index,
                                        span,
                                        locals,
                                    )?;
                                    let index_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`set` requires an `index` argument",
                                    )?;
                                    self.check_vec_index_type(
                                        &index_arg.value,
                                        index_arg.span,
                                        locals,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        index_arg,
                                        locals,
                                    )?;
                                    let value_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "`set` requires a `value` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &value_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            value_arg.span,
                                            format!(
                                                "`set` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        1,
                                        value_arg,
                                        locals,
                                    )?;
                                    Ok(receiver_args[0].clone())
                                }
                                BuiltinMember::VecRemove
                                | BuiltinMember::VecIndex
                                | BuiltinMember::VecCount => {
                                    if matches!(builtin_member, BuiltinMember::VecRemove) {
                                        self.require_mutable_receiver(object, field, span, locals)?;
                                    }
                                    let value_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        format!("`{field}` requires exactly one argument"),
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &value_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            value_arg.span,
                                            format!(
                                                "`{field}` expects `{}`, found `{actual}`",
                                                receiver_args[0]
                                            ),
                                        ));
                                    }
                                    self.require_array_equality_eligible(
                                        &receiver_args[0],
                                        format!(
                                            "cannot use `list.{field}` with `{}`",
                                            receiver_args[0]
                                        ),
                                        span,
                                    )?;
                                    Ok(
                                        if matches!(
                                            builtin_member,
                                            BuiltinMember::VecIndex | BuiltinMember::VecCount
                                        ) {
                                            Type::named("int64")
                                        } else {
                                            Type::Unit
                                        },
                                    )
                                }
                                BuiltinMember::VecSwap => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let first_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`swap` requires a `first` argument",
                                    )?;
                                    self.check_vec_index_type(
                                        &first_arg.value,
                                        first_arg.span,
                                        locals,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        first_arg,
                                        locals,
                                    )?;
                                    let second_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "`swap` requires a `second` argument",
                                    )?;
                                    self.check_vec_index_type(
                                        &second_arg.value,
                                        second_arg.span,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::VecContains => {
                                    let value_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`contains` requires a `value` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &value_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            value_arg.span,
                                            format!(
                                                "`contains` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.require_array_equality_eligible(
                                        &receiver_args[0],
                                        format!(
                                            "cannot use `list.contains` with `{}`",
                                            receiver_args[0]
                                        ),
                                        span,
                                    )?;
                                    Ok(Type::named("bool"))
                                }
                                BuiltinMember::VecExtend => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let other_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`extend` requires an `other` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &other_arg.value,
                                        locals,
                                        Some(&receiver_ty),
                                    )?;
                                    if actual != receiver_ty {
                                        return Err(Diagnostic::at(
                                            other_arg.span,
                                            format!(
                                                "`extend` expects `{}`, found `{}`",
                                                receiver_ty, actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        other_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::VecInsert => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let index_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`insert` requires an `index` argument",
                                    )?;
                                    self.check_vec_index_type(
                                        &index_arg.value,
                                        index_arg.span,
                                        locals,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        index_arg,
                                        locals,
                                    )?;
                                    let value_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "`insert` requires a `value` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &value_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            value_arg.span,
                                            format!(
                                                "`insert` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        1,
                                        value_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::VecClear | BuiltinMember::VecReverse => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::VecSort => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    if let Some(compare_arg) = ordered_args[2] {
                                        if let Some(key_arg) = ordered_args[0] {
                                            return Err(both_key_and_compare(key_arg.span));
                                        }
                                        self.comparator_callback_return_type(
                                            "list",
                                            compare_arg,
                                            &receiver_args[0],
                                            locals,
                                        )?;
                                        self.apply_builtin_argument_passing(
                                            builtin_member,
                                            2,
                                            compare_arg,
                                            locals,
                                        )?;
                                    } else if let Some(key_arg) = ordered_args[0] {
                                        let key_ty = self.vec_callback_return_type(
                                            "sort",
                                            key_arg,
                                            &receiver_args[0],
                                            locals,
                                        )?;
                                        self.require_vec_orderable(
                                            "sort",
                                            "key type",
                                            &key_ty,
                                            key_arg.span,
                                        )?;
                                        self.apply_builtin_argument_passing(
                                            builtin_member,
                                            0,
                                            key_arg,
                                            locals,
                                        )?;
                                    } else {
                                        self.require_vec_orderable(
                                            "sort",
                                            "list element type",
                                            &receiver_args[0],
                                            span,
                                        )?;
                                    }
                                    if let Some(reverse_arg) = ordered_args[1] {
                                        let actual = self.type_of_expr_hint(
                                            &reverse_arg.value,
                                            locals,
                                            Some(&Type::named("bool")),
                                        )?;
                                        if actual != Type::named("bool") {
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                reverse_arg.span,
                                                format!(
                                                    "`sort` expects `bool` for `reverse`, found `{actual}`"
                                                ),
                                            ));
                                        }
                                    }
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::VecMap => {
                                    let callback = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`map` requires an `f` argument",
                                    )?;
                                    let output_ty = self.vec_callback_return_type(
                                        "map",
                                        callback,
                                        &receiver_args[0],
                                        locals,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        callback,
                                        locals,
                                    )?;
                                    Ok(Type::Named("list".to_string(), vec![output_ty]))
                                }
                                BuiltinMember::VecFilter => {
                                    let callback = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`filter` requires an `f` argument",
                                    )?;
                                    let output_ty = self.vec_callback_return_type(
                                        "filter",
                                        callback,
                                        &receiver_args[0],
                                        locals,
                                    )?;
                                    if output_ty != Type::named("bool") {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            callback.span,
                                            format!(
                                                "`list.filter` callback must return `bool`, found `{output_ty}`"
                                            ),
                                        ));
                                    }
                                    self.reject_rng_duplication(
                                        "list.filter",
                                        &receiver_args[0],
                                        span,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        callback,
                                        locals,
                                    )?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::VecReserve => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let additional = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`reserve` requires an `additional` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &additional.value,
                                        locals,
                                        Some(&Type::named("int64")),
                                    )?;
                                    if actual != Type::named("int64") {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            additional.span,
                                            format!("`reserve` expects `int64`, found `{actual}`"),
                                        ));
                                    }
                                    Ok(Type::Unit)
                                }
                                _ => unreachable!("unexpected vector builtin member"),
                            };
                        }
                    }

                    if receiver_name == "str" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::StringLen | BuiltinMember::StringByteLen => {
                                    Ok(Type::named("int64"))
                                }
                                BuiltinMember::StringToBytes => {
                                    Ok(Type::Named("list".to_string(), vec![Type::named("uint8")]))
                                }
                                BuiltinMember::StringContains
                                | BuiltinMember::StringStartsWith
                                | BuiltinMember::StringEndsWith => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "string predicate methods require one argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &text_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            text_arg.span,
                                            format!(
                                                "`{}` expects `str`, found `{}`",
                                                field, actual
                                            ),
                                        ));
                                    }
                                    Ok(Type::named("bool"))
                                }
                                BuiltinMember::StringSplit => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`split` requires a `text` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &text_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            text_arg.span,
                                            format!("`split` expects `str`, found `{}`", actual),
                                        ));
                                    }
                                    Ok(Type::Named("list".to_string(), vec![Type::named("str")]))
                                }
                                BuiltinMember::StringReplace => {
                                    let from_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`replace` requires a `from` argument",
                                    )?;
                                    let from_actual = self.type_of_expr_hint(
                                        &from_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if from_actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            from_arg.span,
                                            format!(
                                                "`replace` expects `str` for `from`, found `{}`",
                                                from_actual
                                            ),
                                        ));
                                    }
                                    let to_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "`replace` requires a `to` argument",
                                    )?;
                                    let to_actual = self.type_of_expr_hint(
                                        &to_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if to_actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            to_arg.span,
                                            format!(
                                                "`replace` expects `str` for `to`, found `{}`",
                                                to_actual
                                            ),
                                        ));
                                    }
                                    Ok(Type::named("str"))
                                }
                                BuiltinMember::StringToLower
                                | BuiltinMember::StringToUpper
                                | BuiltinMember::StringTrim
                                | BuiltinMember::StringTrimStart
                                | BuiltinMember::StringTrimEnd
                                | BuiltinMember::StringClone => Ok(Type::named("str")),
                                BuiltinMember::StringLines
                                | BuiltinMember::StringChars
                                | BuiltinMember::StringSplitWhitespace => {
                                    Ok(Type::Named("list".to_string(), vec![Type::named("str")]))
                                }
                                BuiltinMember::StringSplitOnce
                                | BuiltinMember::StringRsplitOnce
                                | BuiltinMember::StringFind
                                | BuiltinMember::StringCount
                                | BuiltinMember::StringRepeat
                                | BuiltinMember::StringCharAt => {
                                    let expected = if matches!(
                                        builtin_member,
                                        BuiltinMember::StringRepeat | BuiltinMember::StringCharAt
                                    ) {
                                        Type::named("int64")
                                    } else {
                                        Type::named("str")
                                    };
                                    let argument = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        format!("`{field}` requires one argument"),
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &argument.value,
                                        locals,
                                        Some(&expected),
                                    )?;
                                    if actual != expected {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            argument.span,
                                            format!(
                                                "`{field}` expects `{expected}`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    Ok(text_convenience_result_type(field)
                                        .expect("text convenience methods have a result type"))
                                }
                                BuiltinMember::StringJoin => {
                                    let parts_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`join` requires a `parts` argument",
                                    )?;
                                    let expected_parts =
                                        Type::Named("list".to_string(), vec![Type::named("str")]);
                                    let actual = self.type_of_expr_hint(
                                        &parts_arg.value,
                                        locals,
                                        Some(&expected_parts),
                                    )?;
                                    if actual != expected_parts {
                                        return Err(Diagnostic::at(
                                            parts_arg.span,
                                            format!(
                                                "`join` expects `list[str]`, found `{}`",
                                                actual
                                            ),
                                        ));
                                    }
                                    Ok(Type::named("str"))
                                }
                                BuiltinMember::StringStripPrefix
                                | BuiltinMember::StringStripSuffix => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "string strip methods require one `text` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &text_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            text_arg.span,
                                            format!(
                                                "`{}` expects `str`, found `{}`",
                                                field, actual
                                            ),
                                        ));
                                    }
                                    Ok(optional_type(Type::named("str")))
                                }
                                _ => unreachable!("unexpected string builtin member"),
                            };
                        }
                    }

                    if receiver_name == "dict" && receiver_args.len() == 2 {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            if matches!(
                                builtin_member,
                                BuiltinMember::MapGet | BuiltinMember::MapRemove
                            ) {
                                self.require_array_equality_eligible(
                                    &receiver_args[0],
                                    format!(
                                        "cannot use `dict.{field}` with `{}`",
                                        receiver_args[0]
                                    ),
                                    span,
                                )?;
                            }
                            return match builtin_member {
                                BuiltinMember::MapLen => Ok(Type::named("int64")),
                                BuiltinMember::MapIsEmpty => Ok(Type::named("bool")),
                                BuiltinMember::MapClone => {
                                    self.reject_rng_duplication("dict.copy", &receiver_ty, span)?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::MapGet => {
                                    let key_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`get` requires exactly one key argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &key_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            key_arg.span,
                                            format!(
                                                "`get` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.reject_rng_duplication(
                                        "dict.get",
                                        &receiver_args[1],
                                        span,
                                    )?;
                                    Ok(lookup_type(receiver_args[1].clone()))
                                }
                                BuiltinMember::MapRemove => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let key_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`remove` requires exactly one key argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &key_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            key_arg.span,
                                            format!(
                                                "`remove` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    Ok(lookup_type(receiver_args[1].clone()))
                                }
                                BuiltinMember::MapKeys => {
                                    self.reject_rng_duplication(
                                        "dict.keys",
                                        &receiver_args[0],
                                        span,
                                    )?;
                                    Ok(Type::Named(
                                        "list".to_string(),
                                        vec![receiver_args[0].clone()],
                                    ))
                                }
                                BuiltinMember::MapValues => {
                                    self.reject_rng_duplication(
                                        "dict.values",
                                        &receiver_args[1],
                                        span,
                                    )?;
                                    Ok(Type::Named(
                                        "list".to_string(),
                                        vec![receiver_args[1].clone()],
                                    ))
                                }
                                BuiltinMember::MapItems => {
                                    let entry_type = Type::Tuple(vec![
                                        receiver_args[0].clone(),
                                        receiver_args[1].clone(),
                                    ]);
                                    self.reject_rng_duplication("dict.items", &entry_type, span)?;
                                    Ok(Type::Named("list".to_string(), vec![entry_type]))
                                }
                                BuiltinMember::MapClear => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::MapExtend => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let other_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`update` requires an `other` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &other_arg.value,
                                        locals,
                                        Some(&receiver_ty),
                                    )?;
                                    if actual != receiver_ty {
                                        return Err(Diagnostic::at(
                                            other_arg.span,
                                            format!(
                                                "`update` expects `{}`, found `{}`",
                                                receiver_ty, actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        other_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::MapReserve => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let additional = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`reserve` requires an `additional` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &additional.value,
                                        locals,
                                        Some(&Type::named("int64")),
                                    )?;
                                    if actual != Type::named("int64") {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            additional.span,
                                            format!("`reserve` expects `int64`, found `{actual}`"),
                                        ));
                                    }
                                    Ok(Type::Unit)
                                }
                                _ => unreachable!("unexpected map builtin member"),
                            };
                        }
                    }

                    if receiver_name == "set" && receiver_args.len() == 1 {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            if matches!(
                                builtin_member,
                                BuiltinMember::SetInsert
                                    | BuiltinMember::SetRemove
                                    | BuiltinMember::SetDiscard
                                    | BuiltinMember::SetUnion
                                    | BuiltinMember::SetIntersection
                                    | BuiltinMember::SetDifference
                                    | BuiltinMember::SetSymmetricDifference
                                    | BuiltinMember::SetIsSubset
                                    | BuiltinMember::SetIsSuperset
                                    | BuiltinMember::SetIsDisjoint
                                    | BuiltinMember::SetUpdate
                            ) {
                                self.require_array_equality_eligible(
                                    &receiver_args[0],
                                    format!("cannot use `set.{field}` with `{}`", receiver_args[0]),
                                    span,
                                )?;
                            }
                            return match builtin_member {
                                BuiltinMember::SetLen => Ok(Type::named("int64")),
                                BuiltinMember::SetIsEmpty => Ok(Type::named("bool")),
                                BuiltinMember::SetClone => {
                                    self.reject_rng_duplication("set.copy", &receiver_ty, span)?;
                                    Ok(receiver_ty.clone())
                                }
                                BuiltinMember::SetInsert
                                | BuiltinMember::SetRemove
                                | BuiltinMember::SetDiscard => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let value_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "set mutation requires a `value` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &value_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            value_arg.span,
                                            format!(
                                                "`{}` expects `{}`, found `{}`",
                                                field, receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        value_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::SetClear => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    Ok(Type::Unit)
                                }
                                BuiltinMember::SetUnion
                                | BuiltinMember::SetIntersection
                                | BuiltinMember::SetDifference
                                | BuiltinMember::SetSymmetricDifference
                                | BuiltinMember::SetIsSubset
                                | BuiltinMember::SetIsSuperset
                                | BuiltinMember::SetIsDisjoint
                                | BuiltinMember::SetUpdate => {
                                    let updates = builtin_member == BuiltinMember::SetUpdate;
                                    if updates {
                                        self.require_mutable_receiver(object, field, span, locals)?;
                                    }
                                    let other_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        format!("`{field}` requires an `other` argument"),
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &other_arg.value,
                                        locals,
                                        Some(&receiver_ty),
                                    )?;
                                    if actual != receiver_ty {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            other_arg.span,
                                            format!(
                                                "`{field}` expects `{receiver_ty}`, found `{actual}`"
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        other_arg,
                                        locals,
                                    )?;
                                    match builtin_member {
                                        BuiltinMember::SetUpdate => Ok(Type::Unit),
                                        BuiltinMember::SetIsSubset
                                        | BuiltinMember::SetIsSuperset
                                        | BuiltinMember::SetIsDisjoint => Ok(Type::named("bool")),
                                        _ => {
                                            // A new set holds copies of elements.
                                            self.reject_rng_duplication(
                                                &format!("set.{field}"),
                                                &receiver_ty,
                                                span,
                                            )?;
                                            Ok(receiver_ty.clone())
                                        }
                                    }
                                }
                                BuiltinMember::SetReserve => {
                                    self.require_mutable_receiver(object, field, span, locals)?;
                                    let additional = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`reserve` requires an `additional` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &additional.value,
                                        locals,
                                        Some(&Type::named("int64")),
                                    )?;
                                    if actual != Type::named("int64") {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            additional.span,
                                            format!("`reserve` expects `int64`, found `{actual}`"),
                                        ));
                                    }
                                    Ok(Type::Unit)
                                }
                                _ => unreachable!("unexpected set builtin member"),
                            };
                        }
                    }

                    if receiver_name == "Queue" && receiver_args.len() == 1 {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::QueuePut | BuiltinMember::QueueTryPut => {
                                    self.require_queue_payload_transfer(&receiver_args[0], span)?;
                                    let send_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        format!("`{}` requires exactly one argument", field),
                                    )?;
                                    let direct_view = self
                                        .borrow_call_place(&send_arg.value)
                                        .and_then(|place| locals.get(&place.root))
                                        .is_some_and(|binding| binding.view.is_some());
                                    if direct_view
                                        || self
                                            .returned_view_call_kind(&send_arg.value, locals)?
                                            .is_some()
                                    {
                                        return Err(Diagnostic::coded_at(
                                            "AU3008",
                                            send_arg.span,
                                            "a view cannot be inserted into a Queue, even when its pointee type is Transfer",
                                        )
                                        .with_help(
                                            "send an owned copy or clone whose lifetime is independent of the view",
                                        ));
                                    }
                                    let actual = self.type_of_expr_hint(
                                        &send_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            send_arg.span,
                                            format!(
                                                "`{}` expects `{}`, found `{}`",
                                                field, receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        send_arg,
                                        locals,
                                    )?;
                                    if matches!(builtin_member, BuiltinMember::QueuePut) {
                                        if let Some(timeout_arg) =
                                            ordered_args.get(1).and_then(|arg| *arg)
                                        {
                                            let actual = self.type_of_expr_hint(
                                                &timeout_arg.value,
                                                locals,
                                                Some(&Type::named("Duration")),
                                            )?;
                                            if actual != Type::named("Duration") {
                                                return Err(Diagnostic::at(
                                                    timeout_arg.span,
                                                    format!(
                                                        "`put(timeout=...)` expects `Duration`, found `{}`",
                                                        actual
                                                    ),
                                                ));
                                            }
                                        }
                                    }
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::Unit,
                                            Type::Named(
                                                "SendError".to_string(),
                                                vec![receiver_args[0].clone()],
                                            ),
                                        ],
                                    ))
                                }
                                BuiltinMember::QueueGet | BuiltinMember::QueuePoll => {
                                    if let Some(timeout_arg) = ordered_args[0] {
                                        let actual = self.type_of_expr_hint(
                                            &timeout_arg.value,
                                            locals,
                                            Some(&Type::named("Duration")),
                                        )?;
                                        if actual != Type::named("Duration") {
                                            let label = if matches!(
                                                builtin_member,
                                                BuiltinMember::QueuePoll
                                            ) {
                                                "poll"
                                            } else {
                                                "get"
                                            };
                                            return Err(Diagnostic::at(
                                                timeout_arg.span,
                                                format!(
                                                    "`{label}(timeout=...)` expects `Duration`, found `{}`",
                                                    actual
                                                ),
                                            ));
                                        }
                                    }
                                    if matches!(builtin_member, BuiltinMember::QueuePoll) {
                                        Ok(poll_type(receiver_args[0].clone()))
                                    } else {
                                        Ok(Type::Named(
                                            "QueueReceive".to_string(),
                                            vec![receiver_args[0].clone()],
                                        ))
                                    }
                                }
                                BuiltinMember::QueueGetOr => {
                                    let default_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`get_or` requires a `default` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &default_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            default_arg.span,
                                            format!(
                                                "`get_or` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        default_arg,
                                        locals,
                                    )?;
                                    if let Some(timeout_arg) = ordered_args[1] {
                                        let actual = self.type_of_expr_hint(
                                            &timeout_arg.value,
                                            locals,
                                            Some(&Type::named("Duration")),
                                        )?;
                                        if actual != Type::named("Duration") {
                                            return Err(Diagnostic::at(
                                                timeout_arg.span,
                                                format!(
                                                    "`get_or(timeout=...)` expects `Duration`, found `{}`",
                                                    actual
                                                ),
                                            ));
                                        }
                                    }
                                    Ok(receiver_args[0].clone())
                                }
                                BuiltinMember::QueueClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected queue builtin member"),
                            };
                        }
                    }

                    if receiver_name == "Task" && receiver_args.len() == 1 {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            self.reject_rng_duplication(
                                &format!("Task.{field}"),
                                &receiver_args[0],
                                span,
                            )?;
                            let task_ty =
                                Type::Named("Task".to_string(), vec![receiver_args[0].clone()]);
                            self.reject_conditional_value_argument_overlap(
                                object,
                                &task_ty,
                                "Task result receiver",
                                args,
                                None,
                                locals,
                            )?;
                            return match builtin_member {
                                BuiltinMember::TaskResult | BuiltinMember::TaskPoll => {
                                    if let Some(timeout_arg) = ordered_args[0] {
                                        let actual = self.type_of_expr_hint(
                                            &timeout_arg.value,
                                            locals,
                                            Some(&Type::named("Duration")),
                                        )?;
                                        if actual != Type::named("Duration") {
                                            let label = if matches!(
                                                builtin_member,
                                                BuiltinMember::TaskPoll
                                            ) {
                                                "poll"
                                            } else {
                                                "result"
                                            };
                                            return Err(Diagnostic::at(
                                                timeout_arg.span,
                                                format!(
                                                    "`{label}(timeout=...)` expects `Duration`, found `{}`",
                                                    actual
                                                ),
                                            ));
                                        }
                                    }
                                    self.consume_task_observation_right(
                                        object,
                                        &receiver_args[0],
                                        field,
                                        locals,
                                    )?;
                                    if matches!(builtin_member, BuiltinMember::TaskPoll) {
                                        Ok(poll_type(receiver_args[0].clone()))
                                    } else {
                                        Ok(Type::Named(
                                            "TaskResult".to_string(),
                                            vec![receiver_args[0].clone()],
                                        ))
                                    }
                                }
                                BuiltinMember::TaskResultOr => {
                                    let default_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`result_or` requires a `default` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &default_arg.value,
                                        locals,
                                        Some(&receiver_args[0]),
                                    )?;
                                    if actual != receiver_args[0] {
                                        return Err(Diagnostic::at(
                                            default_arg.span,
                                            format!(
                                                "`result_or` expects `{}`, found `{}`",
                                                receiver_args[0], actual
                                            ),
                                        ));
                                    }
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        default_arg,
                                        locals,
                                    )?;
                                    if let Some(timeout_arg) = ordered_args[1] {
                                        let actual = self.type_of_expr_hint(
                                            &timeout_arg.value,
                                            locals,
                                            Some(&Type::named("Duration")),
                                        )?;
                                        if actual != Type::named("Duration") {
                                            return Err(Diagnostic::at(
                                                timeout_arg.span,
                                                format!(
                                                    "`result_or(timeout=...)` expects `Duration`, found `{}`",
                                                    actual
                                                ),
                                            ));
                                        }
                                    }
                                    self.consume_task_observation_right(
                                        object,
                                        &receiver_args[0],
                                        field,
                                        locals,
                                    )?;
                                    Ok(receiver_args[0].clone())
                                }
                                _ => unreachable!("unexpected task builtin member"),
                            };
                        }
                    }

                    if receiver_name == "TaskGroup" && receiver_args.is_empty() {
                        match field.as_str() {
                            "start"
                            | "start_soon"
                            | "start_with_stack"
                            | "start_soon_with_stack" => {
                                let has_stack_override = matches!(
                                    field.as_str(),
                                    "start_with_stack" | "start_soon_with_stack"
                                );
                                let target_index = usize::from(has_stack_override);
                                let required_count = target_index + 1;
                                if args.len() < required_count {
                                    return Err(Diagnostic::at(
                                        span,
                                        format!(
                                            "`{}` expects {}a target function followed by its arguments",
                                            field,
                                            if has_stack_override {
                                                "a stack size in bytes and "
                                            } else {
                                                ""
                                            },
                                        ),
                                    ));
                                }
                                if let Some(argument) = args[..required_count]
                                    .iter()
                                    .find(|argument| argument.name.is_some())
                                {
                                    return Err(Diagnostic::at(
                                        argument.span,
                                        format!("`{}` does not take keyword arguments", field),
                                    ));
                                }
                                if has_stack_override {
                                    let actual = self.type_of_expr_hint(
                                        &args[0].value,
                                        locals,
                                        Some(&Type::named("int64")),
                                    )?;
                                    if actual != Type::named("int64") {
                                        return Err(Diagnostic::coded_at(
                                            "AU2002",
                                            args[0].span,
                                            format!(
                                                "`{}` stack size expects `int64`, found `{}`",
                                                field, actual
                                            ),
                                        ));
                                    }
                                    let literal_bytes = match &args[0].value.kind {
                                        ExprKind::Int(bytes) => Some((*bytes, false)),
                                        ExprKind::Unary {
                                            op: UnaryOp::Neg,
                                            expr,
                                        } => match &expr.kind {
                                            ExprKind::Int(bytes) => Some((*bytes, true)),
                                            _ => None,
                                        },
                                        _ => None,
                                    };
                                    if let Some((magnitude, negative)) = literal_bytes {
                                        let outside_bounds = negative
                                            || magnitude
                                                < u128::try_from(crate::call::MIN_TASK_STACK_BYTES)
                                                    .expect("minimum stack size is positive")
                                            || magnitude
                                                > u128::try_from(crate::call::MAX_TASK_STACK_BYTES)
                                                    .expect("maximum stack size is positive");
                                        if outside_bounds {
                                            let found = if negative {
                                                format!("-{magnitude}")
                                            } else {
                                                magnitude.to_string()
                                            };
                                            return Err(Diagnostic::coded_at(
                                                "AU2002",
                                                args[0].span,
                                                format!(
                                                    "task stack size must be between {} and {} bytes, found {}",
                                                    crate::call::MIN_TASK_STACK_BYTES,
                                                    crate::call::MAX_TASK_STACK_BYTES,
                                                    found
                                                ),
                                            ));
                                        }
                                    }
                                }
                                let child_return =
                                    self.type_check_task_target(args, target_index, span, locals)?;
                                return Ok(
                                    if matches!(field.as_str(), "start" | "start_with_stack") {
                                        Type::Named("Task".to_string(), vec![child_return])
                                    } else {
                                        Type::Unit
                                    },
                                );
                            }
                            "cancel" => {
                                BuiltinMember::TaskGroupCancel.bind_args(args, span)?;
                                return Ok(Type::Unit);
                            }
                            _ => {}
                        }
                    }

                    if receiver_name == "fs.File" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::FileReadAll => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::FileReadBytes => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![bytes_ty.clone(), crate::builtin_modules::io_error_type()],
                                )),
                                BuiltinMember::FileReadLine => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        optional_type(Type::named("str")),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::FileReadLines | BuiltinMember::FileReadChunk => {
                                    let (name, parameter, ok) = match builtin_member {
                                        BuiltinMember::FileReadLines => (
                                            "read_lines",
                                            "`read_lines` requires a `max_lines` argument",
                                            Type::Named(
                                                "list".to_string(),
                                                vec![Type::named("str")],
                                            ),
                                        ),
                                        _ => (
                                            "read_chunk",
                                            "`read_chunk` requires a `max_bytes` argument",
                                            optional_type(bytes_ty.clone()),
                                        ),
                                    };
                                    let count_arg =
                                        self.bound_argument(&ordered_args, 0, span, parameter)?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int64"),
                                        locals,
                                        name,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![ok, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::FileWriteAll => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`write_all` requires a `text` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &text_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            text_arg.span,
                                            format!(
                                                "`write_all` expects `str`, found `{}`",
                                                actual
                                            ),
                                        ));
                                    }
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::FileWriteBytes => {
                                    let bytes_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`write_bytes` requires a `bytes` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        bytes_arg,
                                        &bytes_ty,
                                        locals,
                                        "write_bytes",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::FileFlush | BuiltinMember::FileSync => {
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::FileSeek
                                | BuiltinMember::FileSeekRelative
                                | BuiltinMember::FileSeekFromEnd
                                | BuiltinMember::FileTruncate => {
                                    let name = builtin_member.name();
                                    let (parameter, ok) =
                                        if builtin_member == BuiltinMember::FileTruncate {
                                            ("`truncate` requires a `size` argument", Type::Unit)
                                        } else {
                                            (
                                                "seek methods require an `offset` argument",
                                                Type::named("int64"),
                                            )
                                        };
                                    let offset_arg =
                                        self.bound_argument(&ordered_args, 0, span, parameter)?;
                                    self.check_builtin_argument_type(
                                        offset_arg,
                                        &Type::named("int64"),
                                        locals,
                                        name,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        offset_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![ok, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::FileTell => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("int64"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::FileClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected file builtin member"),
                            };
                        }
                    }

                    if receiver_name == "process.Child" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::ProcessChildStdin
                                | BuiltinMember::ProcessChildStdout
                                | BuiltinMember::ProcessChildStderr => {
                                    Ok(optional_type(Type::named("process.Pipe")))
                                }
                                BuiltinMember::ProcessChildWait => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "wait(timeout=...)",
                                    )?;
                                    Ok(Type::named("process.Wait"))
                                }
                                BuiltinMember::ProcessChildWaitOrNone => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "wait_or_none(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("process.ExitStatus")),
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessChildWaitOk => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "wait_ok(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("process.ExitStatus"),
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessChildKill
                                | BuiltinMember::ProcessChildTerminate => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![Type::Unit, crate::builtin_modules::process_error_type()],
                                )),
                                BuiltinMember::ProcessChildClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected process child builtin member"),
                            };
                        }
                    }

                    if receiver_name == "process.Pipe" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::ProcessPipeReadAll => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::process_error_type(),
                                    ],
                                )),
                                BuiltinMember::ProcessPipeReadLine => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "read_line(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("str")),
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessPipeReadBytes => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`read_bytes` requires a `max_bytes` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "read_bytes",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "read_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(bytes_ty.clone()),
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessPipeWriteAll => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`write_all` requires a `text` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        text_arg,
                                        &Type::named("str"),
                                        locals,
                                        "write_all",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "write_all(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::Unit,
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessPipeWriteBytes => {
                                    let bytes_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`write_bytes` requires a `bytes` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        bytes_arg,
                                        &bytes_ty,
                                        locals,
                                        "write_bytes",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "write_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::Unit,
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessPipeFlush => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![Type::Unit, crate::builtin_modules::process_error_type()],
                                )),
                                BuiltinMember::ProcessPipeClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected process pipe builtin member"),
                            };
                        }
                    }

                    if receiver_name == "process.Completed" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::ProcessCompletedStatus => {
                                    Ok(Type::named("process.ExitStatus"))
                                }
                                BuiltinMember::ProcessCompletedSuccess => Ok(Type::named("bool")),
                                BuiltinMember::ProcessCompletedStdout
                                | BuiltinMember::ProcessCompletedStderr => Ok(Type::named("str")),
                                BuiltinMember::ProcessCompletedStdoutBytes
                                | BuiltinMember::ProcessCompletedStderrBytes => {
                                    Ok(Type::Named("list".to_string(), vec![Type::named("uint8")]))
                                }
                                BuiltinMember::ProcessCompletedCheck => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![Type::Unit, crate::builtin_modules::process_error_type()],
                                )),
                                _ => unreachable!("unexpected process completed builtin member"),
                            };
                        }
                    }

                    if receiver_name == "process.Supervisor" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::ProcessSupervisorStart => {
                                    self.check_builtin_argument_type(
                                        self.bound_argument(
                                            &ordered_args,
                                            0,
                                            span,
                                            "`start` requires a `name` argument",
                                        )?,
                                        &Type::named("str"),
                                        locals,
                                        "start",
                                    )?;
                                    self.check_builtin_argument_type(
                                        self.bound_argument(
                                            &ordered_args,
                                            1,
                                            span,
                                            "`start` requires a `command` argument",
                                        )?,
                                        &Type::Named("list".to_string(), vec![Type::named("str")]),
                                        locals,
                                        "start",
                                    )?;
                                    if let Some(argument) = ordered_args.get(2).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &optional_type(Type::named("str")),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(3).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::Named(
                                                "dict".to_string(),
                                                vec![Type::named("str"), Type::named("str")],
                                            ),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(4).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::named("process.Stdio"),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(5).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::named("process.Stdio"),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(6).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::named("process.Stdio"),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(7).copied().flatten() {
                                        let expected = Type::named("process.RestartPolicy");
                                        let actual = self.type_of_expr_hint(
                                            &argument.value,
                                            locals,
                                            Some(&expected),
                                        )?;
                                        if actual != expected
                                            && actual != Type::named("RestartPolicy")
                                        {
                                            return Err(Diagnostic::at(
                                                argument.span,
                                                format!(
                                                    "`start` expects `process.RestartPolicy`, found `{}`",
                                                    actual
                                                ),
                                            ));
                                        }
                                    }
                                    if let Some(argument) = ordered_args.get(8).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::named("Duration"),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(9).copied().flatten() {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::named("int32"),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    if let Some(argument) = ordered_args.get(10).copied().flatten()
                                    {
                                        self.check_builtin_argument_type(
                                            argument,
                                            &Type::named("bool"),
                                            locals,
                                            "start",
                                        )?;
                                    }
                                    for (index, argument) in ordered_args.iter().enumerate() {
                                        if let Some(argument) = *argument {
                                            self.apply_builtin_argument_passing(
                                                builtin_member,
                                                index,
                                                argument,
                                                locals,
                                            )?;
                                        }
                                    }
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::Unit,
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessSupervisorWait => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "wait(timeout=...)",
                                    )?;
                                    Ok(Type::named("process.SupervisorWait"))
                                }
                                BuiltinMember::ProcessSupervisorWaitOrNone => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "wait_or_none(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("process.SupervisorEvent")),
                                            crate::builtin_modules::process_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::ProcessSupervisorStop => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![Type::Unit, crate::builtin_modules::process_error_type()],
                                )),
                                BuiltinMember::ProcessSupervisorIsEmpty => Ok(Type::named("bool")),
                                BuiltinMember::ProcessSupervisorClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected process supervisor builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.TcpListener" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::TcpListenerAccept => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "accept(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("net.TcpStream"),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TcpListenerLocalAddr => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::TcpListenerClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected tcp listener builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.TcpStream" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::TcpStreamReadAll => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "read_all(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("str"),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TcpStreamReadLine => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "read_line(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("str")),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TcpStreamReadBytes => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`read_bytes` requires a `max_bytes` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "read_bytes",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "read_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(bytes_ty.clone()),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TcpStreamReadExact => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`read_exact` requires a `count` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "read_exact",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "read_exact(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            bytes_ty.clone(),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TcpStreamWriteAll => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`write_all` requires a `text` argument",
                                    )?;
                                    let actual = self.type_of_expr_hint(
                                        &text_arg.value,
                                        locals,
                                        Some(&Type::named("str")),
                                    )?;
                                    if actual != Type::named("str") {
                                        return Err(Diagnostic::at(
                                            text_arg.span,
                                            format!(
                                                "`write_all` expects `str`, found `{}`",
                                                actual
                                            ),
                                        ));
                                    }
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "write_all(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::TcpStreamWriteBytes => {
                                    let bytes_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`write_bytes` requires a `bytes` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        bytes_arg,
                                        &bytes_ty,
                                        locals,
                                        "write_bytes",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "write_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::TcpStreamFlush
                                | BuiltinMember::TcpStreamLocalAddr
                                | BuiltinMember::TcpStreamPeerAddr
                                | BuiltinMember::TcpStreamShutdownRead
                                | BuiltinMember::TcpStreamShutdownWrite
                                | BuiltinMember::TcpStreamShutdownBoth => {
                                    let value_ty = if matches!(
                                        builtin_member,
                                        BuiltinMember::TcpStreamFlush
                                            | BuiltinMember::TcpStreamShutdownRead
                                            | BuiltinMember::TcpStreamShutdownWrite
                                            | BuiltinMember::TcpStreamShutdownBoth
                                    ) {
                                        Type::Unit
                                    } else {
                                        Type::named("str")
                                    };
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![value_ty, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::TcpStreamSetNodelay => {
                                    let enabled_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "`set_nodelay` requires an `enabled` argument",
                                    )?;
                                    self.check_builtin_argument_type(
                                        enabled_arg,
                                        &Type::named("bool"),
                                        locals,
                                        "set_nodelay",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::TcpStreamClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected tcp stream builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.UdpSocket" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::UdpSocketSendText => {
                                    let address_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        address_arg,
                                        &Type::named("str"),
                                        locals,
                                        "send_text",
                                    )?;
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        text_arg,
                                        &Type::named("str"),
                                        locals,
                                        "send_text",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        2,
                                        locals,
                                        "send_text(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::UdpSocketSendBytes => {
                                    let address_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        address_arg,
                                        &Type::named("str"),
                                        locals,
                                        "send_bytes",
                                    )?;
                                    let bytes_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        bytes_arg,
                                        &bytes_ty,
                                        locals,
                                        "send_bytes",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        2,
                                        locals,
                                        "send_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::UdpSocketRecv => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "recv",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "recv(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(bytes_ty.clone()),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::UdpSocketRecvFrom => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "recv_from",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "recv_from(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("net.UdpDatagram")),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::UdpSocketLocalAddr
                                | BuiltinMember::UdpSocketPeerAddr => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::UdpSocketClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected udp socket builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.UdpDatagram" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            builtin_member.bind_args(args, span)?;
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            return match builtin_member {
                                BuiltinMember::UdpDatagramAddress => Ok(Type::named("str")),
                                BuiltinMember::UdpDatagramBytes => Ok(bytes_ty),
                                BuiltinMember::UdpDatagramText => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                _ => unreachable!("unexpected udp datagram builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.HttpListener" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::HttpListenerAccept => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "accept(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("net.HttpExchange"),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::HttpListenerLocalAddr => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::HttpListenerClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected http listener builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.HttpExchange" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let headers_ty = Type::Named(
                                "dict".to_string(),
                                vec![Type::named("str"), Type::named("str")],
                            );
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::HttpExchangeMethod
                                | BuiltinMember::HttpExchangePath => Ok(Type::named("str")),
                                BuiltinMember::HttpExchangeHeaderItems => Ok(Type::Named(
                                    "list".into(),
                                    vec![Type::Tuple(vec![Type::named("str"), Type::named("str")])],
                                )),
                                BuiltinMember::HttpExchangeStartResponse
                                | BuiltinMember::HttpExchangeWriteChunk
                                | BuiltinMember::HttpExchangeFinishResponse => {
                                    let expected = match builtin_member {
                                        BuiltinMember::HttpExchangeStartResponse => vec![
                                            Type::named("int32"),
                                            Type::Named(
                                                "list".into(),
                                                vec![Type::Tuple(vec![
                                                    Type::named("str"),
                                                    Type::named("str"),
                                                ])],
                                            ),
                                        ],
                                        BuiltinMember::HttpExchangeWriteChunk => vec![bytes_ty],
                                        _ => Vec::new(),
                                    };
                                    for (index, ty) in expected.iter().enumerate() {
                                        let arg = self.bound_argument(
                                            &ordered_args,
                                            index,
                                            span,
                                            "internal error",
                                        )?;
                                        self.check_builtin_argument_type(
                                            arg,
                                            ty,
                                            locals,
                                            builtin_member.name(),
                                        )?;
                                        self.apply_builtin_argument_passing(
                                            builtin_member,
                                            index,
                                            arg,
                                            locals,
                                        )?;
                                    }
                                    Ok(Type::Named(
                                        "Result".into(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::HttpExchangeHeaders => Ok(headers_ty),
                                BuiltinMember::HttpExchangeBodyText => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::HttpExchangeBodyBytes => Ok(bytes_ty),
                                BuiltinMember::HttpExchangeRespondText => {
                                    let status_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        status_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "respond_text",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        status_arg,
                                        locals,
                                    )?;
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        text_arg,
                                        &Type::named("str"),
                                        locals,
                                        "respond_text",
                                    )?;
                                    let headers_arg = self.bound_argument(
                                        &ordered_args,
                                        2,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        headers_arg,
                                        &headers_ty,
                                        locals,
                                        "respond_text",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        1,
                                        text_arg,
                                        locals,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        2,
                                        headers_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::HttpExchangeRespondBytes => {
                                    let status_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        status_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "respond_bytes",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        status_arg,
                                        locals,
                                    )?;
                                    let bytes_arg = self.bound_argument(
                                        &ordered_args,
                                        1,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        bytes_arg,
                                        &bytes_ty,
                                        locals,
                                        "respond_bytes",
                                    )?;
                                    let headers_arg = self.bound_argument(
                                        &ordered_args,
                                        2,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        headers_arg,
                                        &headers_ty,
                                        locals,
                                        "respond_bytes",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        1,
                                        bytes_arg,
                                        locals,
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        2,
                                        headers_arg,
                                        locals,
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                _ => unreachable!("unexpected http exchange builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.WebSocketListener" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::WebSocketListenerAccept => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "accept(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("net.WebSocket"),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::WebSocketListenerLocalAddr => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                _ => unreachable!("unexpected websocket listener builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.WebSocket" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::WebSocketSendText => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        text_arg,
                                        &Type::named("str"),
                                        locals,
                                        "send_text",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "send_text(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::WebSocketSendBytes => {
                                    let bytes_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        bytes_arg,
                                        &bytes_ty,
                                        locals,
                                        "send_bytes",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "send_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::WebSocketRecvText => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "recv_text(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("str")),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::WebSocketRecvBytes => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "recv_bytes(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(bytes_ty),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::WebSocketClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected websocket builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.UnixListener" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::UnixListenerAccept => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "accept(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("net.UnixStream"),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::UnixListenerClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected unix listener builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.UnixStream" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::UnixStreamReadLine => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "read_line(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("str")),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::UnixStreamReadExact => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "read_exact",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "read_exact(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![bytes_ty, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::UnixStreamWriteAll => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        text_arg,
                                        &Type::named("str"),
                                        locals,
                                        "write_all",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "write_all(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::UnixStreamClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected unix stream builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.TlsListener" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::TlsListenerAccept => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "accept(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            Type::named("net.TlsStream"),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TlsListenerLocalAddr => Ok(Type::Named(
                                    "Result".to_string(),
                                    vec![
                                        Type::named("str"),
                                        crate::builtin_modules::io_error_type(),
                                    ],
                                )),
                                BuiltinMember::TlsListenerClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected tls listener builtin member"),
                            };
                        }
                    }

                    if receiver_name == "net.TlsStream" && receiver_args.is_empty() {
                        if let Some(builtin_member) = BuiltinMember::resolve(receiver_name, field) {
                            let bytes_ty =
                                Type::Named("list".to_string(), vec![Type::named("uint8")]);
                            let ordered_args = builtin_member.bind_args(args, span)?;
                            return match builtin_member {
                                BuiltinMember::TlsStreamReadLine => {
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        0,
                                        locals,
                                        "read_line(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![
                                            optional_type(Type::named("str")),
                                            crate::builtin_modules::io_error_type(),
                                        ],
                                    ))
                                }
                                BuiltinMember::TlsStreamReadExact => {
                                    let count_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        count_arg,
                                        &Type::named("int32"),
                                        locals,
                                        "read_exact",
                                    )?;
                                    self.apply_builtin_argument_passing(
                                        builtin_member,
                                        0,
                                        count_arg,
                                        locals,
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "read_exact(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![bytes_ty, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::TlsStreamWriteAll => {
                                    let text_arg = self.bound_argument(
                                        &ordered_args,
                                        0,
                                        span,
                                        "internal error",
                                    )?;
                                    self.check_builtin_argument_type(
                                        text_arg,
                                        &Type::named("str"),
                                        locals,
                                        "write_all",
                                    )?;
                                    self.check_optional_builtin_timeout_argument(
                                        &ordered_args,
                                        1,
                                        locals,
                                        "write_all(timeout=...)",
                                    )?;
                                    Ok(Type::Named(
                                        "Result".to_string(),
                                        vec![Type::Unit, crate::builtin_modules::io_error_type()],
                                    ))
                                }
                                BuiltinMember::TlsStreamClose => Ok(Type::Unit),
                                _ => unreachable!("unexpected tls stream builtin member"),
                            };
                        }
                    }
                }

                if let Type::Named(class_name, type_args) = &receiver_ty {
                    if let Some(class_info) = self.resolve_class_info(class_name) {
                        if let Some(method) = class_info.methods.get(field) {
                            if self.is_external_module(&class_info.module_name)
                                && !method.decl.public
                                // Only code the compiler writes names these.
                                && !class_info
                                    .decl
                                    .name
                                    .starts_with(iterator_fast::FRAME_CLASS_PREFIX)
                            {
                                return Err(Diagnostic::at(
                                    span,
                                    format!(
                                        "method `{}` is private on `{}`",
                                        field, class_info.decl.name
                                    ),
                                ));
                            }
                            if method.decl.property.is_some()
                                && !self.is_rewritten_property_read(span)
                            {
                                return Err(Diagnostic::coded_at(
                                    "AU2045",
                                    span,
                                    format!(
                                        "property `{field}` is a computed value, not a method, and cannot be called"
                                    ),
                                )
                                .with_help(format!("read it without parentheses: `.{field}`")));
                            }
                            if method.decl.receiver.is_none() {
                                return Err(Diagnostic::at(
                                    span,
                                    format!(
                                        "associated method `{}` on class `{}` must be called through the class name",
                                        field, class_name
                                    ),
                                ));
                            }
                            let receiver_borrows = self.prepare_method_receiver_borrows(
                                field,
                                method.decl.receiver,
                                object,
                                span,
                                locals,
                            )?;
                            return self
                                .type_check_callable_args_seeded(
                                    &format!("method `{}`", field),
                                    &method.decl.type_params,
                                    &method.decl.params,
                                    &method.signature.param_passings,
                                    &method.signature.params,
                                    &method.signature.return_type,
                                    &method.type_param_bounds,
                                    &method.signature.rng_clone_safe_type_params,
                                    &method.signature.array_equality_safe_type_params,
                                    args,
                                    span,
                                    locals,
                                    expected,
                                    substitutions_from_decl_type_args(
                                        &class_info.decl.type_params,
                                        type_args,
                                    ),
                                    receiver_borrows,
                                    ClosureArgumentPolicy::Reject,
                                )
                                .map(|checked| checked.return_type);
                        }
                    }
                }
                if let Type::Union(union) = &receiver_ty {
                    if field == "clone" {
                        if !args.is_empty() {
                            return Err(Diagnostic::coded_at(
                                "AU2004",
                                span,
                                "`clone` does not take arguments",
                            ));
                        }
                        if self.builtin_duplication_member(&receiver_ty).is_none() {
                            return Err(Diagnostic::coded_at(
                                "AU3007",
                                span,
                                format!(
                                    "cannot clone `{receiver_ty}` because a member does not support cloning"
                                ),
                            )
                            .with_help("clone only unions whose every member is Copy or clones itself"));
                        }
                        return Ok(receiver_ty.clone());
                    }
                    if let Some(resolved) =
                        self.union_trait_method(union, &receiver_ty, field, span)?
                    {
                        self.enforce_rng_clone_obligations_before_method_inference(
                            &format!("method `{}`", field),
                            &resolved.rng_clone_safe_type_params,
                            &resolved.substitutions,
                            &resolved.decl_type_params,
                            span,
                        )?;
                        let receiver_borrows = self.prepare_method_receiver_borrows(
                            field,
                            resolved.receiver,
                            object,
                            span,
                            locals,
                        )?;
                        return self
                            .type_check_callable_args_seeded(
                                &format!("method `{}`", field),
                                &resolved.decl_type_params,
                                &resolved.decl_params,
                                &resolved.param_passings,
                                &resolved.param_types,
                                &resolved.return_type,
                                &resolved.type_param_bounds,
                                &resolved.rng_clone_safe_type_params,
                                &resolved.array_equality_safe_type_params,
                                args,
                                span,
                                locals,
                                expected,
                                resolved.substitutions,
                                receiver_borrows,
                                ClosureArgumentPolicy::Reject,
                            )
                            .map(|checked| checked.return_type);
                    }
                }
                if receiver_ty.is_trait_object() {
                    if let Some(method) = self.trait_object_method(&receiver_ty, field, span)? {
                        if method.decl.receiver == Some(ReceiverKind::BorrowMut) {
                            self.reject_mutable_trait_object_cast(object)?;
                        }
                        let receiver_borrows = self.prepare_method_receiver_borrows(
                            field,
                            method.decl.receiver,
                            object,
                            span,
                            locals,
                        )?;
                        return self
                            .type_check_callable_args_seeded(
                                &format!("method `{}`", field),
                                &method.decl.type_params,
                                &method.decl.params,
                                &method.signature.param_passings,
                                &method.signature.params,
                                &method.signature.return_type,
                                &method.type_param_bounds,
                                &method.signature.rng_clone_safe_type_params,
                                &method.signature.array_equality_safe_type_params,
                                args,
                                span,
                                locals,
                                expected,
                                HashMap::new(),
                                receiver_borrows,
                                ClosureArgumentPolicy::Reject,
                            )
                            .map(|checked| checked.return_type);
                    }
                    return Err(self.trait_object_missing_method(&receiver_ty, field, span));
                }
                if let Type::TypeParam(type_param_name) = &receiver_ty {
                    if let Ok(method) = self.trait_method_from_type_param(type_param_name, field) {
                        self.enforce_resolved_rng_clone_obligations_before_method_inference(
                            &format!("method `{}`", field),
                            &method.rng_clone_safe_types,
                            &method.decl.type_params,
                            span,
                        )?;
                        self.enforce_resolved_array_equality_obligations_before_method_inference(
                            &format!("method `{}`", field),
                            &method.array_equality_safe_types,
                            span,
                        )?;
                        let receiver_borrows = self.prepare_method_receiver_borrows(
                            field,
                            method.decl.receiver,
                            object,
                            span,
                            locals,
                        )?;
                        return self
                            .type_check_callable_args_seeded(
                                &format!("method `{}`", field),
                                &method.decl.type_params,
                                &method.decl.params,
                                &method.signature.param_passings,
                                &method.signature.params,
                                &method.signature.return_type,
                                &method.type_param_bounds,
                                &method.signature.rng_clone_safe_type_params,
                                &method.signature.array_equality_safe_type_params,
                                args,
                                span,
                                locals,
                                expected,
                                HashMap::new(),
                                receiver_borrows,
                                ClosureArgumentPolicy::Reject,
                            )
                            .map(|checked| checked.return_type);
                    }
                }
                if let Some((_trait_impl, method, impl_substitutions)) =
                    self.trait_method_for_concrete_type(&receiver_ty, field, span)?
                {
                    self.enforce_rng_clone_obligations_before_method_inference(
                        &format!("method `{}`", field),
                        &method.signature.rng_clone_safe_type_params,
                        &impl_substitutions,
                        &method.decl.type_params,
                        span,
                    )?;
                    let substituted_params = method
                        .signature
                        .params
                        .iter()
                        .map(|param| substitute_type(param, &impl_substitutions))
                        .collect::<Vec<_>>();
                    let substituted_return_type =
                        substitute_type(&method.signature.return_type, &impl_substitutions);
                    let receiver_borrows = self.prepare_method_receiver_borrows(
                        field,
                        method.decl.receiver,
                        object,
                        span,
                        locals,
                    )?;
                    return self
                        .type_check_callable_args_seeded(
                            &format!("method `{}`", field),
                            &method.decl.type_params,
                            &method.decl.params,
                            &method.signature.param_passings,
                            &substituted_params,
                            &substituted_return_type,
                            &method.type_param_bounds,
                            &method.signature.rng_clone_safe_type_params,
                            &method.signature.array_equality_safe_type_params,
                            args,
                            span,
                            locals,
                            expected,
                            impl_substitutions,
                            receiver_borrows,
                            ClosureArgumentPolicy::Reject,
                        )
                        .map(|checked| checked.return_type);
                }
                if let Ok(Type::Function {
                    params,
                    return_type,
                }) = self.resolve_member_type(&receiver_ty, field, span)
                {
                    if explicit_type_args.is_some() {
                        return Err(Diagnostic::coded_at(
                            "AU2005",
                            span,
                            "function values have a concrete signature and do not take explicit type arguments",
                        ));
                    }
                    let receiver = self
                        .retained_call_place_access(
                            base_callee,
                            &Type::Function {
                                params: params.clone(),
                                return_type: return_type.clone(),
                            },
                            ReceiverKind::Borrow,
                            "callable field",
                        )
                        .into_iter()
                        .collect();
                    return self.type_check_function_value_args_with_receiver(
                        &params,
                        &return_type,
                        args,
                        span,
                        locals,
                        expected,
                        receiver,
                    );
                }
                if let Ok(Type::Callable(callable)) =
                    self.resolve_member_type(&receiver_ty, field, span)
                {
                    if explicit_type_args.is_some() {
                        return Err(Diagnostic::coded_at(
                            "AU2005",
                            span,
                            "packed callable values have a concrete contract and do not take explicit type arguments",
                        ));
                    }
                    match callable.call_kind {
                        ClosureCallKind::Consuming => {
                            self.consume_value_expr(base_callee, locals)?;
                        }
                        ClosureCallKind::MutableRepeatable => {
                            if !self.is_mutable_place(base_callee, locals)? {
                                return Err(Diagnostic::coded_at(
                                    "AU3003",
                                    base_callee.span,
                                    "a Mutable callable field must be called through a mutable place",
                                )
                                .with_help(
                                    "hold the owner in a `mut` local, or take it as a `mut` parameter",
                                ));
                            }
                            self.ensure_mutable_callable_place_unlocked(base_callee, locals)?;
                        }
                        ClosureCallKind::Repeatable => {}
                    }
                    let passing = match callable.call_kind {
                        ClosureCallKind::MutableRepeatable => ReceiverKind::BorrowMut,
                        ClosureCallKind::Repeatable => ReceiverKind::Borrow,
                        ClosureCallKind::Consuming => ReceiverKind::Value,
                    };
                    let receiver = self
                        .retained_call_place_access(
                            base_callee,
                            &Type::Callable(callable.clone()),
                            passing,
                            "callable field",
                        )
                        .into_iter()
                        .collect();
                    return self.type_check_function_value_args_with_receiver(
                        &callable.params,
                        &callable.return_type,
                        args,
                        span,
                        locals,
                        expected,
                        receiver,
                    );
                }
                if is_integer_type(&receiver_ty) {
                    if let Some(method) = aura_core::integer_bits::BitMethod::of(field) {
                        return self.check_bit_method(method, args, span, locals, receiver_ty);
                    }
                }
                match (&receiver_ty, field.as_str()) {
                    (Type::Named(name, type_args), method_name)
                        if type_args.is_empty()
                            && is_integer_type(&receiver_ty)
                            && matches!(
                                method_name,
                                "wrapping_add"
                                    | "wrapping_sub"
                                    | "wrapping_mul"
                                    | "saturating_add"
                                    | "saturating_sub"
                                    | "saturating_mul"
                                    | "wrapping_shl"
                                    | "wrapping_shr"
                                    | "saturating_shl"
                                    | "saturating_shr"
                            ) =>
                    {
                        let builtin = BuiltinMember::resolve(name, method_name)
                            .expect("integer arithmetic method should resolve");
                        let ordered_args = builtin.bind_args(args, span)?;
                        let argument_name =
                            if method_name.ends_with("shl") || method_name.ends_with("shr") {
                                "count"
                            } else {
                                "rhs"
                            };
                        let rhs = self.bound_argument(
                            &ordered_args,
                            0,
                            span,
                            format!("`{method_name}` requires a `{argument_name}` argument"),
                        )?;
                        let actual =
                            self.type_of_expr_hint(&rhs.value, locals, Some(&receiver_ty))?;
                        if actual != receiver_ty {
                            return Err(Diagnostic::coded_at(
                                "AU2002",
                                rhs.span,
                                format!(
                                    "`{method_name}` expects `{receiver_ty}`, found `{actual}`"
                                ),
                            ));
                        }
                        Ok(receiver_ty)
                    }
                    (Type::Named(_name, type_args), "to_float")
                        if type_args.is_empty() && is_integer_type(&receiver_ty) =>
                    {
                        BuiltinMember::IntegerToFloat.bind_args(args, span)?;
                        Ok(Type::named("float64"))
                    }
                    (Type::Named(name, type_args), "to_string")
                        if type_args.is_empty()
                            && (is_numeric_type(&receiver_ty) || name == "bool") =>
                    {
                        BuiltinMember::ScalarToString.bind_args(args, span)?;
                        Ok(Type::named("str"))
                    }
                    (Type::Named(name, type_args), "sqrt")
                        if type_args.is_empty() && name == "float64" =>
                    {
                        BuiltinMember::FloatSqrt.bind_args(args, span)?;
                        Ok(Type::named("float64"))
                    }
                    (Type::Named(name, _), "lookup")
                        if lookup::LookupCollection::is_type_name(name) =>
                    {
                        Err(lookup::lookup_outside_match(span))
                    }
                    // `get` already separates a present `None` value from a
                    // missing key, so a dictionary has no optional getter.
                    (Type::Named(name, _), _) if name == "dict" => Err(Diagnostic::coded_at(
                        "AU2001",
                        span,
                        format!("`{receiver_ty}` has no member `{field}`"),
                    )
                    .with_help(
                        "`get(key)` returns `Lookup.Found(value)` or `Lookup.Missing`, and `key in table` tests presence",
                    )),
                    _ => Err(Diagnostic::at(
                        span,
                        format!("unsupported method call `{}` on `{}`", field, receiver_ty),
                    )),
                }
            }
            _ => {
                if matches!(
                    &base_callee.kind,
                    ExprKind::Name(name) if !locals.contains_key(name)
                ) {
                    return Err(self.unsupported_call_target_diagnostic(callee, span));
                }
                // A packed callable stored in a collection or tuple element is
                // called through a call-scoped shared read of that element;
                // no second owner of the environment is created.
                if let ExprKind::Index { object, index } = &grouped_expr(base_callee).kind {
                    // Probe the container without committing moves; a generic
                    // function name in this position is a specialization, not
                    // an element read, and falls through unchanged.
                    let element = self
                        .type_of_expr_without_move_state(object, locals, None)
                        .ok()
                        .and_then(|ty| match &ty {
                            Type::Tuple(elements) => {
                                let ExprKind::Int(index) = grouped_expr(index).kind else {
                                    return None;
                                };
                                elements.get(usize::try_from(index).ok()?).cloned()
                            }
                            _ => vec_element_type(&ty).cloned().or_else(|| {
                                map_key_value_types(&ty).map(|(_, value)| value.clone())
                            }),
                        });
                    if let Some(Type::Callable(callable)) = element {
                        let object_ty = self.type_of_expr(object, locals)?;
                        if vec_element_type(&object_ty).is_some() {
                            self.check_vec_index_type(index, index.span, locals)?;
                        } else if let Some((key_ty, _)) = map_key_value_types(&object_ty) {
                            let actual_key = self.type_of_expr_hint(index, locals, Some(key_ty))?;
                            if actual_key != *key_ty {
                                return Err(Diagnostic::coded_at(
                                    "AU2002",
                                    index.span,
                                    format!(
                                        "dict index has type `{actual_key}`, expected `{key_ty}`"
                                    ),
                                ));
                            }
                        }
                        match callable.call_kind {
                            ClosureCallKind::Consuming => {
                                return Err(Diagnostic::coded_at(
                                    "AU3001",
                                    base_callee.span,
                                    "a Consuming callable cannot be consumed inside a collection element",
                                )
                                .with_help(
                                    "remove the callable from the collection first, then call the owned value",
                                ));
                            }
                            ClosureCallKind::MutableRepeatable => {
                                if !self.is_mutable_place(object, locals)? {
                                    return Err(Diagnostic::coded_at(
                                        "AU3003",
                                        base_callee.span,
                                        "a Mutable callable element must be called through a mutable collection",
                                    )
                                    .with_help("hold the collection in a `mut` local"));
                                }
                                self.ensure_mutable_callable_place_unlocked(base_callee, locals)?;
                            }
                            ClosureCallKind::Repeatable => {}
                        }
                        let passing = if callable.call_kind == ClosureCallKind::MutableRepeatable {
                            ReceiverKind::BorrowMut
                        } else {
                            ReceiverKind::Borrow
                        };
                        let receiver = self
                            .retained_call_place_access(
                                base_callee,
                                &Type::Callable(callable.clone()),
                                passing,
                                "callable element",
                            )
                            .into_iter()
                            .collect();
                        return self.type_check_function_value_args_with_receiver(
                            &callable.params,
                            &callable.return_type,
                            args,
                            span,
                            locals,
                            expected,
                            receiver,
                        );
                    }
                }
                let callee_ty = self.type_of_curried_callee(base_callee, args, locals, expected)?;
                match callee_ty {
                    Type::Function {
                        params,
                        return_type,
                    } => {
                        let receiver = self
                            .retained_call_place_access(
                                base_callee,
                                &Type::Function {
                                    params: params.clone(),
                                    return_type: return_type.clone(),
                                },
                                ReceiverKind::Borrow,
                                "callable value",
                            )
                            .into_iter()
                            .collect();
                        self.type_check_function_value_args_with_receiver(
                            &params,
                            &return_type,
                            args,
                            span,
                            locals,
                            expected,
                            receiver,
                        )
                    }
                    Type::Callable(callable) => {
                        if explicit_type_args.is_some() {
                            return Err(Diagnostic::coded_at(
                                "AU2005",
                                span,
                                "packed callable values have a concrete contract and do not take explicit type arguments",
                            ));
                        }
                        match callable.call_kind {
                            ClosureCallKind::Consuming => {
                                self.consume_value_expr(base_callee, locals)?;
                            }
                            ClosureCallKind::MutableRepeatable => {
                                if !self.is_mutable_place(base_callee, locals)? {
                                    return Err(Diagnostic::coded_at(
                                        "AU3003",
                                        base_callee.span,
                                        "a Mutable callable must be called through a mutable place",
                                    )
                                    .with_help(
                                        "store the callable in a `mut` local, or take it as a `mut` parameter",
                                    ));
                                }
                                self.ensure_mutable_callable_place_unlocked(base_callee, locals)?;
                            }
                            ClosureCallKind::Repeatable => {}
                        }
                        let passing = match callable.call_kind {
                            ClosureCallKind::MutableRepeatable => ReceiverKind::BorrowMut,
                            ClosureCallKind::Repeatable => ReceiverKind::Borrow,
                            ClosureCallKind::Consuming => ReceiverKind::Value,
                        };
                        let receiver = self
                            .retained_call_place_access(
                                base_callee,
                                &Type::Callable(callable.clone()),
                                passing,
                                "callable value",
                            )
                            .into_iter()
                            .collect();
                        let params = callable.params.clone();
                        let return_type = callable.return_type.clone();
                        self.type_check_function_value_args_with_receiver(
                            &params,
                            &return_type,
                            args,
                            span,
                            locals,
                            expected,
                            receiver,
                        )
                    }
                    Type::Closure {
                        params,
                        return_type,
                        captures,
                        call_kind,
                    } => {
                        if explicit_type_args.is_some() {
                            return Err(Diagnostic::coded_at(
                                "AU2005",
                                span,
                                "closure values have a concrete signature and do not take explicit type arguments",
                            ));
                        }
                        if call_kind == ClosureCallKind::Consuming {
                            self.consume_value_expr(base_callee, locals)?;
                        } else if call_kind == ClosureCallKind::MutableRepeatable {
                            if !grouped_name(base_callee)
                                .and_then(|name| locals.get(name))
                                .is_some_and(|binding| {
                                    binding.local_function
                                        == Some(LocalFunctionBinding::Declaration)
                                })
                                && !self.is_mutable_place(base_callee, locals)?
                            {
                                return Err(Diagnostic::coded_at(
                                    "AU3003",
                                    base_callee.span,
                                    "a mutable-repeatable closure must be called through a mutable closure place",
                                )
                                .with_help("store the closure in a `mut` local before calling it"));
                            }
                            self.ensure_mutable_callable_place_unlocked(base_callee, locals)?;
                        }
                        let passing = match call_kind {
                            ClosureCallKind::MutableRepeatable => ReceiverKind::BorrowMut,
                            ClosureCallKind::Repeatable => ReceiverKind::Borrow,
                            ClosureCallKind::Consuming => ReceiverKind::Value,
                        };
                        let receiver = self
                            .retained_call_place_access(
                                base_callee,
                                &Type::Closure {
                                    params: params.clone(),
                                    return_type: return_type.clone(),
                                    captures,
                                    call_kind,
                                },
                                passing,
                                "closure value",
                            )
                            .into_iter()
                            .collect();
                        self.type_check_function_value_args_with_receiver(
                            &params,
                            &return_type,
                            args,
                            span,
                            locals,
                            expected,
                            receiver,
                        )
                    }
                    _ if matches!(&base_callee.kind, ExprKind::Name(name) if locals.contains_key(name)) =>
                    {
                        if matches!(callee_ty, Type::Union(_)) {
                            if let Some(path) = self.member_access_path(base_callee) {
                                self.reject_stale_narrowing(&path, span, locals)?;
                            }
                        }
                        Err(Diagnostic::at(span, "unsupported call target"))
                    }
                    _ => Err(self.unsupported_call_target_diagnostic(callee, span)),
                }
            }
        }
    }

    fn ensure_mutable_callable_place_unlocked(
        &self,
        callee: &Expr,
        locals: &HashMap<String, LocalBinding>,
    ) -> Result<()> {
        if let Some(place) = self.borrow_call_place(callee) {
            self.ensure_place_mutation_allowed(&place, callee.span, locals)?;
            let through_view = locals
                .get(&place.root)
                .and_then(|binding| binding.view.as_ref())
                .map(|_| place.root.as_str());
            self.ensure_place_not_locked_by_view(&place, through_view, callee.span, locals)?;
        }
        Ok(())
    }

    /// Types the callee of `factory(...)(args)`. When the factory is generic
    /// and its own arguments leave a type parameter unknown, the outer call
    /// fixes it: the returned callable must accept `args` and, with an
    /// expected type, produce it. A decorator factory such as `@retry(3)`
    /// relies on this.
    fn type_of_curried_callee(
        &self,
        callee: &Expr,
        args: &[Argument],
        locals: &mut HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Type> {
        if !matches!(callee.kind, ExprKind::Call { .. }) {
            return self.type_of_expr(callee, locals);
        }
        let before = locals.clone();
        let error = match self.type_of_expr(callee, locals) {
            Err(error) if error.message.starts_with("cannot infer type parameter") => error,
            result => return result,
        };
        *locals = before;
        match self.curried_callee_hint(callee, args, locals, expected)? {
            Some(hint) => self.type_of_expr_hint(callee, locals, Some(&hint)),
            None => Err(error),
        }
    }

    fn curried_callee_hint(
        &self,
        callee: &Expr,
        args: &[Argument],
        locals: &HashMap<String, LocalBinding>,
        expected: Option<&Type>,
    ) -> Result<Option<Type>> {
        let ExprKind::Call {
            callee: factory,
            args: factory_args,
        } = &callee.kind
        else {
            return Ok(None);
        };
        let info = match &factory.kind {
            ExprKind::Name(name) if !locals.contains_key(name) => self.resolve_function_info(name),
            ExprKind::Member { .. } => self
                .qualified_module_item(factory)
                .and_then(|(module, name)| self.module_namespace(&module)?.functions.get(&name)),
            _ => None,
        };
        let Some(info) = info else {
            return Ok(None);
        };
        if info.decl.type_params.is_empty() || args.iter().any(|arg| arg.name.is_some()) {
            return Ok(None);
        }
        let returned = &info.signature.return_type;
        let (params, result) = match returned {
            Type::Callable(callable) => (&callable.params, &callable.return_type),
            Type::Function {
                params,
                return_type,
            } => (params, return_type.as_ref()),
            _ => return Ok(None),
        };
        if params.len() != args.len() {
            return Ok(None);
        }
        let mut substitutions = HashMap::new();
        // The factory's own positional arguments bind what they can; a
        // conflict surfaces when the call is checked with the hint.
        for (param, arg) in info.signature.params.iter().zip(factory_args) {
            if arg.name.is_some() {
                break;
            }
            if let Ok(actual) = self.type_of_expr_without_move_state(&arg.value, locals, None) {
                let _ = unify_type_pattern(param, &actual, &mut substitutions);
            }
        }
        for (param, arg) in params.iter().zip(args) {
            let Ok(actual) = self.type_of_expr_without_move_state(&arg.value, locals, None) else {
                return Ok(None);
            };
            // The returned callable's passing modes are part of its pattern,
            // so a mismatch here is the call's real error.
            unify_type_pattern(&param.ty, &actual, &mut substitutions).map_err(|error| {
                Diagnostic::coded_at(
                    "AU2002",
                    arg.span,
                    format!(
                        "the callable `{}(...)` returns cannot take this argument: {}",
                        info.decl.name, error.message
                    ),
                )
            })?;
        }
        if let Some(expected) = expected {
            if unify_type_pattern(result, expected, &mut substitutions).is_err() {
                return Ok(None);
            }
        }
        Ok(info
            .decl
            .type_params
            .iter()
            .all(|param| substitutions.contains_key(param))
            .then(|| substitute_type(returned, &substitutions)))
    }

    fn resolve_member_type(
        &self,
        object_ty: &Type,
        field: &str,
        span: crate::diag::Span,
    ) -> Result<Type> {
        let (name, args) = match object_ty {
            Type::Union(_) => {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "cannot access field `{field}` on union `{object_ty}` without narrowing"
                    ),
                ))
            }
            Type::Module(path) => {
                let namespace = self.module_namespace(path).ok_or_else(|| {
                    Diagnostic::at(span, format!("unknown module namespace `{}`", path))
                })?;
                if let Some(child) = namespace.modules.get(field) {
                    return Ok(Type::Module(child.path.clone()));
                }
                if let Some(constant) = namespace.constants.get(field) {
                    return Ok(constant.ty.clone());
                }
                if namespace.functions.contains_key(field) {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "function `{}` from module `{}` must be called with `(...)`",
                            field, path
                        ),
                    ));
                }
                if namespace.extern_functions.contains_key(field) {
                    return Err(Diagnostic::coded_at(
                        "AU2999",
                        span,
                        format!(
                            "extern function `{}` from module `{}` is direct-call-only",
                            field, path
                        ),
                    )
                    .with_help(format!("call `{path}.{field}(...)` synchronously")));
                }
                if namespace.classes.contains_key(field) {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "class `{}` from module `{}` must be constructed with `(...)`",
                            field, path
                        ),
                    ));
                }
                if namespace.opaque_handles.contains_key(field) {
                    return Err(Diagnostic::coded_at(
                        "AU2005",
                        span,
                        format!(
                            "opaque FFI handle type `{}` from module `{}` is not a value",
                            field, path
                        ),
                    ));
                }
                if let Some(enum_info) = namespace.enums.get(field) {
                    return Ok(Type::Named(
                        self.module_enum_type_name(path, enum_info),
                        Vec::new(),
                    ));
                }
                crate::hardware::check_missing_member(&namespace.path, field, span)?;
                return Err(Diagnostic::at(
                    span,
                    format!("module `{}` has no member `{}`", path, field),
                ));
            }
            Type::Named(name, args) => (name, args),
            Type::TypeParam(type_param_name) => {
                // A bound's method is only callable here. Reading it as a
                // member would let its result type pose as a field that no
                // substituted class carries, which both backends then trap on.
                return match self.trait_method_from_type_param(type_param_name, field) {
                    Ok(_) => Err(Diagnostic::coded_at(
                        "AU2005",
                        span,
                        format!(
                            "`{field}` is a method of the `{type_param_name}` bound and is not a field; call it as `{field}(...)` (bound method values on type parameters are not supported in this language version)"
                        ),
                    )),
                    Err(_) => Err(Diagnostic::at(
                        span,
                        format!("cannot access field `{}` on `{}`", field, object_ty),
                    )),
                };
            }
            Type::Function { .. }
            | Type::Closure { .. }
            | Type::Callable(_)
            | Type::ReturnedView(_)
            | Type::Tuple(_)
            | Type::Unit => {
                return Err(Diagnostic::at(
                    span,
                    format!("cannot access field `{}` on `{}`", field, object_ty),
                ));
            }
        };

        if let Some(variant_payloads) = self.builtin_enum_variant_payload(object_ty, name, field) {
            return match variant_payloads.is_empty() {
                false => Err(Diagnostic::at(
                    span,
                    format!("variant `{}` of enum `{}` requires a payload", field, name),
                )),
                true => Ok(object_ty.clone()),
            };
        }

        if BuiltinMember::resolve(name, field).is_some() {
            return Err(Diagnostic::at(
                span,
                format!(
                    "method `{}` on `{}` must be called with `(...)`",
                    field, object_ty
                ),
            ));
        }

        if object_ty.is_trait_object() {
            return Err(self.trait_object_missing_field(object_ty, field, span));
        }

        let Some(class_info) = self.resolve_class_info(name) else {
            return Err(Diagnostic::at(
                span,
                format!("type `{}` has no field `{}`", name, field),
            ));
        };
        let substitutions = substitutions_from_decl_type_args(&class_info.decl.type_params, args);
        if let Some(field_info) = class_info.fields.get(field) {
            if self.is_external_module(&class_info.module_name) && !field_info.public {
                return Err(Diagnostic::at(
                    span,
                    format!("field `{}` is private on `{}`", field, class_info.decl.name),
                ));
            }
            let field_ty = substitute_type(&field_info.ty, &substitutions);
            return Ok(field_ty.clone());
        }
        if let Some(method) = class_info.methods.get(field) {
            // A property resolves to its result type. Only a member
            // expression records the read site (see `type_of_expr`), because
            // place-path walks pass the span of a larger expression.
            if method.decl.property.is_some() {
                if let Some(getter) = self.property_getter(object_ty, field) {
                    return Ok(getter.result);
                }
            }
            if self.is_external_module(&class_info.module_name) && !method.decl.public {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "method `{}` is private on `{}`",
                        field, class_info.decl.name
                    ),
                ));
            }
            return Err(Diagnostic::coded_at(
                "AU2005",
                span,
                format!(
                    "method `{field}` on `{object_ty}` cannot be used as a field; call `.{field}(...)` or bind it as a method value"
                ),
            ));
        }
        if self
            .trait_method_for_concrete_type(object_ty, field, span)?
            .is_some()
        {
            return Err(Diagnostic::coded_at(
                "AU2005",
                span,
                format!(
                    "trait method `{field}` on `{object_ty}` cannot be used as a field; call `.{field}(...)` or bind it as a method value"
                ),
            ));
        }
        Err(Diagnostic::at(
            span,
            format!("class `{}` has no field `{}`", name, field),
        ))
    }

    fn resolve_member_target_type(
        &self,
        object: &Expr,
        field: &str,
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        if let Some(cell) = self.imported_state(object, field) {
            return Ok(cell.ty.clone());
        }
        let object_ty = self.type_of_member_object_expr(object, locals)?;
        self.resolve_member_type(&object_ty, field, span)
    }

    fn builtin_payload_free_variant(enum_name: &str, variant_name: &str) -> bool {
        matches!(
            (enum_name, variant_name),
            ("Lookup", "Missing")
                | ("Poll", "Unavailable")
                | ("QueueReceive", "Closed" | "TimedOut" | "Cancelled")
                | ("TaskResult", "TimedOut" | "Cancelled")
                | ("WaitAny", "TimedOut" | "Cancelled")
                | ("WaitAll", "TimedOut" | "Cancelled")
                | ("SelectOutcome", "Cancelled")
        )
    }

    fn is_payload_free_variant_expr(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Group(inner) | ExprKind::Specialize { expr: inner, .. } => {
                self.is_payload_free_variant_expr(inner)
            }
            ExprKind::Member { object, field } => {
                let base_object = match &object.kind {
                    ExprKind::Specialize { expr, .. } => &**expr,
                    _ => &**object,
                };
                if let ExprKind::Name(enum_name) = &base_object.kind {
                    if Self::builtin_payload_free_variant(enum_name, field) {
                        return true;
                    }
                    if let Some(enum_info) = self.resolve_enum_info(enum_name) {
                        return enum_info
                            .variants
                            .get(field)
                            .is_some_and(|variant| variant.payloads.is_empty());
                    }
                }
                if let Some((module_path, enum_name)) = self.qualified_module_item(object) {
                    if let Some(namespace) = self.module_namespace(&module_path) {
                        return namespace
                            .enums
                            .get(&enum_name)
                            .and_then(|enum_info| enum_info.variants.get(field))
                            .is_some_and(|variant| variant.payloads.is_empty());
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn is_builtin_enum_name(name: &str) -> bool {
        matches!(
            name,
            "Lookup"
                | "Poll"
                | "Result"
                | "SendError"
                | "QueueReceive"
                | "TaskResult"
                | "WaitAny"
                | "WaitAll"
                | "SelectOutcome"
        )
    }

    fn is_enum_constructor_object(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Group(inner) | ExprKind::Specialize { expr: inner, .. } => {
                self.is_enum_constructor_object(inner)
            }
            ExprKind::Name(name) => {
                Self::is_builtin_enum_name(name) || self.resolve_enum_info(name).is_some()
            }
            _ => self
                .qualified_module_item(expr)
                .and_then(|(module_path, enum_name)| {
                    self.module_namespace(&module_path)
                        .and_then(|namespace| namespace.enums.get(&enum_name))
                })
                .is_some(),
        }
    }

    fn newly_moved_places(
        &self,
        before: &HashMap<String, LocalBinding>,
        after: &HashMap<String, LocalBinding>,
    ) -> Vec<PlacePath> {
        let mut moved = Vec::new();
        for (name, current) in after {
            let previous = before.get(name);
            let previously_moved = previous.map(|binding| binding.moved).unwrap_or(false);
            if current.moved && !previously_moved {
                moved.push(PlacePath::root(name.clone()));
            }
            let previous_fields = previous
                .map(|binding| binding.moved_fields.clone())
                .unwrap_or_default();
            for field in current
                .moved_fields
                .keys()
                .filter(|field| !previous_fields.contains_key(*field))
            {
                moved.push(PlacePath {
                    root: name.clone(),
                    projections: field.clone(),
                });
            }
        }
        moved
    }

    fn newly_moved_place_accesses(
        &self,
        before: &HashMap<String, LocalBinding>,
        after: &HashMap<String, LocalBinding>,
        label: &str,
        fallback_span: crate::diag::Span,
    ) -> Vec<BorrowedCallPlace> {
        self.newly_moved_places(before, after)
            .into_iter()
            .map(|path| {
                let origin_span = after
                    .get(&path.root)
                    .and_then(|binding| {
                        if path.is_root() {
                            binding.moved_at
                        } else {
                            binding.moved_fields.get(&path.projections).copied()
                        }
                    })
                    .unwrap_or(fallback_span);
                BorrowedCallPlace {
                    path,
                    passing: ReceiverKind::Value,
                    param_name: label.to_string(),
                    origin_span,
                }
            })
            .collect()
    }

    /// A mutating list or dictionary method whose receiver is a local, a
    /// grouped place, or a field path of a local (`values`, `(values)`,
    /// `box.values`). Such a call is a collection operation rather than a
    /// read of the whole collection. A receiver with a moved part keeps the
    /// ordinary read, which reports the move.
    fn is_collection_mutation_receiver(
        &self,
        object: &Expr,
        method: &str,
        locals: &HashMap<String, LocalBinding>,
    ) -> bool {
        fn field_place_root(expr: &Expr) -> Option<&str> {
            match &expr.kind {
                ExprKind::Name(name) => Some(name),
                ExprKind::Group(inner) => field_place_root(inner),
                ExprKind::Member { object, .. } => field_place_root(object),
                _ => None,
            }
        }
        let Some(root) = field_place_root(object) else {
            return false;
        };
        let Some(binding) = locals.get(root) else {
            return false;
        };
        let Some(path) = self.member_access_path(object) else {
            return false;
        };
        if binding.moved || Self::field_path_is_moved(binding, &path.projections) {
            return false;
        }
        // Each union along the path, and the receiver itself, reads as the
        // member a live fact proves.
        let mut ty = binding.ty.clone();
        for (depth, projection) in path.projections.0.iter().enumerate() {
            let PlaceProjection::Field(field) = projection else {
                return false;
            };
            let prefix = PlacePath {
                root: path.root.clone(),
                projections: ProjectionPath(path.projections.0[..depth].to_vec()),
            };
            if let Some(member) = Self::proven_member_at(&prefix, locals) {
                ty = member;
            }
            let Ok(next) = self.resolve_member_type(&ty, field, object.span) else {
                return false;
            };
            ty = next;
        }
        if let Some(member) = Self::proven_member_at(&path, locals) {
            ty = member;
        }
        matches!(&ty, Type::Named(collection, args)
            if (collection == "Span" && args.len() == 1
                && matches!(method, "reverse" | "sort" | "swap" | "fill"))
            || (collection == "list" && args.len() == 1
                && matches!(method, "append" | "insert" | "extend" | "pop"
                    | "remove" | "clear" | "reverse" | "sort" | "set" | "swap"
                    | "reserve"))
            || (collection == "dict" && args.len() == 2
                && matches!(method, "set" | "remove" | "clear" | "update"
                    | "reserve")))
    }

    fn field_path_is_moved(binding: &LocalBinding, path: &ProjectionPath) -> bool {
        binding
            .moved_fields
            .keys()
            .any(|moved_path| moved_path.overlaps(path))
    }

    fn moved_field_origin(
        binding: &LocalBinding,
        path: &ProjectionPath,
    ) -> Option<crate::diag::Span> {
        binding
            .moved_fields
            .iter()
            .find(|(moved_path, _)| moved_path.overlaps(path))
            .map(|(_, span)| *span)
    }

    fn clear_moved_field_path(binding: &mut LocalBinding, path: &ProjectionPath) {
        binding
            .moved_fields
            .retain(|moved_path, _| !moved_path.is_descendant_of_or_equal(path));
    }

    /// The type a member or tuple-position object reads as: the single
    /// member a live `is None` fact proves for its stable place, or else its
    /// declared type. A narrowed read is recorded so the lowering projects
    /// the proven payload before the following field or position.
    fn narrowed_member_object_type(
        &self,
        expr: &Expr,
        declared: Type,
        locals: &HashMap<String, LocalBinding>,
    ) -> Type {
        if !matches!(declared, Type::Union(_)) {
            return declared;
        }
        let Some(member) = self
            .narrowable_place(expr)
            .and_then(|path| Self::proven_member_at(&path, locals))
        else {
            return declared;
        };
        self.record_narrowed_read(expr.span, narrowed_read_place(expr), &declared, &member);
        member
    }

    fn type_of_member_object_expr(
        &self,
        expr: &Expr,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        match &expr.kind {
            ExprKind::Name(name) => {
                let binding = locals.get(name).ok_or_else(|| {
                    Diagnostic::at(expr.span, format!("unknown name `{}`", name))
                        .with_pending_fix(crate::diag::PendingFix::Name(name.clone(), None))
                })?;
                self.ensure_pattern_binding_not_stale(name, expr.span, binding)?;
                if binding.moved {
                    return Err(self.moved_value_diagnostic(name, expr.span, binding));
                }
                let declared = binding.ty.clone();
                Ok(self.narrowed_member_object_type(expr, declared, locals))
            }
            // A conversion to a trait object is a value of the trait
            // object type, not the place it converts.
            ExprKind::Cast { ty, .. } if ty.as_trait_object().is_some() => {
                self.type_of_expr(expr, locals)
            }
            ExprKind::Group(inner)
            | ExprKind::Cast { expr: inner, .. }
            | ExprKind::Specialize { expr: inner, .. } => {
                self.type_of_member_object_expr(inner, locals)
            }
            ExprKind::Member { object, field } => {
                let object_ty = self.type_of_member_object_expr(object, locals)?;
                if matches!(object_ty, Type::Union(_)) {
                    if let Some(path) = self.member_access_path(object) {
                        self.reject_stale_narrowing(&path, expr.span, locals)?;
                    }
                }
                if let Some(property) = self.property_read_type(&object_ty, field, expr.span)? {
                    return Ok(property);
                }
                let member_ty = self.resolve_member_type(&object_ty, field, expr.span)?;
                Ok(self.narrowed_member_object_type(expr, member_ty, locals))
            }
            ExprKind::Index { object, index } => {
                let object_ty = self.type_of_member_object_expr(object, locals)?;
                if let Type::Tuple(elements) = object_ty {
                    let ExprKind::Int(value) = index.kind else {
                        return self.type_of_expr(expr, locals);
                    };
                    let index = usize::try_from(value).map_err(|_| {
                        Diagnostic::coded_at(
                            "AU3004",
                            index.span,
                            "invalid tuple projection position",
                        )
                    })?;
                    let element = elements.get(index).cloned().ok_or_else(|| {
                        Diagnostic::coded_at(
                            "AU3004",
                            expr.span,
                            format!("tuple has no position {index}"),
                        )
                    })?;
                    Ok(self.narrowed_member_object_type(expr, element, locals))
                } else if vec_element_type(&object_ty).is_some()
                    || map_key_value_types(&object_ty).is_some()
                {
                    // `items[i].field`: the element or entry is a place read
                    // here, never a copy of the selected value (ADR-0061,
                    // 2026-09-21 section, contextual reads).
                    let previous = self.index_place_read.replace(Some(expr.span));
                    let result = self.type_of_expr(expr, locals);
                    self.index_place_read.set(previous);
                    result
                } else {
                    self.type_of_expr(expr, locals)
                }
            }
            _ => self.type_of_expr(expr, locals),
        }
    }

    fn enum_variants_for_type(&self, ty: &Type) -> Option<Vec<(String, Vec<Type>)>> {
        if let Some(variants) = builtin_enum_variants(ty) {
            return Some(variants);
        }
        match ty {
            Type::Named(name, args) => self.resolve_enum_info(name).map(|enum_info| {
                let substitutions =
                    substitutions_from_decl_type_args(&enum_info.decl.type_params, args);
                enum_info
                    .decl
                    .variants
                    .iter()
                    .map(|variant| {
                        (
                            variant.name.clone(),
                            enum_info
                                .variants
                                .get(&variant.name)
                                .map(|info| {
                                    info.payloads
                                        .iter()
                                        .map(|payload| substitute_type(&payload.ty, &substitutions))
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default(),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
            _ => None,
        }
    }

    fn builtin_enum_variant_payload(
        &self,
        expected: &Type,
        enum_name: &str,
        variant_name: &str,
    ) -> Option<Vec<Type>> {
        let Type::Named(expected_name, args) = expected else {
            return None;
        };
        if expected_name != enum_name {
            return None;
        }
        match (enum_name, variant_name, args.as_slice()) {
            ("Lookup", "Found", [inner]) => Some(vec![inner.clone()]),
            ("Lookup", "Missing", [_]) => Some(Vec::new()),
            ("Poll", "Ready", [inner]) => Some(vec![inner.clone()]),
            ("Poll", "Unavailable", [_]) => Some(Vec::new()),
            ("Result", "Ok", [ok, _err]) => Some(vec![ok.clone()]),
            ("Result", "Err", [_ok, err]) => Some(vec![err.clone()]),
            ("SendError", "Closed" | "Cancelled" | "TimedOut" | "Full", [value]) => {
                Some(vec![value.clone()])
            }
            ("QueueReceive", "Item", [value]) => Some(vec![value.clone()]),
            ("QueueReceive", "Closed" | "TimedOut" | "Cancelled", [_]) => Some(Vec::new()),
            ("TaskResult", "Ready", [value]) => Some(vec![value.clone()]),
            ("TaskResult", "Error", [_]) => Some(vec![Type::named("str")]),
            ("TaskResult", "TimedOut" | "Cancelled", [_]) => Some(Vec::new()),
            ("WaitAny", "Ready", [value]) => Some(vec![Type::named("int64"), value.clone()]),
            ("WaitAny", "Error", [_]) => Some(vec![Type::named("int64"), Type::named("str")]),
            ("WaitAny", "TimedOut" | "Cancelled", [_]) => Some(Vec::new()),
            ("WaitAll", "Ready", [values]) => Some(vec![values.clone()]),
            ("WaitAll", "Error", [_]) => Some(vec![Type::named("int64"), Type::named("str")]),
            ("WaitAll", "TimedOut" | "Cancelled", [_]) => Some(Vec::new()),
            ("SelectOutcome", "Queue", [queue, _]) => Some(vec![
                Type::named("int64"),
                Type::Named("QueueReceive".to_string(), vec![queue.clone()]),
            ]),
            ("SelectOutcome", "Task", [_, task]) => Some(vec![
                Type::named("int64"),
                Type::Named("TaskResult".to_string(), vec![task.clone()]),
            ]),
            ("SelectOutcome", "Deadline", [_, _]) => Some(vec![Type::named("int64")]),
            ("SelectOutcome", "Cancelled", [_, _]) => Some(Vec::new()),
            _ => None,
        }
    }

    fn explicit_builtin_type(
        &self,
        name: &str,
        explicit_args: &[Type],
        span: crate::diag::Span,
    ) -> Result<Type> {
        let expected_len = match name {
            "Lookup" => 1,
            "Poll" => 1,
            "Result" => 2,
            "SendError" => 1,
            "QueueReceive" => 1,
            "TaskResult" => 1,
            "WaitAny" => 1,
            "WaitAll" => 1,
            "SelectOutcome" => 2,
            _ => return Err(Diagnostic::at(span, format!("unknown name `{}`", name))),
        };
        if explicit_args.len() != expected_len {
            return Err(Diagnostic::at(
                span,
                format!(
                    "enum `{}` expects {} type argument{}, found {}",
                    name,
                    expected_len,
                    if expected_len == 1 { "" } else { "s" },
                    explicit_args.len()
                ),
            ));
        }
        Ok(Type::Named(name.to_string(), explicit_args.to_vec()))
    }

    fn expr_can_use_partial_expected_hint(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Member { object, .. } => self.is_builtin_enum_constructor_expr(object),
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Member { object, .. } => self.is_builtin_enum_constructor_expr(object),
                _ => false,
            },
            ExprKind::Group(inner) => self.expr_can_use_partial_expected_hint(inner),
            _ => false,
        }
    }

    fn is_builtin_enum_constructor_expr(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Name(name) => matches!(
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
            ),
            ExprKind::Specialize { expr, .. } => self.is_builtin_enum_constructor_expr(expr),
            ExprKind::Group(inner) => self.is_builtin_enum_constructor_expr(inner),
            _ => false,
        }
    }

    fn is_builtin_enum_variant_name(&self, name: &str) -> bool {
        matches!(
            name,
            "Found"
                | "Missing"
                | "Unavailable"
                | "Ok"
                | "Err"
                | "Closed"
                | "Cancelled"
                | "TimedOut"
                | "Full"
                | "Item"
                | "Ready"
        )
    }

    fn type_check_builtin_enum_variant_constructor(
        &self,
        enum_name: &str,
        variant_name: &str,
        enum_ty: &Type,
        args: &[Argument],
        span: crate::diag::Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        let Some(variant_payload) =
            self.builtin_enum_variant_payload(enum_ty, enum_name, variant_name)
        else {
            return Err(Diagnostic::at(
                span,
                format!("enum `{}` has no variant `{}`", enum_name, variant_name),
            ));
        };
        if variant_payload.is_empty() {
            if !args.is_empty() {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "variant `{}` of enum `{}` does not take a payload",
                        variant_name, enum_name
                    ),
                ));
            }
        } else {
            if args.len() != variant_payload.len() {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "variant `{}` of enum `{}` expects {} payload argument{}, found {}",
                        variant_name,
                        enum_name,
                        variant_payload.len(),
                        if variant_payload.len() == 1 { "" } else { "s" },
                        args.len()
                    ),
                ));
            }
            for (payload_ty, argument) in variant_payload.iter().zip(args) {
                self.reject_owned_view_value(&argument.value, locals, "an enum payload")?;
                let actual = self.type_of_expr_hint(&argument.value, locals, Some(payload_ty))?;
                if actual != *payload_ty {
                    return Err(Diagnostic::at(
                        argument.span,
                        format!(
                            "variant `{}` of enum `{}` expects `{}`, found `{}`",
                            variant_name, enum_name, payload_ty, actual
                        ),
                    ));
                }
                if type_contains_loan_closure(&actual) {
                    return Err(Diagnostic::coded_at(
                        "AU3010",
                        argument.value.span,
                        "a closure containing a live view cannot be stored in an enum payload",
                    ));
                }
                self.consume_value_expr(&argument.value, locals)?;
            }
        }
        Ok(enum_ty.clone())
    }

    fn variant_payload_argument<'b>(
        &self,
        args: &'b [Argument],
        span: crate::diag::Span,
        variant_name: &str,
        enum_name: &str,
    ) -> Result<&'b Argument> {
        if args.len() != 1 {
            return Err(Diagnostic::at(
                span,
                format!(
                    "variant `{}` of enum `{}` expects exactly one payload argument",
                    variant_name, enum_name
                ),
            ));
        }
        if let Some(name) = args[0].name.as_deref() {
            if name != "value" {
                return Err(Diagnostic::at(
                    args[0].span,
                    format!(
                        "variant `{}` of enum `{}` only accepts the keyword `value=`",
                        variant_name, enum_name
                    ),
                ));
            }
        }
        Ok(&args[0])
    }

    fn variant_payload_arguments<'b>(
        &self,
        args: &'b [Argument],
        span: crate::diag::Span,
        variant_name: &str,
        enum_name: &str,
        payloads: &[EnumPayloadFieldInfo],
        named_payloads: bool,
    ) -> Result<Vec<&'b Argument>> {
        if payloads.is_empty() {
            if !args.is_empty() {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "variant `{}` of enum `{}` does not take a payload",
                        variant_name, enum_name
                    ),
                ));
            }
            return Ok(Vec::new());
        }

        let uses_named_args = args.iter().any(|argument| argument.name.is_some());
        if uses_named_args {
            if payloads.len() == 1 && !named_payloads {
                let argument =
                    self.variant_payload_argument(args, span, variant_name, enum_name)?;
                return Ok(vec![argument]);
            }
            if !named_payloads {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "variant `{}` of enum `{}` uses positional payloads and cannot be constructed with named arguments",
                        variant_name, enum_name
                    ),
                ));
            }
            let payload_names = payloads
                .iter()
                .map(|payload| {
                    payload.name.as_deref().ok_or_else(|| {
                        Diagnostic::at(
                            span,
                            format!(
                                "internal error: named enum payload metadata for `{}.{}` is missing its field name",
                                enum_name, variant_name
                            ),
                        )
                    })
                })
                .collect::<Result<BTreeSet<_>>>()?;
            if args.len() > payloads.len() {
                if let Some(extra) = args
                    .iter()
                    .filter_map(|argument| argument.name.as_deref())
                    .find(|name| !payload_names.contains(name))
                {
                    return Err(Diagnostic::at(
                        span,
                        format!(
                            "variant `{}` of enum `{}` has no payload named `{}`",
                            variant_name, enum_name, extra
                        ),
                    ));
                }
            }
            if args.len() != payloads.len() {
                return Err(Diagnostic::at(
                    span,
                    format!(
                        "variant `{}` of enum `{}` expects {} payload argument{}, found {}",
                        variant_name,
                        enum_name,
                        payloads.len(),
                        if payloads.len() == 1 { "" } else { "s" },
                        args.len()
                    ),
                ));
            }
            let mut ordered = Vec::with_capacity(payloads.len());
            for payload in payloads {
                let payload_name = payload.name.as_deref().expect(
                    "named enum payload metadata should have been validated before ordering",
                );
                let argument = args
                    .iter()
                    .find(|argument| argument.name.as_deref() == Some(payload_name))
                    .ok_or_else(|| {
                        Diagnostic::at(
                            span,
                            format!(
                                "variant `{}` of enum `{}` is missing payload argument `{}`",
                                variant_name, enum_name, payload_name
                            ),
                        )
                    })?;
                ordered.push(argument);
            }
            return Ok(ordered);
        }

        if args.len() != payloads.len() {
            return Err(Diagnostic::at(
                span,
                format!(
                    "variant `{}` of enum `{}` expects {} payload argument{}, found {}",
                    variant_name,
                    enum_name,
                    payloads.len(),
                    if payloads.len() == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
        }
        Ok(args.iter().collect())
    }
}

#[cfg(test)]
#[path = "sema_tests.rs"]
mod tests;

fn type_mentions_type_param(ty: &Type, name: &str) -> bool {
    match ty {
        Type::TypeParam(param) => param == name,
        Type::Named(_, args) => args.iter().any(|arg| type_mentions_type_param(arg, name)),
        Type::Tuple(elements) => elements
            .iter()
            .any(|element| type_mentions_type_param(element, name)),
        Type::Union(union) => union
            .members
            .iter()
            .any(|member| type_mentions_type_param(member, name)),
        _ => false,
    }
}

/// Whether a compound assignment on an index of `object_ty` borrows the key
/// instead of moving it: a dict whose key is `str` or `bytes`.
/// A `Result` that an expression statement drops would hide its error, so
/// the statement must use it, or discard it on purpose with `_ = ...`.
fn reject_unused_result(expr: &Expr, ty: &Type) -> Result<()> {
    match ty {
        Type::Named(name, args) if name == "Result" && args.len() == 2 => {
            Err(Diagnostic::coded_at(
                "AU2018",
                expr.span,
                format!("this `{ty}` is never used, so an error would go unnoticed"),
            )
            .with_help("handle it with `match` or `try`, or discard it on purpose with `_ = ...`"))
        }
        _ => Ok(()),
    }
}

pub(crate) fn compound_index_borrows_key(object_ty: &Type) -> bool {
    matches!(
        map_key_value_types(object_ty),
        Some((Type::Named(name, args), _)) if args.is_empty() && matches!(name.as_str(), "str" | "bytes")
    )
}

/// Whether `stmt` is `ghost` code: a `ghost` local's assignment, or an
/// `assert` that reads one.
fn is_ghost_stmt(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Assign(AssignStmt {
            target: AssignTarget::Name(name),
            ..
        }) => crate::parser::is_ghost_name(name),
        Stmt::Assert(assert_stmt) => {
            assert_stmt.proof_only || crate::parser::mentions_ghost(&assert_stmt.condition)
        }
        _ => false,
    }
}

/// Allows `spec def` references until dropped.
struct SpecScope {
    in_spec: Rc<std::cell::Cell<bool>>,
    outer: bool,
}

impl SpecScope {
    fn enter(in_spec: &Rc<std::cell::Cell<bool>>) -> Self {
        Self {
            in_spec: in_spec.clone(),
            outer: in_spec.replace(true),
        }
    }
}

impl Drop for SpecScope {
    fn drop(&mut self) {
        self.in_spec.set(self.outer);
    }
}

/// Whether a closure type captures a shared or mutable loan.
/// The error for a sort given both a `key` and a `compare` function.
fn both_key_and_compare(span: crate::diag::Span) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2231",
        span,
        "a sort takes a `key` or a `compare` function, not both",
    )
    .with_help("fold the key into the comparison, or drop `compare` and sort by the key")
}

pub(super) fn closure_holds_loan(ty: &Type) -> bool {
    matches!(ty, Type::Closure { captures, .. } if captures.iter().any(|capture| matches!(
        capture.mode,
        ClosureCaptureMode::SharedView | ClosureCaptureMode::MutableView
    )))
}
