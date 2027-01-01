use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use crate::ast::{
    Argument, ClassDecl, ConstantDecl, EnumDecl, EnumPayloadFieldDecl, EnumVariantDecl, Expr,
    ExprKind, FunctionDecl, Param, ParamMode, ReceiverKind, TypeRef,
};
use crate::diag::{Diagnostic, Result, Span};
use crate::sema::{
    resolve_param_passing, ClassInfo, EnumInfo, EnumPayloadFieldInfo, EnumVariantInfo,
    FunctionInfo, FunctionParamContract, FunctionSignature, ImportedBinding, ModuleNamespace, Type,
};

#[path = "builtin_modules_build.rs"]
mod build;
#[path = "builtin_modules_zstd.rs"]
mod zstd;

#[path = "builtin_modules_crypto.rs"]
mod crypto;

#[path = "builtin_modules_data_formats.rs"]
pub(crate) mod data_formats;
#[path = "builtin_modules_http_extras.rs"]
pub(crate) mod http_extras;

fn builtin_span() -> Span {
    Span::new(1, 1)
}

fn type_ref(name: &str, args: Vec<TypeRef>) -> TypeRef {
    TypeRef::named(name, args, false, builtin_span())
}

/// The canonical optional spelling `inner | None` for a builtin signature.
fn optional_type_ref(inner: TypeRef) -> TypeRef {
    TypeRef::union(vec![inner, type_ref("None", Vec::new())], builtin_span())
}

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

fn lower_type_ref(type_ref: &TypeRef) -> Type {
    lower_type_ref_with_type_params(type_ref, None)
}

fn lower_generic_type_ref(type_ref: &TypeRef, type_params: &BTreeSet<String>) -> Type {
    lower_type_ref_with_type_params(type_ref, Some(type_params))
}

fn lower_type_ref_with_type_params(
    type_ref: &TypeRef,
    type_params: Option<&BTreeSet<String>>,
) -> Type {
    match &type_ref.kind {
        crate::ast::TypeRefKind::Union(members) => Type::normalize_union(
            members
                .iter()
                .map(|member| lower_type_ref_with_type_params(member, type_params))
                .collect(),
            "<builtin>",
            &BTreeMap::new(),
        )
        .expect("builtin union declarations have bounded normalized types"),
        crate::ast::TypeRefKind::Callable {
            task,
            call_kind,
            signature,
        } => lower_callable_type_ref(*task, *call_kind, lower_type_ref(signature)),
        crate::ast::TypeRefKind::Tuple(elements) => Type::Tuple(
            elements
                .iter()
                .map(|element| lower_type_ref_with_type_params(element, type_params))
                .collect(),
        ),
        crate::ast::TypeRefKind::Named { name, args } if name == "None" => Type::Unit,
        crate::ast::TypeRefKind::Named { name, args }
            if args.is_empty()
                && matches!(type_params, Some(type_params) if type_params.contains(name)) =>
        {
            Type::TypeParam(name.clone())
        }
        crate::ast::TypeRefKind::Named { name, args } => Type::Named(
            if name == "int" {
                "int64".to_string()
            } else {
                name.clone()
            },
            args.iter()
                .map(|arg| lower_type_ref_with_type_params(arg, type_params))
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
                    ty: lower_type_ref_with_type_params(&param.ty, type_params),
                    passing: resolve_param_passing(param.mode),
                    has_default: param.has_default,
                })
                .collect::<Vec<_>>();
            let return_type = crate::sema::wrap_returned_view(
                &params,
                lower_type_ref_with_type_params(return_type, type_params),
                view_return.as_ref(),
            );
            Type::Function {
                params,
                return_type: Box::new(return_type),
            }
        }
    }
}

fn value_param(name: &str, ty: TypeRef) -> Param {
    Param {
        keyword_only: false,
        name: name.to_string(),
        mode: ParamMode::Default,
        ty,
        default: None,
        span: builtin_span(),
    }
}

fn value_param_with_default(name: &str, ty: TypeRef, default: Expr) -> Param {
    Param {
        keyword_only: false,
        name: name.to_string(),
        mode: ParamMode::Default,
        ty,
        default: Some(default),
        span: builtin_span(),
    }
}

fn borrow_param(name: &str, ty: TypeRef) -> Param {
    Param {
        keyword_only: false,
        name: name.to_string(),
        mode: ParamMode::Default,
        ty,
        default: None,
        span: builtin_span(),
    }
}

fn own_param(name: &str, ty: TypeRef) -> Param {
    Param {
        keyword_only: false,
        name: name.to_string(),
        mode: ParamMode::Own,
        ty,
        default: None,
        span: builtin_span(),
    }
}

fn name_expr(name: &str) -> Expr {
    Expr {
        kind: ExprKind::Name(name.to_string()),
        span: builtin_span(),
    }
}

fn builtin_omitted_expr() -> Expr {
    Expr {
        kind: ExprKind::BuiltinOmitted,
        span: builtin_span(),
    }
}

fn bool_expr(value: bool) -> Expr {
    Expr {
        kind: ExprKind::Bool(value),
        span: builtin_span(),
    }
}

fn int_expr(value: u128) -> Expr {
    Expr {
        kind: ExprKind::Int(value),
        span: builtin_span(),
    }
}

fn duration_expr(value: i128) -> Expr {
    Expr {
        kind: ExprKind::DurationNanos(value),
        span: builtin_span(),
    }
}

fn float_expr_from_bits(bits: u64) -> Expr {
    Expr {
        kind: ExprKind::Float(f64::from_bits(bits)),
        span: builtin_span(),
    }
}

fn builtin_float_constant(module_name: &str, name: &str, bits: u64) -> crate::sema::ConstantInfo {
    crate::sema::ConstantInfo {
        state: None,
        module_name: module_name.to_string(),
        decl: ConstantDecl {
            required: false,
            placement: None,
            mutable: false,
            public: true,
            name: name.to_string(),
            annotation: Some(type_ref("float64", Vec::new())),
            value: float_expr_from_bits(bits),
            span: builtin_span(),
        },
        ty: Type::named("float64"),
    }
}

fn empty_map_expr() -> Expr {
    Expr {
        kind: ExprKind::Map(Vec::new()),
        span: builtin_span(),
    }
}

fn qualified_zero_arg_call_expr(module_name: &str, name: &str) -> Expr {
    Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr {
                kind: ExprKind::Member {
                    object: Box::new(name_expr(module_name)),
                    field: name.to_string(),
                },
                span: builtin_span(),
            }),
            args: Vec::<Argument>::new(),
        },
        span: builtin_span(),
    }
}

fn function_info(
    module_name: &str,
    name: &str,
    params: Vec<Param>,
    return_type: TypeRef,
) -> FunctionInfo {
    let lowered_params = params
        .iter()
        .map(|param| lower_type_ref(&param.ty))
        .collect::<Vec<_>>();
    let param_passings = params
        .iter()
        .map(|param| resolve_param_passing(param.mode))
        .collect();
    FunctionInfo {
        module_name: module_name.to_string(),
        decl: FunctionDecl {
            public: true,
            name: name.to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            receiver: None,
            params: params.clone(),
            return_type: return_type.clone(),
            view_return: None,
            body: Vec::new(),
            span: builtin_span(),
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
        },
        signature: FunctionSignature {
            params: lowered_params,
            param_passings,
            return_type: lower_type_ref(&return_type),
            rng_clone_safe_type_params: BTreeSet::new(),
            array_equality_safe_type_params: BTreeSet::new(),
        },
        type_param_bounds: BTreeMap::new(),
    }
}

fn generic_function_info(
    module_name: &str,
    name: &str,
    type_params: Vec<&str>,
    params: Vec<Param>,
    return_type: TypeRef,
) -> FunctionInfo {
    let type_params = type_params
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let type_param_set = type_params.iter().cloned().collect::<BTreeSet<_>>();
    let lowered_params = params
        .iter()
        .map(|param| lower_generic_type_ref(&param.ty, &type_param_set))
        .collect::<Vec<_>>();
    let param_passings = params
        .iter()
        .map(|param| resolve_param_passing(param.mode))
        .collect();
    FunctionInfo {
        module_name: module_name.to_string(),
        decl: FunctionDecl {
            public: true,
            name: name.to_string(),
            type_params,
            type_param_bounds: BTreeMap::new(),
            receiver: None,
            params: params.clone(),
            return_type: return_type.clone(),
            view_return: None,
            body: Vec::new(),
            span: builtin_span(),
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
        },
        signature: FunctionSignature {
            params: lowered_params,
            param_passings,
            return_type: lower_generic_type_ref(&return_type, &type_param_set),
            rng_clone_safe_type_params: BTreeSet::new(),
            array_equality_safe_type_params: BTreeSet::new(),
        },
        type_param_bounds: BTreeMap::new(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HostBuiltinParamMetadata {
    pub name: String,
    pub ty: Type,
    pub passing: ReceiverKind,
    pub required: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HostBuiltinMetadata {
    pub qualified_name: String,
    pub params: Vec<HostBuiltinParamMetadata>,
    pub return_type: Type,
}

impl HostBuiltinMetadata {
    fn from_function_info(function: &FunctionInfo) -> Self {
        assert_eq!(
            function.decl.params.len(),
            function.signature.params.len(),
            "builtin function parameter declarations and types must stay aligned"
        );
        assert_eq!(
            function.decl.params.len(),
            function.signature.param_passings.len(),
            "builtin function parameter declarations and passing modes must stay aligned"
        );
        Self {
            qualified_name: format!("{}::{}", function.module_name, function.decl.name),
            params: function
                .decl
                .params
                .iter()
                .zip(function.signature.params.iter())
                .zip(function.signature.param_passings.iter().copied())
                .map(|((param, ty), passing)| HostBuiltinParamMetadata {
                    name: param.name.clone(),
                    ty: ty.clone(),
                    passing,
                    required: param.default.is_none(),
                })
                .collect(),
            return_type: function.signature.return_type.clone(),
        }
    }
}

fn class_info(module_name: &str, name: &str) -> ClassInfo {
    ClassInfo {
        module_name: module_name.to_string(),
        is_builtin: true,
        is_builtin_source: false,
        decl: ClassDecl {
            public: true,
            copy: false,
            name: name.to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            span: builtin_span(),
            doc: None,
            c_layout: false,
            c_arrays: BTreeMap::new(),
            layout_controls: Default::default(),
            c_union: None,
        },
        type_param_bounds: BTreeMap::new(),
        fields: BTreeMap::new(),
        methods: BTreeMap::new(),
    }
}

fn error_enum_info() -> EnumInfo {
    let variants = vec![
        ("NotFound", Vec::new()),
        ("PermissionDenied", Vec::new()),
        ("AlreadyExists", Vec::new()),
        ("IsDirectory", Vec::new()),
        ("ConnectionRefused", Vec::new()),
        ("ConnectionReset", Vec::new()),
        ("ConnectionAborted", Vec::new()),
        ("NotConnected", Vec::new()),
        ("AddrInUse", Vec::new()),
        ("AddrNotAvailable", Vec::new()),
        ("BrokenPipe", Vec::new()),
        ("TimedOut", Vec::new()),
        ("WouldBlock", Vec::new()),
        ("UnexpectedEof", Vec::new()),
        ("InvalidInput", Vec::new()),
        ("InvalidData", Vec::new()),
        ("Closed", Vec::new()),
        ("Cancelled", Vec::new()),
        (
            "Other",
            vec![EnumPayloadFieldDecl {
                name: Some("message".to_string()),
                ty: type_ref("str", Vec::new()),
                span: builtin_span(),
            }],
        ),
    ];

    EnumInfo {
        module_name: "io".to_string(),
        decl: EnumDecl {
            public: true,
            name: "Error".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: !payloads.is_empty(),
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name.clone(),
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads: !payloads.is_empty(),
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn io_error_type_ref() -> TypeRef {
    type_ref("io.Error", Vec::new())
}

fn process_error_type_ref() -> TypeRef {
    type_ref("process.Error", Vec::new())
}

fn bytes_type_ref() -> TypeRef {
    type_ref("list", vec![type_ref("uint8", Vec::new())])
}

fn string_map_type_ref() -> TypeRef {
    type_ref(
        "dict",
        vec![type_ref("str", Vec::new()), type_ref("str", Vec::new())],
    )
}

fn result_type_ref(ok: TypeRef) -> TypeRef {
    type_ref("Result", vec![ok, io_error_type_ref()])
}

fn process_result_type_ref(ok: TypeRef) -> TypeRef {
    type_ref("Result", vec![ok, process_error_type_ref()])
}

fn builtin_io_error_type() -> Type {
    Type::Named("io.Error".to_string(), Vec::new())
}

fn process_error_enum_info() -> EnumInfo {
    let variants = vec![
        ("NoCommand", Vec::new()),
        ("TimedOut", Vec::new()),
        ("Cancelled", Vec::new()),
        (
            "Io",
            vec![EnumPayloadFieldDecl {
                name: Some("error".to_string()),
                ty: io_error_type_ref(),
                span: builtin_span(),
            }],
        ),
        (
            "Spawn",
            vec![EnumPayloadFieldDecl {
                name: Some("message".to_string()),
                ty: type_ref("str", Vec::new()),
                span: builtin_span(),
            }],
        ),
        (
            "Other",
            vec![EnumPayloadFieldDecl {
                name: Some("message".to_string()),
                ty: type_ref("str", Vec::new()),
                span: builtin_span(),
            }],
        ),
    ];

    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "Error".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: !payloads.is_empty(),
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name.clone(),
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads: !payloads.is_empty(),
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn process_stdio_enum_info() -> EnumInfo {
    let variants = vec![
        ("Inherit", Vec::new()),
        ("Null", Vec::new()),
        ("Pipe", Vec::new()),
    ];
    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "Stdio".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: false,
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, _)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: Vec::new(),
                        named_payloads: false,
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn process_exit_status_enum_info() -> EnumInfo {
    let variants = vec![
        (
            "Exited",
            vec![EnumPayloadFieldDecl {
                name: Some("code".to_string()),
                ty: type_ref("int32", Vec::new()),
                span: builtin_span(),
            }],
        ),
        (
            "Signaled",
            vec![EnumPayloadFieldDecl {
                name: Some("signal".to_string()),
                ty: type_ref("int32", Vec::new()),
                span: builtin_span(),
            }],
        ),
    ];
    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "ExitStatus".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: true,
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name.clone(),
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads: true,
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn process_wait_enum_info() -> EnumInfo {
    let variants = vec![
        (
            "Exited",
            vec![EnumPayloadFieldDecl {
                name: Some("status".to_string()),
                ty: type_ref("process.ExitStatus", Vec::new()),
                span: builtin_span(),
            }],
        ),
        ("TimedOut", Vec::new()),
        ("Cancelled", Vec::new()),
        (
            "Failed",
            vec![EnumPayloadFieldDecl {
                name: Some("error".to_string()),
                ty: process_error_type_ref(),
                span: builtin_span(),
            }],
        ),
    ];
    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "Wait".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: !payloads.is_empty(),
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name.clone(),
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads: !payloads.is_empty(),
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn process_restart_policy_enum_info() -> EnumInfo {
    let variants = vec![
        ("Never", Vec::new()),
        ("OnFailure", Vec::new()),
        ("Always", Vec::new()),
    ];
    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "RestartPolicy".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: false,
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, _)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: Vec::new(),
                        named_payloads: false,
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn process_supervisor_event_enum_info() -> EnumInfo {
    let variants = vec![
        (
            "Exited",
            vec![
                EnumPayloadFieldDecl {
                    name: Some("name".to_string()),
                    ty: type_ref("str", Vec::new()),
                    span: builtin_span(),
                },
                EnumPayloadFieldDecl {
                    name: Some("status".to_string()),
                    ty: type_ref("process.ExitStatus", Vec::new()),
                    span: builtin_span(),
                },
                EnumPayloadFieldDecl {
                    name: Some("restart_count".to_string()),
                    ty: type_ref("int32", Vec::new()),
                    span: builtin_span(),
                },
            ],
        ),
        (
            "Restarted",
            vec![
                EnumPayloadFieldDecl {
                    name: Some("name".to_string()),
                    ty: type_ref("str", Vec::new()),
                    span: builtin_span(),
                },
                EnumPayloadFieldDecl {
                    name: Some("status".to_string()),
                    ty: type_ref("process.ExitStatus", Vec::new()),
                    span: builtin_span(),
                },
                EnumPayloadFieldDecl {
                    name: Some("restart_count".to_string()),
                    ty: type_ref("int32", Vec::new()),
                    span: builtin_span(),
                },
            ],
        ),
        (
            "Failed",
            vec![
                EnumPayloadFieldDecl {
                    name: Some("name".to_string()),
                    ty: type_ref("str", Vec::new()),
                    span: builtin_span(),
                },
                EnumPayloadFieldDecl {
                    name: Some("error".to_string()),
                    ty: process_error_type_ref(),
                    span: builtin_span(),
                },
                EnumPayloadFieldDecl {
                    name: Some("restart_count".to_string()),
                    ty: type_ref("int32", Vec::new()),
                    span: builtin_span(),
                },
            ],
        ),
    ];
    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "SupervisorEvent".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: true,
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name.clone(),
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads: true,
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn process_supervisor_wait_enum_info() -> EnumInfo {
    let variants = vec![
        (
            "Event",
            vec![EnumPayloadFieldDecl {
                name: Some("event".to_string()),
                ty: type_ref("process.SupervisorEvent", Vec::new()),
                span: builtin_span(),
            }],
        ),
        ("TimedOut", Vec::new()),
        ("Cancelled", Vec::new()),
    ];
    EnumInfo {
        module_name: "process".to_string(),
        decl: EnumDecl {
            public: true,
            name: "SupervisorWait".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: !payloads.is_empty(),
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name.clone(),
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads: !payloads.is_empty(),
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn io_namespace() -> ModuleNamespace {
    let mut functions = BTreeMap::new();
    for function in [
        function_info(
            "io",
            "write",
            vec![value_param("text", type_ref("str", Vec::new()))],
            type_ref(
                "Result",
                vec![type_ref("None", Vec::new()), io_error_type_ref()],
            ),
        ),
        function_info(
            "io",
            "flush",
            Vec::new(),
            type_ref(
                "Result",
                vec![type_ref("None", Vec::new()), io_error_type_ref()],
            ),
        ),
        function_info(
            "io",
            "read_line",
            Vec::new(),
            type_ref(
                "Result",
                vec![
                    optional_type_ref(type_ref("str", Vec::new())),
                    io_error_type_ref(),
                ],
            ),
        ),
    ] {
        functions.insert(function.decl.name.clone(), function);
    }

    let error = error_enum_info();
    let mut enums = BTreeMap::new();
    enums.insert(error.decl.name.clone(), error.clone());

    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "io".to_string(),
        path: "io".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: BTreeMap::new(),
        enums: enums.clone(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: BTreeMap::new(),
        all_enums: enums,
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn fs_namespace() -> ModuleNamespace {
    let file = class_info("fs", "File");
    let mut classes = BTreeMap::new();
    classes.insert(file.decl.name.clone(), file.clone());

    let result_none = type_ref(
        "Result",
        vec![type_ref("None", Vec::new()), io_error_type_ref()],
    );
    let result_string = type_ref(
        "Result",
        vec![type_ref("str", Vec::new()), io_error_type_ref()],
    );
    let result_file = type_ref(
        "Result",
        vec![type_ref("fs.File", Vec::new()), io_error_type_ref()],
    );
    let result_bytes = type_ref("Result", vec![bytes_type_ref(), io_error_type_ref()]);
    let result_vec_string = type_ref(
        "Result",
        vec![
            type_ref("list", vec![type_ref("str", Vec::new())]),
            io_error_type_ref(),
        ],
    );

    let mut functions = BTreeMap::new();
    for function in [
        function_info(
            "fs",
            "exists",
            vec![value_param("path", type_ref("str", Vec::new()))],
            type_ref("bool", Vec::new()),
        ),
        function_info(
            "fs",
            "read_to_string",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_string.clone(),
        ),
        function_info(
            "fs",
            "read_bytes",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_bytes.clone(),
        ),
        function_info(
            "fs",
            "write_string",
            vec![
                value_param("path", type_ref("str", Vec::new())),
                value_param("text", type_ref("str", Vec::new())),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "write_bytes",
            vec![
                value_param("path", type_ref("str", Vec::new())),
                value_param("bytes", bytes_type_ref()),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "append_string",
            vec![
                value_param("path", type_ref("str", Vec::new())),
                value_param("text", type_ref("str", Vec::new())),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "append_bytes",
            vec![
                value_param("path", type_ref("str", Vec::new())),
                value_param("bytes", bytes_type_ref()),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "create_dir",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "read_dir",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_vec_string,
        ),
        function_info(
            "fs",
            "remove_file",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "rename",
            vec![
                value_param("source", type_ref("str", Vec::new())),
                value_param("target", type_ref("str", Vec::new())),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "open",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_file.clone(),
        ),
        function_info(
            "fs",
            "create",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_file.clone(),
        ),
        function_info(
            "fs",
            "append",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_file,
        ),
    ] {
        functions.insert(function.decl.name.clone(), function);
    }

    let text = || type_ref("str", Vec::new());
    let int64 = || type_ref("int64", Vec::new());
    let uint8 = || type_ref("uint8", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let duration = || type_ref("Duration", Vec::new());
    let list_of = |item: TypeRef| type_ref("list", vec![item]);
    let tuple = |elements: Vec<TypeRef>| TypeRef::tuple(elements, false, builtin_span());
    let io_result = |ok: TypeRef| type_ref("Result", vec![ok, io_error_type_ref()]);
    let metadata_tuple = tuple(vec![
        int64(),
        int64(),
        boolean(),
        int64(),
        boolean(),
        int64(),
        boolean(),
        int64(),
        boolean(),
        int64(),
    ]);
    let walk_tuple = tuple(vec![
        list_of(text()),
        list_of(text()),
        list_of(int64()),
        list_of(int64()),
        list_of(boolean()),
    ]);
    let watcher_event_tuple = tuple(vec![boolean(), int64(), list_of(text())]);
    for function in [
        function_info(
            "fs",
            "__aura_truncate",
            vec![value_param("path", text()), value_param("size", int64())],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_metadata",
            vec![
                value_param("path", text()),
                value_param("follow_symlinks", boolean()),
            ],
            io_result(metadata_tuple),
        ),
        function_info(
            "fs",
            "__aura_permissions",
            vec![value_param("path", text())],
            io_result(tuple(vec![boolean(), int64()])),
        ),
        function_info(
            "fs",
            "__aura_set_permissions",
            vec![
                value_param("path", text()),
                value_param("readonly", boolean()),
                value_param("has_mode", boolean()),
                value_param("mode", int64()),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_create_dir_all",
            vec![value_param("path", text())],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_remove_dir",
            vec![value_param("path", text())],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_remove_dir_all",
            vec![value_param("path", text())],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_copy_file",
            vec![value_param("source", text()), value_param("target", text())],
            io_result(int64()),
        ),
        function_info(
            "fs",
            "__aura_copy_dir",
            vec![
                value_param("source", text()),
                value_param("target", text()),
                value_param("follow_symlinks", boolean()),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_walk",
            vec![
                value_param("root", text()),
                value_param("follow_symlinks", boolean()),
                value_param("max_depth", int64()),
            ],
            io_result(walk_tuple),
        ),
        function_info(
            "fs",
            "__aura_mmap_open",
            vec![
                value_param("path", text()),
                value_param("writable", boolean()),
            ],
            io_result(int64()),
        ),
        function_info(
            "fs",
            "__aura_mmap_len",
            vec![value_param("handle", int64())],
            int64(),
        ),
        function_info(
            "fs",
            "__aura_mmap_get",
            vec![
                value_param("handle", int64()),
                value_param("index", int64()),
            ],
            uint8(),
        ),
        function_info(
            "fs",
            "__aura_mmap_read_slice",
            vec![
                value_param("handle", int64()),
                value_param("start", int64()),
                value_param("end", int64()),
            ],
            result_bytes.clone(),
        ),
        function_info(
            "fs",
            "__aura_mmap_to_bytes",
            vec![value_param("handle", int64())],
            result_bytes,
        ),
        function_info(
            "fs",
            "__aura_mmap_set",
            vec![
                value_param("handle", int64()),
                value_param("index", int64()),
                value_param("value", uint8()),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_mmap_write_slice",
            vec![
                value_param("handle", int64()),
                value_param("offset", int64()),
                value_param("bytes", bytes_type_ref()),
            ],
            result_none.clone(),
        ),
        function_info(
            "fs",
            "__aura_mmap_flush",
            vec![value_param("handle", int64())],
            result_none,
        ),
        function_info(
            "fs",
            "__aura_mmap_close",
            vec![value_param("handle", int64())],
            type_ref("None", Vec::new()),
        ),
        function_info(
            "fs",
            "__aura_mmap_view",
            vec![value_param("handle", int64())],
            list_of(uint8()),
        ),
        function_info(
            "fs",
            "__aura_watch",
            vec![
                value_param("path", text()),
                value_param("recursive", boolean()),
                value_param("capacity", int64()),
            ],
            io_result(int64()),
        ),
        function_info(
            "fs",
            "__aura_watcher_next",
            vec![
                value_param("handle", int64()),
                value_param("has_timeout", boolean()),
                value_param("timeout", duration()),
            ],
            io_result(watcher_event_tuple.clone()),
        ),
        function_info(
            "fs",
            "__aura_watcher_try_next",
            vec![value_param("handle", int64())],
            io_result(watcher_event_tuple),
        ),
        function_info(
            "fs",
            "__aura_watcher_close",
            vec![value_param("handle", int64())],
            type_ref("None", Vec::new()),
        ),
    ] {
        functions.insert(function.decl.name.clone(), function);
    }

    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "fs".to_string(),
        path: "fs".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: classes.clone(),
        enums: BTreeMap::new(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: classes,
        all_enums: BTreeMap::new(),
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn net_namespace() -> ModuleNamespace {
    let stream = class_info("net", "TcpStream");
    let listener = class_info("net", "TcpListener");
    let udp_socket = class_info("net", "UdpSocket");
    let udp_datagram = class_info("net", "UdpDatagram");
    let http_listener = class_info("net", "HttpListener");
    let http_exchange = class_info("net", "HttpExchange");
    let websocket_listener = class_info("net", "WebSocketListener");
    let websocket = class_info("net", "WebSocket");
    let unix_listener = class_info("net", "UnixListener");
    let unix_stream = class_info("net", "UnixStream");
    let tls_listener = class_info("net", "TlsListener");
    let tls_stream = class_info("net", "TlsStream");
    let mut classes = BTreeMap::new();
    classes.insert(stream.decl.name.clone(), stream.clone());
    classes.insert(listener.decl.name.clone(), listener.clone());
    classes.insert(udp_socket.decl.name.clone(), udp_socket.clone());
    classes.insert(udp_datagram.decl.name.clone(), udp_datagram.clone());
    classes.insert(http_listener.decl.name.clone(), http_listener.clone());
    classes.insert(http_exchange.decl.name.clone(), http_exchange.clone());
    classes.insert(
        websocket_listener.decl.name.clone(),
        websocket_listener.clone(),
    );
    classes.insert(websocket.decl.name.clone(), websocket.clone());
    classes.insert(unix_listener.decl.name.clone(), unix_listener.clone());
    classes.insert(unix_stream.decl.name.clone(), unix_stream.clone());
    classes.insert(tls_listener.decl.name.clone(), tls_listener.clone());
    classes.insert(tls_stream.decl.name.clone(), tls_stream.clone());

    let mut functions = BTreeMap::new();
    for function in [
        function_info(
            "net",
            "connect",
            vec![value_param("address", type_ref("str", Vec::new()))],
            type_ref(
                "Result",
                vec![type_ref("net.TcpStream", Vec::new()), io_error_type_ref()],
            ),
        ),
        function_info(
            "net",
            "connect_timeout",
            vec![
                value_param("address", type_ref("str", Vec::new())),
                value_param("timeout", type_ref("Duration", Vec::new())),
            ],
            type_ref(
                "Result",
                vec![type_ref("net.TcpStream", Vec::new()), io_error_type_ref()],
            ),
        ),
        function_info(
            "net",
            "listen",
            vec![value_param("address", type_ref("str", Vec::new()))],
            type_ref(
                "Result",
                vec![type_ref("net.TcpListener", Vec::new()), io_error_type_ref()],
            ),
        ),
        function_info(
            "net",
            "udp_bind",
            vec![value_param("address", type_ref("str", Vec::new()))],
            result_type_ref(type_ref("net.UdpSocket", Vec::new())),
        ),
        function_info(
            "net",
            "unix_listen",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_type_ref(type_ref("net.UnixListener", Vec::new())),
        ),
        function_info(
            "net",
            "unix_connect",
            vec![value_param("path", type_ref("str", Vec::new()))],
            result_type_ref(type_ref("net.UnixStream", Vec::new())),
        ),
        function_info(
            "net",
            "unix_connect_timeout",
            vec![
                value_param("path", type_ref("str", Vec::new())),
                value_param("timeout", type_ref("Duration", Vec::new())),
            ],
            result_type_ref(type_ref("net.UnixStream", Vec::new())),
        ),
        function_info(
            "net",
            "tls_listen",
            vec![
                value_param("address", type_ref("str", Vec::new())),
                value_param("cert_pem_path", type_ref("str", Vec::new())),
                value_param("key_pem_path", type_ref("str", Vec::new())),
            ],
            result_type_ref(type_ref("net.TlsListener", Vec::new())),
        ),
        function_info(
            "net",
            "tls_connect",
            vec![
                value_param("address", type_ref("str", Vec::new())),
                value_param("server_name", type_ref("str", Vec::new())),
                value_param("ca_pem_path", type_ref("str", Vec::new())),
            ],
            result_type_ref(type_ref("net.TlsStream", Vec::new())),
        ),
        function_info(
            "net",
            "tls_connect_timeout",
            vec![
                value_param("address", type_ref("str", Vec::new())),
                value_param("server_name", type_ref("str", Vec::new())),
                value_param("ca_pem_path", type_ref("str", Vec::new())),
                value_param("timeout", type_ref("Duration", Vec::new())),
            ],
            result_type_ref(type_ref("net.TlsStream", Vec::new())),
        ),
        function_info(
            "net",
            "http_listen",
            vec![value_param("address", type_ref("str", Vec::new()))],
            result_type_ref(type_ref("net.HttpListener", Vec::new())),
        ),
        function_info(
            "net",
            "websocket_listen",
            vec![value_param("address", type_ref("str", Vec::new()))],
            result_type_ref(type_ref("net.WebSocketListener", Vec::new())),
        ),
        function_info(
            "net",
            "websocket_connect",
            vec![value_param("url", type_ref("str", Vec::new()))],
            result_type_ref(type_ref("net.WebSocket", Vec::new())),
        ),
        function_info(
            "net",
            "websocket_connect_timeout",
            vec![
                value_param("url", type_ref("str", Vec::new())),
                value_param("timeout", type_ref("Duration", Vec::new())),
            ],
            result_type_ref(type_ref("net.WebSocket", Vec::new())),
        ),
    ] {
        functions.insert(function.decl.name.clone(), function);
    }

    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "net".to_string(),
        path: "net".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: classes.clone(),
        enums: BTreeMap::new(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: classes,
        all_enums: BTreeMap::new(),
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn process_namespace() -> ModuleNamespace {
    let child = class_info("process", "Child");
    let pipe = class_info("process", "Pipe");
    let completed = class_info("process", "Completed");
    let supervisor = class_info("process", "Supervisor");
    let mut classes = BTreeMap::new();
    classes.insert(child.decl.name.clone(), child.clone());
    classes.insert(pipe.decl.name.clone(), pipe.clone());
    classes.insert(completed.decl.name.clone(), completed.clone());
    classes.insert(supervisor.decl.name.clone(), supervisor.clone());

    let stdio = process_stdio_enum_info();
    let exit_status = process_exit_status_enum_info();
    let wait = process_wait_enum_info();
    let restart_policy = process_restart_policy_enum_info();
    let supervisor_event = process_supervisor_event_enum_info();
    let supervisor_wait = process_supervisor_wait_enum_info();
    let error = process_error_enum_info();
    let mut enums = BTreeMap::new();
    enums.insert(stdio.decl.name.clone(), stdio.clone());
    enums.insert(exit_status.decl.name.clone(), exit_status.clone());
    enums.insert(wait.decl.name.clone(), wait.clone());
    enums.insert(restart_policy.decl.name.clone(), restart_policy.clone());
    enums.insert(supervisor_event.decl.name.clone(), supervisor_event.clone());
    enums.insert(supervisor_wait.decl.name.clone(), supervisor_wait.clone());
    enums.insert(error.decl.name.clone(), error.clone());

    let mut functions = BTreeMap::new();
    for function in [
        function_info(
            "process",
            "inherit",
            Vec::new(),
            type_ref("process.Stdio", Vec::new()),
        ),
        function_info(
            "process",
            "null",
            Vec::new(),
            type_ref("process.Stdio", Vec::new()),
        ),
        function_info(
            "process",
            "pipe",
            Vec::new(),
            type_ref("process.Stdio", Vec::new()),
        ),
        function_info(
            "process",
            "supervisor",
            Vec::new(),
            type_ref("process.Supervisor", Vec::new()),
        ),
        function_info(
            "process",
            "start",
            vec![
                value_param(
                    "command",
                    type_ref("list", vec![type_ref("str", Vec::new())]),
                ),
                value_param_with_default(
                    "cwd",
                    optional_type_ref(type_ref("str", Vec::new())),
                    name_expr("None"),
                ),
                value_param_with_default("env", string_map_type_ref(), empty_map_expr()),
                value_param_with_default(
                    "stdin",
                    type_ref("process.Stdio", Vec::new()),
                    qualified_zero_arg_call_expr("process", "null"),
                ),
                value_param_with_default(
                    "stdout",
                    type_ref("process.Stdio", Vec::new()),
                    qualified_zero_arg_call_expr("process", "inherit"),
                ),
                value_param_with_default(
                    "stderr",
                    type_ref("process.Stdio", Vec::new()),
                    qualified_zero_arg_call_expr("process", "inherit"),
                ),
                value_param_with_default("group", type_ref("bool", Vec::new()), bool_expr(false)),
            ],
            process_result_type_ref(type_ref("process.Child", Vec::new())),
        ),
        function_info(
            "process",
            "run",
            vec![
                value_param(
                    "command",
                    type_ref("list", vec![type_ref("str", Vec::new())]),
                ),
                value_param_with_default(
                    "cwd",
                    optional_type_ref(type_ref("str", Vec::new())),
                    name_expr("None"),
                ),
                value_param_with_default("env", string_map_type_ref(), empty_map_expr()),
                value_param_with_default(
                    "stdin",
                    type_ref("process.Stdio", Vec::new()),
                    qualified_zero_arg_call_expr("process", "null"),
                ),
                value_param_with_default(
                    "stdout",
                    type_ref("process.Stdio", Vec::new()),
                    qualified_zero_arg_call_expr("process", "pipe"),
                ),
                value_param_with_default(
                    "stderr",
                    type_ref("process.Stdio", Vec::new()),
                    qualified_zero_arg_call_expr("process", "pipe"),
                ),
                value_param_with_default(
                    "timeout",
                    type_ref("Duration", Vec::new()),
                    builtin_omitted_expr(),
                ),
                value_param_with_default("group", type_ref("bool", Vec::new()), bool_expr(false)),
            ],
            process_result_type_ref(type_ref("process.Completed", Vec::new())),
        ),
    ] {
        functions.insert(function.decl.name.clone(), function);
    }

    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "process".to_string(),
        path: "process".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: classes.clone(),
        enums: enums.clone(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: classes,
        all_enums: enums,
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn random_namespace() -> ModuleNamespace {
    let rng = class_info("random", "Rng");
    let classes = BTreeMap::from([("Rng".to_string(), rng)]);
    let functions = [
        function_info(
            "random",
            "secure_int",
            vec![
                value_param("lo", type_ref("int64", Vec::new())),
                value_param("hi", type_ref("int64", Vec::new())),
            ],
            type_ref("int64", Vec::new()),
        ),
        function_info(
            "random",
            "secure_bytes",
            vec![value_param("n", type_ref("int64", Vec::new()))],
            type_ref("list", vec![type_ref("uint8", Vec::new())]),
        ),
    ]
    .into_iter()
    .map(|function| (function.decl.name.clone(), function))
    .collect::<BTreeMap<_, _>>();

    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "random".to_string(),
        path: "random".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: classes.clone(),
        enums: BTreeMap::new(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: classes,
        all_enums: BTreeMap::new(),
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

/// The host part of `iter`: the generator handle and the runtime helpers
/// that `Generator[T]` and generator functions use. `Step`, `Iterator`, and
/// `Generator` are Aura source in `std/iter.au`. The helpers' names start
/// with `__aura_`, which only the compiler and `iter` itself may spell.
fn iter_namespace() -> ModuleNamespace {
    let handle = || type_ref("iter.GeneratorHandle", Vec::new());
    let body = TypeRef::callable(
        false,
        crate::ast::ReceiverKind::Value,
        TypeRef::function(Vec::new(), type_ref("None", Vec::new()), builtin_span()),
        builtin_span(),
    );
    let mut namespace = function_only_namespace(
        "iter",
        vec![
            function_info(
                "iter",
                "__aura_generator_start",
                vec![own_param("body", body)],
                handle(),
            ),
            generic_function_info(
                "iter",
                "__aura_generator_yield",
                vec!["T"],
                vec![own_param("item", type_ref("T", Vec::new()))],
                type_ref("bool", Vec::new()),
            ),
            function_info(
                "iter",
                "__aura_generator_resume",
                vec![borrow_param("handle", handle())],
                type_ref("bool", Vec::new()),
            ),
            generic_function_info(
                "iter",
                "__aura_generator_take",
                vec!["T"],
                vec![borrow_param("handle", handle())],
                type_ref("T", Vec::new()),
            ),
            function_info(
                "iter",
                "__aura_generator_close",
                vec![borrow_param("handle", handle())],
                type_ref("None", Vec::new()),
            ),
        ],
    );
    let class = class_info("iter", "GeneratorHandle");
    namespace.classes = BTreeMap::from([("GeneratorHandle".to_string(), class)]);
    namespace.all_classes = namespace.classes.clone();
    namespace
}

/// Opaque, copy-on-write storage owned by the source collection classes.
fn collections_namespace() -> ModuleNamespace {
    let ty = |name| type_ref(name, Vec::new());
    let state = || ty("collections.__Store");
    let k = || ty("K");
    let v = || ty("V");
    let t = || ty("T");
    let flag = || ty("bool");
    let index = || ty("int64");
    let pair = |left, right| TypeRef::tuple(vec![left, right], false, builtin_span());
    let lookup = |item| type_ref("Lookup", vec![item]);
    let list = |item| type_ref("list", vec![item]);
    let read = || borrow_param("storage", state());
    let write = || own_param("storage", state());
    let function = |name, params, result| function_info("collections", name, params, result);
    let generic = |name, parameters, params, result| {
        generic_function_info("collections", name, parameters, params, result)
    };
    let functions = vec![
        function("__aura_new", vec![value_param("kind", index())], state()),
        function("__aura_len", vec![read()], index()),
        generic(
            "__aura_supported",
            vec!["T"],
            vec![borrow_param("value", t())],
            flag(),
        ),
        generic(
            "__aura_deque_push",
            vec!["T"],
            vec![
                write(),
                own_param("value", t()),
                value_param("front", flag()),
            ],
            state(),
        ),
        generic(
            "__aura_deque_pop",
            vec!["T"],
            vec![write(), value_param("front", flag())],
            pair(state(), t()),
        ),
        generic(
            "__aura_deque_get",
            vec!["T"],
            vec![read(), value_param("index", index())],
            lookup(t()),
        ),
        generic(
            "__aura_heap_from",
            vec!["T"],
            vec![own_param("items", list(t()))],
            state(),
        ),
        generic(
            "__aura_heap_push",
            vec!["T"],
            vec![write(), own_param("value", t())],
            state(),
        ),
        generic(
            "__aura_heap_take",
            vec!["T"],
            vec![write()],
            pair(state(), t()),
        ),
        generic("__aura_heap_peek", vec!["T"], vec![read()], lookup(t())),
        generic(
            "__aura_map_put",
            vec!["K", "V"],
            vec![write(), own_param("key", k()), own_param("value", v())],
            state(),
        ),
        generic(
            "__aura_map_get",
            vec!["K", "V"],
            vec![read(), borrow_param("key", k())],
            lookup(v()),
        ),
        generic(
            "__aura_map_has",
            vec!["K"],
            vec![read(), borrow_param("key", k())],
            flag(),
        ),
        generic(
            "__aura_map_take",
            vec!["K", "V"],
            vec![write(), borrow_param("key", k())],
            pair(state(), lookup(v())),
        ),
        generic(
            "__aura_map_edge",
            vec!["K", "V"],
            vec![read(), value_param("last", flag())],
            lookup(pair(k(), v())),
        ),
        generic(
            "__aura_map_bound",
            vec!["K", "V"],
            vec![
                read(),
                borrow_param("key", k()),
                value_param("mode", index()),
            ],
            lookup(pair(k(), v())),
        ),
        generic(
            "__aura_map_range",
            vec!["K", "V"],
            vec![read(), borrow_param("low", k()), borrow_param("high", k())],
            list(pair(k(), v())),
        ),
        generic(
            "__aura_map_drain",
            vec!["K", "V"],
            vec![write()],
            list(pair(k(), v())),
        ),
    ];
    let mut namespace = function_only_namespace("collections", functions);
    let storage = class_info("collections", "__Store");
    namespace
        .all_classes
        .insert("__Store".to_string(), storage.clone());
    namespace.classes.insert("__Store".to_string(), storage);
    namespace
}

/// The host part of `image`: the codecs and the pixel operations, each
/// taking one large value and then integers. `Image`, `Error` and the
/// public functions are Aura source in `std/image.au`.
fn image_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let text = || type_ref("str", Vec::new());
    let array = || type_ref("Array", vec![type_ref("float32", Vec::new())]);
    let tuple = |items: Vec<TypeRef>| TypeRef::tuple(items, false, builtin_span());
    let function = |name: &str, data: (&str, TypeRef), numbers: &[&str], result: TypeRef| {
        let mut params = vec![borrow_param(data.0, data.1)];
        params.extend(numbers.iter().map(|number| value_param(number, int64())));
        function_info("image", name, params, result)
    };
    let pixels = || ("pixels", bytes_vec_type_ref());
    let layout = ["width", "height", "channels"];
    let with_layout = |rest: &[&'static str]| [&layout[..], rest].concat();
    function_only_namespace(
        "image",
        vec![
            function(
                "__aura_info",
                ("data", bytes_vec_type_ref()),
                &[],
                tuple(vec![int64(), int64(), int64(), int64(), text()]),
            ),
            function(
                "__aura_decode",
                ("data", bytes_vec_type_ref()),
                &["max_pixels"],
                tuple(vec![
                    int64(),
                    int64(),
                    int64(),
                    int64(),
                    bytes_vec_type_ref(),
                    text(),
                ]),
            ),
            function(
                "__aura_encode",
                pixels(),
                &["format", "width", "height", "channels", "option"],
                tuple(vec![int64(), bytes_vec_type_ref(), text()]),
            ),
            function(
                "__aura_convert",
                pixels(),
                &with_layout(&["target"]),
                bytes_vec_type_ref(),
            ),
            function(
                "__aura_resize",
                pixels(),
                &with_layout(&["new_width", "new_height", "filter"]),
                bytes_vec_type_ref(),
            ),
            function(
                "__aura_crop",
                pixels(),
                &with_layout(&["left", "top", "crop_width", "crop_height"]),
                bytes_vec_type_ref(),
            ),
            function(
                "__aura_flip",
                pixels(),
                &with_layout(&["vertical"]),
                bytes_vec_type_ref(),
            ),
            function(
                "__aura_to_array",
                pixels(),
                &with_layout(&["planes"]),
                array(),
            ),
            function(
                "__aura_from_array",
                ("values", array()),
                &["planes"],
                tuple(vec![int64(), int64(), int64(), bytes_vec_type_ref()]),
            ),
            function(
                "__aura_decode_gif_frames",
                ("data", bytes_vec_type_ref()),
                &["max_pixels", "max_frames"],
                tuple(vec![
                    int64(),
                    int64(),
                    int64(),
                    int64(),
                    type_ref("list", vec![int64()]),
                    type_ref("list", vec![bytes_vec_type_ref()]),
                    text(),
                ]),
            ),
        ],
    )
}

/// The host part of `regex`: the searches themselves, keyed by the number
/// the runtime gave the pattern. `Regex`, `Match`, `Captures`, and `compile`
/// are Aura source in `std/regex.au`.
fn regex_namespace() -> ModuleNamespace {
    let text = || type_ref("str", Vec::new());
    let int64 = || type_ref("int64", Vec::new());
    let list_of = |item: TypeRef| type_ref("list", vec![item]);
    let pair =
        |left: TypeRef, right: TypeRef| TypeRef::tuple(vec![left, right], false, builtin_span());
    let search = |name: &str, result: TypeRef| {
        function_info(
            "regex",
            name,
            vec![
                value_param("pattern", int64()),
                borrow_param("text", text()),
            ],
            result,
        )
    };
    let substitute = |name: &str| {
        function_info(
            "regex",
            name,
            vec![
                value_param("pattern", int64()),
                borrow_param("text", text()),
                borrow_param("replacement", text()),
            ],
            text(),
        )
    };
    function_only_namespace(
        "regex",
        vec![
            function_info(
                "regex",
                "__aura_compile",
                vec![value_param("pattern", text())],
                pair(int64(), text()),
            ),
            function_info(
                "regex",
                "__aura_pattern",
                vec![value_param("pattern", int64())],
                text(),
            ),
            function_info(
                "regex",
                "__aura_escape",
                vec![value_param("text", text())],
                text(),
            ),
            search("__aura_is_match", type_ref("bool", Vec::new())),
            search("__aura_count", int64()),
            search(
                "__aura_find",
                optional_type_ref(TypeRef::tuple(
                    vec![text(), int64(), int64()],
                    false,
                    builtin_span(),
                )),
            ),
            search("__aura_matches", list_of(int64())),
            search("__aura_find_all", list_of(text())),
            search("__aura_captures", list_of(text())),
            search("__aura_group_index", int64()),
            search("__aura_split", list_of(text())),
            search("__aura_split_lengths", list_of(int64())),
            substitute("__aura_replace"),
            substitute("__aura_replace_all"),
        ],
    )
}

/// The host part of `time`: the clocks, the system time zone, and date and
/// time text. `DateTime` and the calendar arithmetic are Aura source in
/// `std/time.au`.
fn http_namespace() -> ModuleNamespace {
    let text = || type_ref("str", Vec::new());
    let int64 = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let stream = || type_ref("http.Stream", Vec::new());
    let list_of = |item: TypeRef| type_ref("list", vec![item]);
    let tuple = |elements: Vec<TypeRef>| TypeRef::tuple(elements, false, builtin_span());
    let read = |name: &str, mut extra: Vec<Param>, result: TypeRef| {
        let mut params = vec![borrow_param("stream", stream())];
        params.append(&mut extra);
        function_info("http", name, params, result_type_ref(result))
    };
    let mut namespace = function_only_namespace(
        "http",
        vec![
            function_info(
                "http",
                "__aura_send",
                vec![
                    borrow_param("method", text()),
                    borrow_param("url", text()),
                    borrow_param("headers", string_map_type_ref()),
                    borrow_param("text", text()),
                    borrow_param("body", bytes_vec_type_ref()),
                    value_param("timeout", type_ref("Duration", Vec::new())),
                    value_param("read_timeout", type_ref("Duration", Vec::new())),
                    value_param("max_redirects", int64()),
                    value_param("flags", int64()),
                    borrow_param("ca_file", text()),
                ],
                result_type_ref(tuple(vec![
                    stream(),
                    int64(),
                    text(),
                    list_of(text()),
                    text(),
                ])),
            ),
            read(
                "__aura_read_chunk",
                vec![value_param("max_bytes", int64())],
                optional_type_ref(bytes_vec_type_ref()),
            ),
            read("__aura_read_line", Vec::new(), optional_type_ref(text())),
            read(
                "__aura_read_lines",
                vec![value_param("max_lines", int64())],
                list_of(text()),
            ),
            read(
                "__aura_read_event",
                Vec::new(),
                tuple(vec![boolean(), text(), text(), text(), int64()]),
            ),
            read(
                "__aura_read_all",
                vec![value_param("max_bytes", int64())],
                bytes_vec_type_ref(),
            ),
            read(
                "__aura_read_text",
                vec![value_param("max_bytes", int64())],
                text(),
            ),
            function_info(
                "http",
                "__aura_close",
                vec![borrow_param("stream", stream())],
                type_ref("None", Vec::new()),
            ),
            function_info("http", "__aura_idle_connections", Vec::new(), int64()),
            function_info(
                "http",
                "__aura_close_idle",
                Vec::new(),
                type_ref("None", Vec::new()),
            ),
        ],
    );
    // The body of a response: a connection the runtime reads in pieces.
    // `std/http.au` keeps one in each `http.Response`.
    let body = class_info("http", "Stream");
    namespace
        .classes
        .insert(body.decl.name.clone(), body.clone());
    namespace.all_classes.insert(body.decl.name.clone(), body);
    http_extras::extend(&mut namespace);
    namespace
}

/// The host part of `tensor`: device memory behind a `tensor.Node`, and
/// the operations on it. `Tensor[T]` and `Device` are Aura source in
/// `std/tensor.au`. The functions whose signature names an `Array[T]` or a
/// `T` exist once for each dtype.
fn tensor_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let node = || type_ref("tensor.Node", Vec::new());
    let shape = || type_ref("list", vec![int64()]);
    let text = || type_ref("str", Vec::new());
    let outcome = |value: TypeRef| type_ref("Result", vec![value, type_ref("str", Vec::new())]);
    let function = |name: &str, params: Vec<Param>, result: TypeRef| {
        function_info("tensor", name, params, result)
    };
    let on_node = |name: &str, mut extra: Vec<Param>, result: TypeRef| {
        let mut params = vec![borrow_param("node", node())];
        params.append(&mut extra);
        function_info("tensor", name, params, result)
    };
    let on_pair = |name: &str, mut extra: Vec<Param>| {
        let mut params = vec![borrow_param("left", node()), borrow_param("right", node())];
        params.append(&mut extra);
        function_info("tensor", name, params, node())
    };
    let mut functions = vec![
        function(
            "__aura_device_available",
            vec![borrow_param("device", int64())],
            boolean(),
        ),
        on_node("__aura_shape", Vec::new(), shape()),
        on_node("__aura_len", Vec::new(), int64()),
        on_node("__aura_device", Vec::new(), int64()),
        on_pair("__aura_binary", vec![borrow_param("operation", int64())]),
        on_node(
            "__aura_unary",
            vec![borrow_param("operation", int64())],
            node(),
        ),
        on_pair("__aura_compare", vec![borrow_param("operation", int64())]),
        function(
            "__aura_where",
            vec![
                borrow_param("mask", node()),
                borrow_param("when_true", node()),
                borrow_param("when_false", node()),
            ],
            node(),
        ),
        on_node(
            "__aura_reduce",
            vec![
                borrow_param("reduction", int64()),
                borrow_param("axis", int64()),
                borrow_param("has_axis", boolean()),
            ],
            node(),
        ),
        on_pair("__aura_matmul", Vec::new()),
        on_node(
            "__aura_reshape",
            vec![borrow_param("shape", shape())],
            node(),
        ),
        on_node(
            "__aura_permute",
            vec![borrow_param("axes", shape())],
            node(),
        ),
        on_node("__aura_cast", vec![borrow_param("dtype", int64())], node()),
        on_node(
            "__aura_to_device",
            vec![borrow_param("device", int64())],
            node(),
        ),
        on_node("__aura_eval", Vec::new(), type_ref("None", Vec::new())),
        on_node("__aura_share", Vec::new(), node()),
        on_node(
            "__aura_scalar_like_f64",
            vec![borrow_param("value", type_ref("float64", Vec::new()))],
            node(),
        ),
        on_node(
            "__aura_scalar_like_i64",
            vec![borrow_param("value", int64())],
            node(),
        ),
        on_node(
            "__aura_node_op",
            vec![
                borrow_param("operation", int64()),
                borrow_param("parameters", shape()),
            ],
            node(),
        ),
        on_pair(
            "__aura_pair_op",
            vec![
                borrow_param("operation", int64()),
                borrow_param("parameters", shape()),
            ],
        ),
        function(
            "__aura_weights_names",
            vec![borrow_param("path", text())],
            outcome(type_ref("list", vec![text()])),
        ),
        function(
            "__aura_weights_load",
            vec![
                borrow_param("path", text()),
                borrow_param("name", text()),
                borrow_param("dtype", int64()),
                borrow_param("device", int64()),
            ],
            outcome(node()),
        ),
        function(
            "__aura_weights_put",
            vec![
                borrow_param("path", text()),
                borrow_param("name", text()),
                borrow_param("node", node()),
            ],
            type_ref("None", Vec::new()),
        ),
        function(
            "__aura_weights_write",
            vec![borrow_param("path", text())],
            outcome(int64()),
        ),
        function(
            "__aura_filled",
            vec![
                borrow_param("shape", shape()),
                borrow_param("fill", int64()),
                borrow_param("seed", int64()),
                borrow_param("dtype", int64()),
                borrow_param("device", int64()),
            ],
            node(),
        ),
    ];
    for (suffix, dtype) in [
        ("i32", "int32"),
        ("i64", "int64"),
        ("f32", "float32"),
        ("f64", "float64"),
        ("bool", "bool"),
    ] {
        let element = || type_ref(dtype, Vec::new());
        let array = || type_ref("Array", vec![element()]);
        functions.push(function(
            &format!("__aura_from_array_{suffix}"),
            vec![
                borrow_param("values", array()),
                borrow_param("device", int64()),
            ],
            node(),
        ));
        functions.push(on_node(
            &format!("__aura_to_array_{suffix}"),
            Vec::new(),
            array(),
        ));
        functions.push(on_node(
            &format!("__aura_item_{suffix}"),
            Vec::new(),
            element(),
        ));
        functions.push(function(
            &format!("__aura_full_{suffix}"),
            vec![
                borrow_param("shape", shape()),
                borrow_param("value", element()),
                borrow_param("dtype", int64()),
                borrow_param("device", int64()),
            ],
            node(),
        ));
    }
    let mut namespace = function_only_namespace("tensor", functions);
    // Device memory. `std/tensor.au` keeps one in each `Tensor[T]`.
    let memory = class_info("tensor", "Node");
    namespace
        .classes
        .insert(memory.decl.name.clone(), memory.clone());
    namespace
        .all_classes
        .insert(memory.decl.name.clone(), memory);
    namespace
}

/// The host part of `sync`: the lock cell and the atomic word that
/// `std/sync.au` builds `Mutex`, `AtomicInt`, `AtomicBool`, and `Map` on.
/// Both handles are Copy and Transfer, as a `Queue[T]` handle is: a copy
/// reaches the same shared state.
fn sync_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let unit = || type_ref("None", Vec::new());
    let cell = || type_ref("sync.Cell", Vec::new());
    let atom = || type_ref("sync.Atom", Vec::new());
    let payload = || type_ref("T", Vec::new());
    let atom_function = |name: &str, extra: Vec<Param>, result: TypeRef| {
        let mut params = vec![value_param("atom", atom())];
        params.extend(extra);
        function_info("sync", name, params, result)
    };
    let with_transfer_bounds = |mut info: FunctionInfo, params: &[&str]| {
        for param in params {
            info.decl
                .type_param_bounds
                .insert((*param).to_string(), vec![type_ref("Transfer", Vec::new())]);
            info.type_param_bounds.insert(
                (*param).to_string(),
                vec![aura_core::types::TraitBound {
                    trait_name: "Transfer".to_string(),
                    trait_args: Vec::new(),
                }],
            );
        }
        info
    };
    let mut namespace = function_only_namespace(
        "sync",
        vec![
            with_transfer_bounds(
                generic_function_info(
                    "sync",
                    "__aura_cell_new",
                    vec!["T"],
                    vec![own_param("value", payload())],
                    cell(),
                ),
                &["T"],
            ),
            with_transfer_bounds(
                generic_function_info(
                    "sync",
                    "__aura_cell_take",
                    vec!["T"],
                    vec![value_param("cell", cell())],
                    payload(),
                ),
                &["T"],
            ),
            with_transfer_bounds(
                generic_function_info(
                    "sync",
                    "__aura_cell_put",
                    vec!["T"],
                    vec![value_param("cell", cell()), own_param("value", payload())],
                    unit(),
                ),
                &["T"],
            ),
            {
                let mut info = with_transfer_bounds(
                    generic_function_info(
                        "sync",
                        "__aura_map_get",
                        vec!["K", "V"],
                        vec![
                            value_param("cell", cell()),
                            value_param("key", type_ref("K", Vec::new())),
                        ],
                        type_ref("Lookup", vec![type_ref("V", Vec::new())]),
                    ),
                    &["K", "V"],
                );
                info.signature
                    .rng_clone_safe_type_params
                    .insert("V".to_string());
                info
            },
            function_info(
                "sync",
                "__aura_cell_poisoned",
                vec![value_param("cell", cell())],
                boolean(),
            ),
            function_info(
                "sync",
                "__aura_atom_new",
                vec![value_param("value", int64())],
                atom(),
            ),
            atom_function("__aura_atom_load", Vec::new(), int64()),
            atom_function(
                "__aura_atom_store",
                vec![value_param("value", int64())],
                unit(),
            ),
            atom_function(
                "__aura_atom_add",
                vec![value_param("delta", int64())],
                int64(),
            ),
            atom_function(
                "__aura_atom_swap",
                vec![value_param("value", int64())],
                int64(),
            ),
            atom_function(
                "__aura_atom_compare_and_set",
                vec![
                    value_param("expected", int64()),
                    value_param("new", int64()),
                ],
                boolean(),
            ),
        ],
    );
    for name in ["Cell", "Atom"] {
        let mut handle = class_info("sync", name);
        handle.decl.copy = true;
        namespace.classes.insert(name.to_string(), handle.clone());
        namespace.all_classes.insert(name.to_string(), handle);
    }
    namespace
}

fn time_namespace() -> ModuleNamespace {
    let text = || type_ref("str", Vec::new());
    let int64 = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let duration = || type_ref("Duration", Vec::new());
    let tuple = |elements: Vec<TypeRef>| TypeRef::tuple(elements, false, builtin_span());
    let instant = || {
        vec![
            value_param("seconds", int64()),
            value_param("nanos", int64()),
            value_param("offset", int64()),
        ]
    };
    function_only_namespace(
        "time",
        vec![
            function_info(
                "time",
                "__aura_now",
                Vec::new(),
                tuple(vec![int64(), int64()]),
            ),
            function_info("time", "__aura_monotonic", Vec::new(), duration()),
            function_info(
                "time",
                "__aura_local_offset_minutes",
                vec![value_param("seconds", int64())],
                int64(),
            ),
            function_info(
                "time",
                "__aura_duration_seconds",
                vec![value_param("amount", duration())],
                int64(),
            ),
            function_info(
                "time",
                "__aura_duration_nanos",
                vec![value_param("amount", duration())],
                int64(),
            ),
            function_info(
                "time",
                "__aura_duration",
                vec![
                    value_param("seconds", int64()),
                    value_param("nanos", int64()),
                ],
                duration(),
            ),
            function_info("time", "__aura_rfc3339", instant(), text()),
            function_info(
                "time",
                "__aura_format",
                {
                    let mut params = instant();
                    params.push(value_param("pattern", text()));
                    params
                },
                text(),
            ),
            function_info(
                "time",
                "__aura_parse_rfc3339",
                vec![value_param("text", text())],
                boolean(),
            ),
            function_info(
                "time",
                "__aura_parse",
                vec![value_param("text", text()), value_param("pattern", text())],
                boolean(),
            ),
            function_info("time", "__aura_failed", Vec::new(), boolean()),
            function_info("time", "__aura_error", Vec::new(), text()),
            function_info("time", "__aura_parsed_seconds", Vec::new(), int64()),
            function_info("time", "__aura_parsed_nanos", Vec::new(), int64()),
            function_info("time", "__aura_parsed_offset", Vec::new(), int64()),
        ],
    )
}

fn tz_disambiguation_enum_info() -> EnumInfo {
    let variants = ["Strict", "Earlier", "Later", "Compatible"];
    EnumInfo {
        module_name: "tz".to_string(),
        decl: EnumDecl {
            public: true,
            name: "Disambiguation".to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|name| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: Vec::new(),
                    named_payloads: false,
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|name| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: Vec::new(),
                        named_payloads: false,
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn tz_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let text = || type_ref("str", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let str_list = || type_ref("list", vec![text()]);
    let tuple = |elements: Vec<TypeRef>| TypeRef::tuple(elements, false, builtin_span());
    let resolved_tuple = || tuple(vec![int64(), int64(), int64(), int64(), boolean(), text()]);
    let mut namespace = function_only_namespace(
        "tz",
        vec![
            function_info(
                "tz",
                "__aura_lookup",
                vec![value_param("name", text())],
                int64(),
            ),
            function_info(
                "tz",
                "__aura_local",
                vec![value_param("kind", int64())],
                int64(),
            ),
            function_info(
                "tz",
                "__aura_name",
                vec![value_param("zone_id", int64())],
                text(),
            ),
            function_info(
                "tz",
                "__aura_available",
                vec![value_param("kind", int64())],
                str_list(),
            ),
            function_info(
                "tz",
                "__aura_offset_info",
                vec![
                    value_param("zone_id", int64()),
                    value_param("seconds", int64()),
                    value_param("nanos", int64()),
                ],
                tuple(vec![int64(), boolean(), text()]),
            ),
            function_info(
                "tz",
                "__aura_resolve",
                vec![
                    value_param("zone_id", int64()),
                    value_param("year", int64()),
                    value_param("month", int64()),
                    value_param("day", int64()),
                    value_param("hour", int64()),
                    value_param("minute", int64()),
                    value_param("second", int64()),
                    value_param("nanosecond", int64()),
                    value_param("mode", int64()),
                ],
                resolved_tuple(),
            ),
            function_info(
                "tz",
                "__aura_format",
                vec![
                    value_param("zone_id", int64()),
                    value_param("seconds", int64()),
                    value_param("nanos", int64()),
                    value_param("pattern", text()),
                ],
                tuple(vec![boolean(), text()]),
            ),
            function_info(
                "tz",
                "__aura_iso_string",
                vec![
                    value_param("zone_id", int64()),
                    value_param("seconds", int64()),
                    value_param("nanos", int64()),
                ],
                text(),
            ),
            function_info(
                "tz",
                "__aura_parse",
                vec![
                    value_param("zone_id", int64()),
                    value_param("text", text()),
                    value_param("pattern", text()),
                    value_param("mode", int64()),
                ],
                resolved_tuple(),
            ),
        ],
    );
    let disambiguation = tz_disambiguation_enum_info();
    namespace
        .enums
        .insert("Disambiguation".to_string(), disambiguation.clone());
    namespace
        .all_enums
        .insert("Disambiguation".to_string(), disambiguation);
    namespace
}

fn control_namespace() -> ModuleNamespace {
    let result_type = type_ref(
        "Result",
        vec![type_ref("T", Vec::new()), type_ref("E", Vec::new())],
    );
    function_only_namespace(
        "control",
        vec![generic_function_info(
            "control",
            "retry",
            vec!["T", "E"],
            vec![
                borrow_param(
                    "worker",
                    TypeRef::function(Vec::new(), result_type.clone(), builtin_span()),
                ),
                value_param_with_default(
                    "max_attempts",
                    type_ref("int32", Vec::new()),
                    int_expr(3),
                ),
                value_param_with_default(
                    "initial_backoff",
                    type_ref("Duration", Vec::new()),
                    duration_expr(0),
                ),
            ],
            result_type,
        )],
    )
}

fn function_only_namespace(name: &str, functions: Vec<FunctionInfo>) -> ModuleNamespace {
    let functions = functions
        .into_iter()
        .map(|function| (function.decl.name.clone(), function))
        .collect::<BTreeMap<_, _>>();
    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: name.to_string(),
        path: name.to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: BTreeMap::new(),
        enums: BTreeMap::new(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: BTreeMap::new(),
        all_enums: BTreeMap::new(),
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn sys_namespace() -> ModuleNamespace {
    function_only_namespace(
        "sys",
        vec![
            function_info(
                "sys",
                "args",
                Vec::new(),
                type_ref("list", vec![type_ref("str", Vec::new())]),
            ),
            function_info(
                "sys",
                "env",
                vec![value_param("name", type_ref("str", Vec::new()))],
                optional_type_ref(type_ref("str", Vec::new())),
            ),
            function_info(
                "sys",
                "current_dir",
                Vec::new(),
                result_type_ref(type_ref("str", Vec::new())),
            ),
            function_info(
                "sys",
                "unix_time_ms",
                Vec::new(),
                type_ref("int64", Vec::new()),
            ),
            function_info(
                "sys",
                "monotonic_time_ms",
                Vec::new(),
                type_ref("int64", Vec::new()),
            ),
        ],
    )
}

fn path_namespace() -> ModuleNamespace {
    let string = || type_ref("str", Vec::new());
    let optional_string = || optional_type_ref(string());
    function_only_namespace(
        "path",
        vec![
            function_info(
                "path",
                "join",
                vec![
                    value_param("base", string()),
                    value_param("child", string()),
                ],
                string(),
            ),
            function_info(
                "path",
                "parent",
                vec![value_param("path", string())],
                optional_string(),
            ),
            function_info(
                "path",
                "file_name",
                vec![value_param("path", string())],
                optional_string(),
            ),
            function_info(
                "path",
                "extension",
                vec![value_param("path", string())],
                optional_string(),
            ),
            function_info(
                "path",
                "is_absolute",
                vec![value_param("path", string())],
                type_ref("bool", Vec::new()),
            ),
        ],
    )
}

/// The `mem` module: reads and writes at a raw address, with volatile and
/// atomic forms (ADR-0095).
fn mem_namespace() -> ModuleNamespace {
    let unsigned = |bits: u32| type_ref(&format!("uint{bits}"), Vec::new());
    let none = || type_ref("None", Vec::new());
    let address = || value_param("address", unsigned(64));
    let mut functions = Vec::new();
    functions.push(function_info(
        "mem",
        "__pointer_offset",
        vec![
            address(),
            value_param("count", type_ref("int64", Vec::new())),
            value_param("stride", unsigned(64)),
        ],
        unsigned(64),
    ));
    for kind in [
        "bool", "int8", "int16", "int32", "int64", "float32", "float64",
    ] {
        let ty = || type_ref(kind, Vec::new());
        for prefix in ["", "volatile_"] {
            functions.push(function_info(
                "mem",
                &format!("{prefix}read_{kind}"),
                vec![address()],
                ty(),
            ));
            functions.push(function_info(
                "mem",
                &format!("{prefix}write_{kind}"),
                vec![address(), value_param("value", ty())],
                none(),
            ));
        }
    }
    for bits in [8, 16, 32, 64] {
        for prefix in ["", "volatile_"] {
            functions.push(function_info(
                "mem",
                &format!("{prefix}read_uint{bits}"),
                vec![address()],
                unsigned(bits),
            ));
            functions.push(function_info(
                "mem",
                &format!("{prefix}write_uint{bits}"),
                vec![address(), value_param("value", unsigned(bits))],
                none(),
            ));
        }
    }
    let atomic_function = |name: &str, mut params: Vec<Param>, result| {
        let order_param = |name: &str, default: &str| {
            value_param_with_default(
                name,
                type_ref("str", Vec::new()),
                Expr {
                    kind: ExprKind::String(default.to_owned()),
                    span: builtin_span(),
                },
            )
        };
        params.push(order_param("order", "seq_cst"));
        if name.starts_with("atomic_compare_exchange") {
            params.push(order_param("failure_order", ""));
        }
        function_info("mem", name, params, result)
    };
    for bits in [8, 16, 32, 64] {
        let value = || value_param("value", unsigned(bits));
        functions.push(atomic_function(
            &format!("atomic_load_uint{bits}"),
            vec![address()],
            unsigned(bits),
        ));
        functions.push(atomic_function(
            &format!("atomic_store_uint{bits}"),
            vec![address(), value()],
            none(),
        ));
        for name in ["atomic_swap", "atomic_add"] {
            functions.push(atomic_function(
                &format!("{name}_uint{bits}"),
                vec![address(), value()],
                unsigned(bits),
            ));
        }
        functions.push(atomic_function(
            &format!("atomic_compare_exchange_uint{bits}"),
            vec![
                address(),
                value_param("expected", unsigned(bits)),
                value_param("replacement", unsigned(bits)),
            ],
            unsigned(bits),
        ));
    }
    functions.push(atomic_function("fence", Vec::new(), none()));
    // The allocation functions (ADR-0128).
    let word = |name: &str| value_param(name, unsigned(64));
    functions.push(function_info(
        "mem",
        "alloc",
        vec![word("size"), word("align")],
        unsigned(64),
    ));
    functions.push(function_info(
        "mem",
        "free",
        vec![address(), word("size"), word("align")],
        none(),
    ));
    functions.push(function_info(
        "mem",
        "realloc",
        vec![address(), word("old_size"), word("align"), word("new_size")],
        unsigned(64),
    ));
    functions.push(function_info(
        "mem",
        "heap_add_region",
        vec![word("start"), word("size")],
        none(),
    ));
    functions.push(function_info(
        "mem",
        "heap_free_bytes",
        Vec::new(),
        unsigned(64),
    ));
    function_only_namespace("mem", functions)
}

fn math_namespace() -> ModuleNamespace {
    let float = || type_ref("float64", Vec::new());
    let unary_float =
        |name| function_info("math", name, vec![value_param("value", float())], float());
    let unary_int = |name| {
        function_info(
            "math",
            name,
            vec![value_param("value", float())],
            type_ref("int64", Vec::new()),
        )
    };
    let binary_float = |name, first, second| {
        function_info(
            "math",
            name,
            vec![value_param(first, float()), value_param(second, float())],
            float(),
        )
    };
    let predicate = |name| {
        function_info(
            "math",
            name,
            vec![value_param("value", float())],
            type_ref("bool", Vec::new()),
        )
    };
    let integer = |name, params: &[&str]| {
        function_info(
            "math",
            name,
            params
                .iter()
                .map(|param| value_param(param, type_ref("int64", Vec::new())))
                .collect(),
            type_ref("int64", Vec::new()),
        )
    };
    let mut namespace = function_only_namespace(
        "math",
        vec![
            unary_int("floor"),
            unary_int("ceil"),
            unary_int("trunc"),
            function_info(
                "math",
                "pow",
                vec![
                    value_param("base", float()),
                    value_param("exponent", float()),
                ],
                float(),
            ),
            unary_float("exp"),
            unary_float("log"),
            unary_float("log2"),
            unary_float("log10"),
            unary_float("sin"),
            unary_float("cos"),
            unary_float("tan"),
            unary_float("sqrt"),
            unary_float("cbrt"),
            unary_float("asin"),
            unary_float("acos"),
            unary_float("atan"),
            unary_float("sinh"),
            unary_float("cosh"),
            unary_float("tanh"),
            unary_float("asinh"),
            unary_float("acosh"),
            unary_float("atanh"),
            unary_float("expm1"),
            unary_float("log1p"),
            unary_float("degrees"),
            unary_float("radians"),
            binary_float("atan2", "y", "x"),
            binary_float("hypot", "x", "y"),
            binary_float("copysign", "magnitude", "sign"),
            predicate("is_nan"),
            predicate("is_inf"),
            predicate("is_finite"),
            integer("gcd", &["left", "right"]),
            integer("lcm", &["left", "right"]),
            integer("isqrt", &["value"]),
            integer("factorial", &["value"]),
            integer("comb", &["count", "chosen"]),
            integer("perm", &["count", "chosen"]),
        ],
    );
    let constants = [
        ("pi", 0x4009_21fb_5444_2d18_u64),
        ("e", 0x4005_bf0a_8b14_5769_u64),
        ("tau", 0x4019_21fb_5444_2d18_u64),
        ("inf", 0x7ff0_0000_0000_0000_u64),
        ("nan", 0x7ff8_0000_0000_0000_u64),
    ]
    .into_iter()
    .map(|(name, bits)| (name.to_string(), builtin_float_constant("math", name, bits)))
    .collect::<BTreeMap<_, _>>();
    namespace.constants = constants.clone();
    namespace.all_constants = constants;
    namespace
}

fn serialization_namespace(name: &str) -> ModuleNamespace {
    let result_string = || {
        type_ref(
            "Result",
            vec![type_ref("str", Vec::new()), type_ref("str", Vec::new())],
        )
    };
    let result_map = || {
        type_ref(
            "Result",
            vec![string_map_type_ref(), type_ref("str", Vec::new())],
        )
    };
    function_only_namespace(
        name,
        vec![
            function_info(
                name,
                "is_valid",
                vec![value_param("text", type_ref("str", Vec::new()))],
                type_ref("bool", Vec::new()),
            ),
            function_info(
                name,
                "stringify_map",
                vec![value_param("value", string_map_type_ref())],
                result_string(),
            ),
            function_info(
                name,
                "parse_string_map",
                vec![value_param("text", type_ref("str", Vec::new()))],
                result_map(),
            ),
        ],
    )
}

fn builtin_enum_info(
    module_name: &str,
    enum_name: &str,
    variants: Vec<(&str, Vec<EnumPayloadFieldDecl>, bool)>,
) -> EnumInfo {
    EnumInfo {
        module_name: module_name.to_string(),
        decl: EnumDecl {
            public: true,
            name: enum_name.to_string(),
            type_params: Vec::new(),
            type_param_bounds: BTreeMap::new(),
            variants: variants
                .iter()
                .map(|(name, payloads, named_payloads)| EnumVariantDecl {
                    name: (*name).to_string(),
                    payloads: payloads.clone(),
                    named_payloads: *named_payloads,
                    span: builtin_span(),
                })
                .collect(),
            span: builtin_span(),
            doc: None,
        },
        type_param_bounds: BTreeMap::new(),
        variants: variants
            .into_iter()
            .map(|(name, payloads, named_payloads)| {
                (
                    name.to_string(),
                    EnumVariantInfo {
                        payloads: payloads
                            .into_iter()
                            .map(|payload| EnumPayloadFieldInfo {
                                name: payload.name,
                                ty: lower_type_ref(&payload.ty),
                                span: payload.span,
                            })
                            .collect(),
                        named_payloads,
                        span: builtin_span(),
                    },
                )
            })
            .collect(),
    }
}

fn json_value_type_ref() -> TypeRef {
    type_ref("json.Value", Vec::new())
}

fn json_value_enum_info() -> EnumInfo {
    let positional = |ty| {
        vec![EnumPayloadFieldDecl {
            name: None,
            ty,
            span: builtin_span(),
        }]
    };
    builtin_enum_info(
        "json",
        "Value",
        vec![
            ("Null", Vec::new(), false),
            ("Bool", positional(type_ref("bool", Vec::new())), false),
            ("Int", positional(type_ref("int64", Vec::new())), false),
            ("Float", positional(type_ref("float64", Vec::new())), false),
            ("String", positional(type_ref("str", Vec::new())), false),
            (
                "Array",
                positional(type_ref("list", vec![json_value_type_ref()])),
                false,
            ),
            (
                "Object",
                positional(type_ref(
                    "dict",
                    vec![type_ref("str", Vec::new()), json_value_type_ref()],
                )),
                false,
            ),
        ],
    )
}

fn json_error_enum_info() -> EnumInfo {
    let named = |name: &str, ty| EnumPayloadFieldDecl {
        name: Some(name.to_string()),
        ty,
        span: builtin_span(),
    };
    let location = || {
        vec![
            named("line", type_ref("int32", Vec::new())),
            named("column", type_ref("int32", Vec::new())),
        ]
    };
    let mut syntax = vec![named("message", type_ref("str", Vec::new()))];
    syntax.extend(location());
    let mut nesting = vec![named("limit", type_ref("int32", Vec::new()))];
    nesting.extend(location());
    builtin_enum_info(
        "json",
        "Error",
        vec![
            ("Syntax", syntax, true),
            ("NumberOutOfRange", location(), true),
            ("NestingTooDeep", nesting, true),
            (
                "InputTooLarge",
                vec![
                    named("actual_bytes", type_ref("int64", Vec::new())),
                    named("limit_bytes", type_ref("int64", Vec::new())),
                ],
                true,
            ),
        ],
    )
}

fn json_namespace() -> ModuleNamespace {
    let option = |inner| optional_type_ref(inner);
    let json_value = json_value_type_ref;
    let functions_to_add = vec![
        function_info(
            "json",
            "parse",
            vec![value_param("text", type_ref("str", Vec::new()))],
            type_ref(
                "Result",
                vec![json_value(), type_ref("json.Error", Vec::new())],
            ),
        ),
        function_info(
            "json",
            "dumps",
            vec![
                value_param("value", json_value()),
                value_param_with_default(
                    "indent",
                    option(type_ref("int64", Vec::new())),
                    name_expr("None"),
                ),
            ],
            type_ref("str", Vec::new()),
        ),
        function_info(
            "json",
            "is_null",
            vec![borrow_param("value", json_value())],
            type_ref("bool", Vec::new()),
        ),
        function_info(
            "json",
            "as_bool",
            vec![borrow_param("value", json_value())],
            option(type_ref("bool", Vec::new())),
        ),
        function_info(
            "json",
            "as_int",
            vec![borrow_param("value", json_value())],
            option(type_ref("int64", Vec::new())),
        ),
        function_info(
            "json",
            "as_float",
            vec![borrow_param("value", json_value())],
            option(type_ref("float64", Vec::new())),
        ),
        function_info(
            "json",
            "into_string",
            vec![own_param("value", json_value())],
            option(type_ref("str", Vec::new())),
        ),
        function_info(
            "json",
            "into_array",
            vec![own_param("value", json_value())],
            option(type_ref("list", vec![json_value()])),
        ),
        function_info(
            "json",
            "into_object",
            vec![own_param("value", json_value())],
            option(type_ref(
                "dict",
                vec![type_ref("str", Vec::new()), json_value()],
            )),
        ),
        // The parts of a value that fits the type a derived codec decodes
        // (see `aura_runtime::json_typed_parts`).
        function_info(
            "json",
            "__aura_typed_parts",
            vec![
                borrow_param("value", json_value()),
                borrow_param("shape", type_ref("str", Vec::new())),
            ],
            TypeRef::tuple(
                vec![
                    type_ref("list", vec![type_ref("int64", Vec::new())]),
                    type_ref("list", vec![type_ref("float64", Vec::new())]),
                    type_ref("list", vec![type_ref("str", Vec::new())]),
                    type_ref("list", vec![json_value()]),
                ],
                false,
                builtin_span(),
            ),
        ),
    ];

    let mut functions = serialization_namespace("json").functions;
    functions.extend(
        functions_to_add
            .into_iter()
            .map(|function| (function.decl.name.clone(), function)),
    );
    let value = json_value_enum_info();
    let error = json_error_enum_info();
    let enums = BTreeMap::from([
        (value.decl.name.clone(), value),
        (error.decl.name.clone(), error),
    ]);
    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "json".to_string(),
        path: "json".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: BTreeMap::new(),
        enums: enums.clone(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: BTreeMap::new(),
        all_enums: enums,
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn bytes_vec_type_ref() -> TypeRef {
    type_ref("list", vec![type_ref("uint8", Vec::new())])
}

fn bytes_error_enum_info() -> EnumInfo {
    let named = |name: &str, ty| EnumPayloadFieldDecl {
        name: Some(name.to_string()),
        ty,
        span: builtin_span(),
    };
    builtin_enum_info(
        "bytes",
        "Error",
        vec![
            (
                "InvalidUtf8",
                vec![named("index", type_ref("int32", Vec::new()))],
                true,
            ),
            (
                "InvalidHexLength",
                vec![named("length", type_ref("int32", Vec::new()))],
                true,
            ),
            (
                "InvalidHexDigit",
                vec![
                    named("index", type_ref("int32", Vec::new())),
                    named("byte", type_ref("uint8", Vec::new())),
                ],
                true,
            ),
            (
                "InvalidBase64",
                vec![named("index", type_ref("int32", Vec::new()))],
                true,
            ),
        ],
    )
}

/// Why `bytes.encode` or `bytes.decode` did not convert.
fn bytes_encoding_error_enum_info() -> EnumInfo {
    let named = |name: &str, ty| EnumPayloadFieldDecl {
        name: Some(name.to_string()),
        ty,
        span: builtin_span(),
    };
    builtin_enum_info(
        "bytes",
        "EncodingError",
        vec![
            (
                "Unknown",
                vec![named("name", type_ref("str", Vec::new()))],
                true,
            ),
            (
                "Invalid",
                vec![named("index", type_ref("int64", Vec::new()))],
                true,
            ),
            (
                "Unencodable",
                vec![named("index", type_ref("int64", Vec::new()))],
                true,
            ),
        ],
    )
}

fn bytes_namespace() -> ModuleNamespace {
    let bytes_result = || {
        type_ref(
            "Result",
            vec![bytes_vec_type_ref(), type_ref("bytes.Error", Vec::new())],
        )
    };
    let functions = vec![
        function_info(
            "bytes",
            "hex_encode",
            vec![value_param("value", bytes_vec_type_ref())],
            type_ref("str", Vec::new()),
        ),
        function_info(
            "bytes",
            "hex_decode",
            vec![value_param("text", type_ref("str", Vec::new()))],
            bytes_result(),
        ),
        function_info(
            "bytes",
            "base64_encode",
            vec![value_param("value", bytes_vec_type_ref())],
            type_ref("str", Vec::new()),
        ),
        function_info(
            "bytes",
            "base64_decode",
            vec![value_param("text", type_ref("str", Vec::new()))],
            bytes_result(),
        ),
        function_info(
            "bytes",
            "sha256",
            vec![value_param("value", bytes_vec_type_ref())],
            bytes_vec_type_ref(),
        ),
        function_info(
            "bytes",
            "sha256_string",
            vec![value_param("text", type_ref("str", Vec::new()))],
            bytes_vec_type_ref(),
        ),
        function_info(
            "bytes",
            "starts_with",
            vec![
                value_param("value", bytes_vec_type_ref()),
                value_param("prefix", bytes_vec_type_ref()),
            ],
            type_ref("bool", Vec::new()),
        ),
        function_info(
            "bytes",
            "ends_with",
            vec![
                value_param("value", bytes_vec_type_ref()),
                value_param("suffix", bytes_vec_type_ref()),
            ],
            type_ref("bool", Vec::new()),
        ),
        function_info(
            "bytes",
            "find",
            vec![
                value_param("value", bytes_vec_type_ref()),
                value_param("needle", bytes_vec_type_ref()),
            ],
            optional_type_ref(type_ref("int64", Vec::new())),
        ),
        function_info(
            "bytes",
            "encode",
            vec![
                value_param("text", type_ref("str", Vec::new())),
                value_param("encoding", type_ref("str", Vec::new())),
            ],
            type_ref(
                "Result",
                vec![
                    bytes_vec_type_ref(),
                    type_ref("bytes.EncodingError", Vec::new()),
                ],
            ),
        ),
        function_info(
            "bytes",
            "decode",
            vec![
                value_param("value", bytes_vec_type_ref()),
                value_param("encoding", type_ref("str", Vec::new())),
            ],
            type_ref(
                "Result",
                vec![
                    type_ref("str", Vec::new()),
                    type_ref("bytes.EncodingError", Vec::new()),
                ],
            ),
        ),
        function_info(
            "bytes",
            "hmac_sha256",
            vec![
                value_param("key", bytes_vec_type_ref()),
                value_param("message", bytes_vec_type_ref()),
            ],
            bytes_vec_type_ref(),
        ),
        function_info(
            "bytes",
            "constant_time_eq",
            vec![
                value_param("left", bytes_vec_type_ref()),
                value_param("right", bytes_vec_type_ref()),
            ],
            type_ref("bool", Vec::new()),
        ),
    ]
    .into_iter()
    .map(|function| (function.decl.name.clone(), function))
    .collect::<BTreeMap<_, _>>();
    let error = bytes_error_enum_info();
    let encoding_error = bytes_encoding_error_enum_info();
    let enums = BTreeMap::from([
        (error.decl.name.clone(), error),
        (encoding_error.decl.name.clone(), encoding_error),
    ]);
    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "bytes".to_string(),
        path: "bytes".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: BTreeMap::new(),
        enums: enums.clone(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: BTreeMap::new(),
        all_enums: enums,
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn gzip_error_enum_info() -> EnumInfo {
    let named = |name: &str, ty| EnumPayloadFieldDecl {
        name: Some(name.to_string()),
        ty,
        span: builtin_span(),
    };
    builtin_enum_info(
        "gzip",
        "Error",
        vec![
            (
                "InvalidData",
                vec![named("message", type_ref("str", Vec::new()))],
                true,
            ),
            (
                "OutputTooLarge",
                vec![named("limit_bytes", type_ref("int64", Vec::new()))],
                true,
            ),
        ],
    )
}

/// `gzip`: whole-buffer gzip compression and decompression.
fn gzip_namespace() -> ModuleNamespace {
    let functions = vec![
        function_info(
            "gzip",
            "compress",
            vec![
                value_param("data", bytes_vec_type_ref()),
                value_param_with_default(
                    "level",
                    type_ref("int64", Vec::new()),
                    int_expr(aura_runtime::gzip_codec::DEFAULT_GZIP_LEVEL as u128),
                ),
            ],
            bytes_vec_type_ref(),
        ),
        function_info(
            "gzip",
            "decompress",
            vec![
                value_param("data", bytes_vec_type_ref()),
                value_param_with_default(
                    "max_bytes",
                    type_ref("int64", Vec::new()),
                    int_expr(aura_runtime::gzip_codec::DEFAULT_GZIP_MAX_BYTES as u128),
                ),
            ],
            type_ref(
                "Result",
                vec![bytes_vec_type_ref(), type_ref("gzip.Error", Vec::new())],
            ),
        ),
    ]
    .into_iter()
    .map(|function| (function.decl.name.clone(), function))
    .collect::<BTreeMap<_, _>>();
    let error = gzip_error_enum_info();
    let enums = BTreeMap::from([(error.decl.name.clone(), error)]);
    ModuleNamespace {
        union_injections: Default::default(),
        narrowed_reads: Default::default(),
        type_param_calls: Default::default(),
        all_aliases: BTreeMap::new(),
        aliases: BTreeMap::new(),
        constants: BTreeMap::new(),
        all_constants: BTreeMap::new(),
        imported_constants: BTreeMap::new(),
        name: "gzip".to_string(),
        path: "gzip".to_string(),
        source_path: None,
        modules: BTreeMap::new(),
        functions: functions.clone(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: BTreeMap::new(),
        enums: enums.clone(),
        traits: BTreeMap::new(),
        trait_impls: Vec::new(),
        all_functions: functions,
        all_extern_functions: BTreeMap::new(),
        all_opaque_handles: BTreeMap::new(),
        all_classes: BTreeMap::new(),
        all_enums: enums,
        all_traits: BTreeMap::new(),
        imported_modules: BTreeMap::new(),
        closures: BTreeMap::new(),
        comprehensions: BTreeMap::new(),
    }
}

fn telemetry_namespace(name: &str) -> ModuleNamespace {
    let functions = match name {
        "metrics" => vec![
            function_info(
                name,
                "increment",
                vec![
                    value_param("name", type_ref("str", Vec::new())),
                    value_param("value", type_ref("int64", Vec::new())),
                ],
                type_ref("None", Vec::new()),
            ),
            function_info(
                name,
                "get",
                vec![value_param("name", type_ref("str", Vec::new()))],
                type_ref("int64", Vec::new()),
            ),
            function_info(name, "reset", Vec::new(), type_ref("None", Vec::new())),
        ],
        "log" => ["debug", "info", "warn", "error"]
            .into_iter()
            .map(|level| {
                function_info(
                    name,
                    level,
                    vec![
                        value_param("message", type_ref("str", Vec::new())),
                        value_param("fields", string_map_type_ref()),
                    ],
                    type_ref("None", Vec::new()),
                )
            })
            .collect(),
        "trace" => vec![function_info(
            name,
            "event",
            vec![
                value_param("name", type_ref("str", Vec::new())),
                value_param("fields", string_map_type_ref()),
            ],
            type_ref("None", Vec::new()),
        )],
        _ => unreachable!("unknown telemetry namespace"),
    };
    function_only_namespace(name, functions)
}

/// The host functions under the Aura source of `numbers` (`std/numbers.au`).
/// Most host calls take a scalar and magnitude words, plus an exponent for
/// a decimal. Large results use the wire list described in `numbers_host.rs`.
fn numbers_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let float64 = || type_ref("float64", Vec::new());
    let text = || type_ref("str", Vec::new());
    let words = || type_ref("list", vec![type_ref("uint64", Vec::new())]);
    let integer = |name: &str| {
        vec![
            value_param(&format!("{name}_small"), int64()),
            borrow_param(&format!("{name}_digits"), words()),
        ]
    };
    let decimal = |name: &str| {
        let mut params = integer(name);
        params.push(value_param(&format!("{name}_exponent"), int64()));
        params
    };
    let function = |name: &str, groups: Vec<Vec<Param>>, result: TypeRef| {
        function_info(
            "numbers",
            name,
            groups.into_iter().flatten().collect(),
            result,
        )
    };
    let scalar = |name: &str, kind: TypeRef| vec![value_param(name, kind)];
    function_only_namespace(
        "numbers",
        vec![
            function(
                "__aura_big_add_words",
                vec![vec![
                    borrow_param("left", words()),
                    borrow_param("right", words()),
                ]],
                words(),
            ),
            function(
                "__aura_small_pow_mod",
                vec![
                    scalar("base", int64()),
                    scalar("exponent", int64()),
                    scalar("modulus", int64()),
                ],
                int64(),
            ),
            function(
                "__aura_big_binary",
                vec![scalar("op", int64()), integer("left"), integer("right")],
                words(),
            ),
            function(
                "__aura_big_compare",
                vec![integer("left"), integer("right")],
                int64(),
            ),
            function(
                "__aura_big_pow_mod",
                vec![integer("base"), integer("exponent"), integer("modulus")],
                words(),
            ),
            function(
                "__aura_big_unary",
                vec![scalar("op", int64()), integer("value")],
                words(),
            ),
            function("__aura_big_bits", vec![integer("value")], int64()),
            function(
                "__aura_big_parse",
                vec![vec![borrow_param("text", text())], scalar("radix", int64())],
                words(),
            ),
            function(
                "__aura_big_format",
                vec![integer("value"), scalar("radix", int64())],
                text(),
            ),
            function("__aura_big_to_float", vec![integer("value")], float64()),
            function(
                "__aura_big_from_float",
                vec![scalar("value", float64())],
                words(),
            ),
            function(
                "__aura_dec_binary",
                vec![
                    scalar("op", int64()),
                    decimal("left"),
                    decimal("right"),
                    scalar("digits", int64()),
                    scalar("rounding", int64()),
                ],
                words(),
            ),
            function(
                "__aura_dec_compare",
                vec![decimal("left"), decimal("right")],
                int64(),
            ),
            function(
                "__aura_dec_round",
                vec![
                    decimal("value"),
                    scalar("places", int64()),
                    scalar("rounding", int64()),
                ],
                words(),
            ),
            function(
                "__aura_dec_integer",
                vec![decimal("value"), scalar("rounding", int64())],
                words(),
            ),
            function("__aura_dec_normalize", vec![decimal("value")], words()),
            function(
                "__aura_dec_parse",
                vec![vec![borrow_param("text", text())]],
                words(),
            ),
            function(
                "__aura_dec_format",
                vec![decimal("value"), scalar("places", int64())],
                text(),
            ),
            function("__aura_dec_to_float", vec![decimal("value")], float64()),
            function(
                "__aura_dec_from_float",
                vec![scalar("value", float64())],
                words(),
            ),
            function(
                "__aura_dec_sqrt",
                vec![decimal("value"), scalar("digits", int64())],
                words(),
            ),
        ],
    )
}

fn zip_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let text = || type_ref("str", Vec::new());
    let none = || type_ref("None", Vec::new());
    let bytes = || type_ref("list", vec![type_ref("uint8", Vec::new())]);
    let str_list = || type_ref("list", vec![text()]);
    let int_list = || type_ref("list", vec![int64()]);
    let tuple = |items: Vec<TypeRef>| TypeRef::tuple(items, false, builtin_span());
    let status_handle = || tuple(vec![int64(), int64(), text(), text()]);
    let status_bytes = || tuple(vec![int64(), bytes(), int64(), text()]);
    let status_str = || tuple(vec![int64(), text(), int64(), text()]);
    let status_chunk = || tuple(vec![int64(), boolean(), bytes(), int64(), text()]);
    let status_extract = || tuple(vec![int64(), int_list(), int64(), text(), text()]);
    let entries_ret = || tuple(vec![int64(), str_list(), int_list(), text()]);

    function_only_namespace(
        "zip",
        vec![
            function_info(
                "zip",
                "__aura_open",
                vec![borrow_param("path", text())],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_open_bytes",
                vec![borrow_param("data", bytes())],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_entries",
                vec![value_param("handle", int64())],
                entries_ret(),
            ),
            function_info(
                "zip",
                "__aura_read_entry",
                vec![
                    value_param("handle", int64()),
                    borrow_param("name", text()),
                    value_param("max_bytes", int64()),
                ],
                status_bytes(),
            ),
            function_info(
                "zip",
                "__aura_read_entry_string",
                vec![
                    value_param("handle", int64()),
                    borrow_param("name", text()),
                    value_param("max_bytes", int64()),
                ],
                status_str(),
            ),
            function_info(
                "zip",
                "__aura_open_entry",
                vec![value_param("handle", int64()), borrow_param("name", text())],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_entry_read_chunk",
                vec![
                    value_param("handle", int64()),
                    value_param("max_bytes", int64()),
                ],
                status_chunk(),
            ),
            function_info(
                "zip",
                "__aura_entry_read_all",
                vec![
                    value_param("handle", int64()),
                    value_param("max_bytes", int64()),
                ],
                status_bytes(),
            ),
            function_info(
                "zip",
                "__aura_entry_close",
                vec![value_param("handle", int64())],
                none(),
            ),
            function_info(
                "zip",
                "__aura_extract_all",
                vec![
                    value_param("handle", int64()),
                    borrow_param("target_dir", text()),
                    value_param("max_total_bytes", int64()),
                    value_param("max_entries", int64()),
                    value_param("max_entry_bytes", int64()),
                    value_param("allow_symlinks", boolean()),
                ],
                status_extract(),
            ),
            function_info(
                "zip",
                "__aura_close_reader",
                vec![value_param("handle", int64())],
                none(),
            ),
            function_info(
                "zip",
                "__aura_create",
                vec![borrow_param("path", text())],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_writer_add_bytes",
                vec![
                    value_param("handle", int64()),
                    borrow_param("name", text()),
                    borrow_param("data", bytes()),
                    value_param("method", int64()),
                ],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_writer_add_file",
                vec![
                    value_param("handle", int64()),
                    borrow_param("archive_name", text()),
                    borrow_param("source_path", text()),
                    value_param("method", int64()),
                ],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_writer_add_dir",
                vec![value_param("handle", int64()), borrow_param("name", text())],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_writer_finish",
                vec![value_param("handle", int64())],
                status_handle(),
            ),
            function_info(
                "zip",
                "__aura_writer_close",
                vec![value_param("handle", int64())],
                none(),
            ),
        ],
    )
}

fn tar_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let text = || type_ref("str", Vec::new());
    let none = || type_ref("None", Vec::new());
    let bytes = || type_ref("list", vec![type_ref("uint8", Vec::new())]);
    let str_list = || type_ref("list", vec![text()]);
    let int_list = || type_ref("list", vec![int64()]);
    let tuple = |items: Vec<TypeRef>| TypeRef::tuple(items, false, builtin_span());
    let status_handle = || tuple(vec![int64(), int64(), text(), text()]);
    let status_bytes = || tuple(vec![int64(), bytes(), int64(), text()]);
    let status_str = || tuple(vec![int64(), text(), int64(), text()]);
    let status_chunk = || tuple(vec![int64(), boolean(), bytes(), int64(), text()]);
    let status_extract = || tuple(vec![int64(), int_list(), int64(), text(), text()]);
    let next_ret = || {
        tuple(vec![
            int64(),
            boolean(),
            int64(),
            text(),
            int64(),
            int64(),
            text(),
            text(),
        ])
    };
    let entries_ret = || tuple(vec![int64(), str_list(), str_list(), int_list(), text()]);

    function_only_namespace(
        "tar",
        vec![
            function_info(
                "tar",
                "__aura_open_zst",
                vec![
                    borrow_param("path", text()),
                    value_param("max_bytes", int64()),
                ],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_open_zst_bytes",
                vec![
                    borrow_param("data", bytes()),
                    value_param("max_bytes", int64()),
                ],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_create_zst",
                vec![borrow_param("path", text()), value_param("level", int64())],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_open",
                vec![borrow_param("path", text()), value_param("gzip", boolean())],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_open_bytes",
                vec![
                    borrow_param("data", bytes()),
                    value_param("gzip", boolean()),
                ],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_next_entry",
                vec![value_param("handle", int64())],
                next_ret(),
            ),
            function_info(
                "tar",
                "__aura_entries",
                vec![value_param("handle", int64())],
                entries_ret(),
            ),
            function_info(
                "tar",
                "__aura_entry_read_chunk",
                vec![
                    value_param("handle", int64()),
                    value_param("max_bytes", int64()),
                ],
                status_chunk(),
            ),
            function_info(
                "tar",
                "__aura_entry_read_all",
                vec![
                    value_param("handle", int64()),
                    value_param("max_bytes", int64()),
                ],
                status_bytes(),
            ),
            function_info(
                "tar",
                "__aura_entry_read_string",
                vec![
                    value_param("handle", int64()),
                    value_param("max_bytes", int64()),
                ],
                status_str(),
            ),
            function_info(
                "tar",
                "__aura_entry_close",
                vec![value_param("handle", int64())],
                none(),
            ),
            function_info(
                "tar",
                "__aura_extract_all",
                vec![
                    value_param("handle", int64()),
                    borrow_param("target_dir", text()),
                    value_param("max_total_bytes", int64()),
                    value_param("max_entries", int64()),
                    value_param("max_entry_bytes", int64()),
                    value_param("allow_symlinks", boolean()),
                ],
                status_extract(),
            ),
            function_info(
                "tar",
                "__aura_close_reader",
                vec![value_param("handle", int64())],
                none(),
            ),
            function_info(
                "tar",
                "__aura_create",
                vec![
                    borrow_param("path", text()),
                    value_param("gzip", boolean()),
                    value_param("level", int64()),
                ],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_writer_add_bytes",
                vec![
                    value_param("handle", int64()),
                    borrow_param("name", text()),
                    borrow_param("data", bytes()),
                ],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_writer_add_file",
                vec![
                    value_param("handle", int64()),
                    borrow_param("archive_name", text()),
                    borrow_param("source_path", text()),
                ],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_writer_add_dir",
                vec![value_param("handle", int64()), borrow_param("name", text())],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_writer_finish",
                vec![value_param("handle", int64())],
                status_handle(),
            ),
            function_info(
                "tar",
                "__aura_writer_close",
                vec![value_param("handle", int64())],
                none(),
            ),
        ],
    )
}

fn sqlite_namespace() -> ModuleNamespace {
    let int64 = || type_ref("int64", Vec::new());
    let float64 = || type_ref("float64", Vec::new());
    let text = || type_ref("str", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let unit = || type_ref("None", Vec::new());
    let duration = || type_ref("Duration", Vec::new());
    let int_list = || type_ref("list", vec![int64()]);
    let float_list = || type_ref("list", vec![float64()]);
    let string_list = || type_ref("list", vec![text()]);
    let blob_list = || type_ref("list", vec![bytes_type_ref()]);
    let tuple = |elements: Vec<TypeRef>| TypeRef::tuple(elements, false, builtin_span());
    let unit_ret = || tuple(vec![int64(), int64(), int64(), text()]);
    let int_ret = || tuple(vec![int64(), int64(), int64(), int64(), text()]);
    let names_ret = || tuple(vec![int64(), int64(), int64(), string_list(), text()]);
    let rows_ret = || {
        tuple(vec![
            int64(),
            int64(),
            int64(),
            text(),
            int64(),
            int_list(),
            int_list(),
            float_list(),
            string_list(),
            blob_list(),
        ])
    };
    let packed_params = || {
        vec![
            borrow_param("tags", int_list()),
            borrow_param("ints", int_list()),
            borrow_param("floats", float_list()),
            borrow_param("texts", string_list()),
            borrow_param("blobs", blob_list()),
        ]
    };
    let named_packed_params = || {
        let mut params = vec![borrow_param("names", string_list())];
        params.extend(packed_params());
        params
    };
    let fn_def =
        |name: &str, params: Vec<Param>, ret: TypeRef| function_info("sqlite", name, params, ret);
    let with_prefix = |mut prefix: Vec<Param>, rest: Vec<Param>| {
        prefix.extend(rest);
        prefix
    };
    function_only_namespace(
        "sqlite",
        vec![
            fn_def("__aura_version", vec![value_param("kind", int64())], text()),
            fn_def(
                "__aura_open",
                vec![borrow_param("path", text()), value_param("mode", int64())],
                int_ret(),
            ),
            fn_def("__aura_close", vec![value_param("conn", int64())], unit()),
            fn_def(
                "__aura_is_closed",
                vec![value_param("conn", int64())],
                boolean(),
            ),
            fn_def(
                "__aura_busy_timeout",
                vec![
                    value_param("conn", int64()),
                    value_param("timeout", duration()),
                ],
                unit_ret(),
            ),
            fn_def(
                "__aura_last_insert_rowid",
                vec![value_param("conn", int64()), value_param("tx", int64())],
                int_ret(),
            ),
            fn_def(
                "__aura_changes",
                vec![value_param("conn", int64()), value_param("tx", int64())],
                int_ret(),
            ),
            fn_def(
                "__aura_in_transaction",
                vec![value_param("conn", int64())],
                int_ret(),
            ),
            fn_def(
                "__aura_execute",
                with_prefix(
                    vec![
                        value_param("conn", int64()),
                        value_param("tx", int64()),
                        borrow_param("sql", text()),
                    ],
                    packed_params(),
                ),
                int_ret(),
            ),
            fn_def(
                "__aura_execute_named",
                with_prefix(
                    vec![
                        value_param("conn", int64()),
                        value_param("tx", int64()),
                        borrow_param("sql", text()),
                    ],
                    named_packed_params(),
                ),
                int_ret(),
            ),
            fn_def(
                "__aura_execute_batch",
                vec![
                    value_param("conn", int64()),
                    value_param("tx", int64()),
                    borrow_param("sql", text()),
                ],
                unit_ret(),
            ),
            fn_def(
                "__aura_prepare",
                vec![
                    value_param("conn", int64()),
                    value_param("tx", int64()),
                    borrow_param("sql", text()),
                ],
                int_ret(),
            ),
            fn_def(
                "__aura_stmt_close",
                vec![value_param("conn", int64()), value_param("stmt", int64())],
                unit(),
            ),
            fn_def(
                "__aura_stmt_column_count",
                vec![value_param("conn", int64()), value_param("stmt", int64())],
                int_ret(),
            ),
            fn_def(
                "__aura_stmt_column_names",
                vec![value_param("conn", int64()), value_param("stmt", int64())],
                names_ret(),
            ),
            fn_def(
                "__aura_stmt_parameter_count",
                vec![value_param("conn", int64()), value_param("stmt", int64())],
                int_ret(),
            ),
            fn_def(
                "__aura_stmt_bind",
                with_prefix(
                    vec![value_param("conn", int64()), value_param("stmt", int64())],
                    packed_params(),
                ),
                unit_ret(),
            ),
            fn_def(
                "__aura_stmt_bind_named",
                with_prefix(
                    vec![value_param("conn", int64()), value_param("stmt", int64())],
                    named_packed_params(),
                ),
                unit_ret(),
            ),
            fn_def(
                "__aura_stmt_reset",
                vec![value_param("conn", int64()), value_param("stmt", int64())],
                unit_ret(),
            ),
            fn_def(
                "__aura_stmt_step",
                vec![value_param("conn", int64()), value_param("stmt", int64())],
                rows_ret(),
            ),
            fn_def(
                "__aura_stmt_execute",
                with_prefix(
                    vec![value_param("conn", int64()), value_param("stmt", int64())],
                    packed_params(),
                ),
                int_ret(),
            ),
            fn_def(
                "__aura_stmt_execute_named",
                with_prefix(
                    vec![value_param("conn", int64()), value_param("stmt", int64())],
                    named_packed_params(),
                ),
                int_ret(),
            ),
            fn_def(
                "__aura_stmt_query",
                with_prefix(
                    vec![value_param("conn", int64()), value_param("stmt", int64())],
                    packed_params(),
                ),
                rows_ret(),
            ),
            fn_def(
                "__aura_stmt_query_named",
                with_prefix(
                    vec![value_param("conn", int64()), value_param("stmt", int64())],
                    named_packed_params(),
                ),
                rows_ret(),
            ),
            fn_def(
                "__aura_tx_begin",
                vec![value_param("conn", int64()), value_param("mode", int64())],
                int_ret(),
            ),
            fn_def(
                "__aura_tx_commit",
                vec![value_param("conn", int64()), value_param("tx", int64())],
                unit_ret(),
            ),
            fn_def(
                "__aura_tx_rollback",
                vec![value_param("conn", int64()), value_param("tx", int64())],
                unit_ret(),
            ),
            fn_def(
                "__aura_tx_finish_drop",
                vec![value_param("conn", int64()), value_param("tx", int64())],
                unit(),
            ),
            fn_def(
                "__aura_tx_is_active",
                vec![value_param("conn", int64()), value_param("tx", int64())],
                boolean(),
            ),
        ],
    )
}

fn builtin_root_namespace(name: &str) -> Option<ModuleNamespace> {
    if let Some(namespace) = data_formats::namespace(name) {
        return Some(namespace);
    }
    match name {
        "build" => Some(build::namespace()),
        "io" => Some(io_namespace()),
        "fs" => Some(fs_namespace()),
        "net" => Some(net_namespace()),
        "process" => Some(process_namespace()),
        "random" => Some(random_namespace()),
        "control" => Some(control_namespace()),
        "sandbox" => Some(function_only_namespace("sandbox", Vec::new())),
        "sys" => Some(sys_namespace()),
        "path" => Some(path_namespace()),
        "math" => Some(math_namespace()),
        "mem" => Some(mem_namespace()),
        "bytes" => Some(bytes_namespace()),
        "crypto" => Some(crypto::namespace()),
        "csv" => Some(function_only_namespace("csv", Vec::new())),
        "gzip" => Some(gzip_namespace()),
        "image" => Some(image_namespace()),
        "regex" => Some(regex_namespace()),
        "numbers" => Some(numbers_namespace()),
        "http" => Some(http_namespace()),
        "time" => Some(time_namespace()),
        "tensor" => Some(tensor_namespace()),
        "sync" => Some(sync_namespace()),
        "json" => Some(json_namespace()),
        "iter" => Some(iter_namespace()),
        // The prelude's traits and implementations are Aura source in
        // `std/prelude.au`.
        "prelude" => Some(function_only_namespace("prelude", Vec::new())),
        // The lane classes are Aura source in `std/simd.au`.
        "simd" => Some(function_only_namespace(name, Vec::new())),
        "collections" => Some(collections_namespace()),
        "toml" => Some(serialization_namespace(name)),
        "log" | "metrics" | "trace" => Some(telemetry_namespace(name)),
        "tz" => Some(tz_namespace()),
        "sqlite" => Some(sqlite_namespace()),
        "zip" => Some(zip_namespace()),
        "tar" => Some(tar_namespace()),
        "zstd" => Some(zstd::namespace()),
        _ => None,
    }
}

const HOST_BUILTIN_MODULES: &[&str] = &[
    "sys",
    "path",
    "math",
    "mem",
    "bytes",
    "crypto",
    "gzip",
    "image",
    "regex",
    "time",
    "http",
    "tensor",
    "json",
    "iter",
    "toml",
    "metrics",
    "log",
    "trace",
    "random",
    "numbers",
    "collections",
    "sync",
    "tz",
    "sqlite",
    "zip",
    "tar",
    "zstd",
    "yaml",
    "xml",
];

fn build_host_builtin_metadata() -> BTreeMap<String, HostBuiltinMetadata> {
    let mut metadata = HOST_BUILTIN_MODULES
        .iter()
        .flat_map(|module_name| {
            builtin_root_namespace(module_name)
                .expect("host builtin module must have a namespace")
                .functions
                .into_values()
        })
        .map(|function| {
            let metadata = HostBuiltinMetadata::from_function_info(&function);
            (metadata.qualified_name.clone(), metadata)
        })
        .collect::<BTreeMap<_, _>>();
    for associated in [
        HostBuiltinMetadata {
            qualified_name: "str.to_bytes".to_string(),
            params: vec![HostBuiltinParamMetadata {
                name: "value".to_string(),
                ty: Type::named("str"),
                passing: ReceiverKind::Borrow,
                required: true,
            }],
            return_type: Type::Named("list".to_string(), vec![Type::named("uint8")]),
        },
        HostBuiltinMetadata {
            qualified_name: "str.from_bytes".to_string(),
            params: vec![HostBuiltinParamMetadata {
                name: "bytes".to_string(),
                ty: Type::Named("list".to_string(), vec![Type::named("uint8")]),
                passing: ReceiverKind::Borrow,
                required: true,
            }],
            return_type: Type::Named(
                "Result".to_string(),
                vec![Type::named("str"), Type::named("bytes.Error")],
            ),
        },
    ] {
        metadata.insert(associated.qualified_name.clone(), associated);
    }
    for internal in [
        // Called with values of any type, which the operation's types name
        // (see `sema::sandbox`).
        HostBuiltinMetadata {
            qualified_name: aura_runtime::sandbox::host::NAME.to_string(),
            params: [
                ("limits", Type::named("sandbox.Limits")),
                ("function", Type::TypeParam("F".to_string())),
                ("arguments", Type::TypeParam("A".to_string())),
                ("types", Type::named("str")),
            ]
            .map(|(name, ty)| HostBuiltinParamMetadata {
                name: name.to_string(),
                ty,
                passing: ReceiverKind::Borrow,
                required: true,
            })
            .into(),
            return_type: Type::Named(
                "Result".to_string(),
                vec![
                    Type::TypeParam("T".to_string()),
                    Type::named("sandbox.Error"),
                ],
            ),
        },
        HostBuiltinMetadata {
            qualified_name: "control::__retry_validate".to_string(),
            params: vec![
                HostBuiltinParamMetadata {
                    name: "max_attempts".to_string(),
                    ty: Type::named("int32"),
                    passing: ReceiverKind::Borrow,
                    required: true,
                },
                HostBuiltinParamMetadata {
                    name: "initial_backoff".to_string(),
                    ty: Type::named("Duration"),
                    passing: ReceiverKind::Borrow,
                    required: true,
                },
            ],
            return_type: Type::Unit,
        },
        HostBuiltinMetadata {
            qualified_name: "control::__retry_next_backoff".to_string(),
            params: vec![HostBuiltinParamMetadata {
                name: "backoff".to_string(),
                ty: Type::named("Duration"),
                passing: ReceiverKind::Borrow,
                required: true,
            }],
            return_type: Type::named("Duration"),
        },
        HostBuiltinMetadata {
            qualified_name: crate::sema::recover::BUDGET_BEGIN.to_string(),
            params: vec![HostBuiltinParamMetadata {
                name: "time".to_string(),
                ty: Type::named("Duration"),
                passing: ReceiverKind::Borrow,
                required: true,
            }],
            return_type: Type::Unit,
        },
        HostBuiltinMetadata {
            qualified_name: crate::sema::recover::BUDGET_END.to_string(),
            params: Vec::new(),
            return_type: Type::Unit,
        },
        HostBuiltinMetadata {
            qualified_name: "control::__retry_cancel_if_requested".to_string(),
            params: Vec::new(),
            return_type: Type::Unit,
        },
    ] {
        metadata.insert(internal.qualified_name.clone(), internal);
    }
    for function in fs_namespace()
        .functions
        .into_values()
        .filter(|function| function.decl.name.starts_with("__aura_"))
    {
        let entry = HostBuiltinMetadata::from_function_info(&function);
        metadata.insert(entry.qualified_name.clone(), entry);
    }
    metadata
}

pub(crate) fn host_builtin_metadata(name: &str) -> Option<&'static HostBuiltinMetadata> {
    if let Some(metadata) = crate::mir_coverage::host_metadata(name) {
        return Some(metadata);
    }
    static METADATA: OnceLock<BTreeMap<String, HostBuiltinMetadata>> = OnceLock::new();
    METADATA.get_or_init(build_host_builtin_metadata).get(name)
}

/// The declared signature of a builtin module function, such as
/// `fs::exists` or `json::parse`, by its qualified name. Unlike
/// `host_builtin_metadata`, this covers every builtin module, including the
/// ones whose functions call their own runtime helpers.
pub(crate) fn builtin_module_function_metadata(name: &str) -> Option<&'static HostBuiltinMetadata> {
    static METADATA: OnceLock<BTreeMap<String, HostBuiltinMetadata>> = OnceLock::new();
    METADATA
        .get_or_init(|| {
            builtin_registry_for_imports(false)
                .into_values()
                .flat_map(|namespace| namespace.functions.into_values())
                .map(|function| {
                    let metadata = HostBuiltinMetadata::from_function_info(&function);
                    (metadata.qualified_name.clone(), metadata)
                })
                .collect()
        })
        .get(name)
}

/// Whether `name` is a runtime-provided root module, without building its
/// namespace.
pub(crate) fn is_builtin_root_module(name: &str) -> bool {
    matches!(
        name,
        "build"
            | "io"
            | "fs"
            | "net"
            | "process"
            | "random"
            | "control"
            | "sandbox"
            | "sys"
            | "path"
            | "math"
            | "mem"
            | "bytes"
            | "crypto"
            | "csv"
            | "gzip"
            | "image"
            | "http"
            | "regex"
            | "numbers"
            | "time"
            | "tensor"
            | "sync"
            | "json"
            | "iter"
            | "prelude"
            | "simd"
            | "collections"
            | "toml"
            | "log"
            | "metrics"
            | "trace"
            | "tz"
            | "sqlite"
            | "zip"
            | "tar"
            | "zstd"
            | "yaml"
            | "xml"
    )
}

pub(crate) fn builtin_module_namespace(path: &[String]) -> Option<ModuleNamespace> {
    match path {
        [name] => builtin_root_namespace(name),
        _ => None,
    }
}

pub(crate) fn builtin_module_registry() -> BTreeMap<String, ModuleNamespace> {
    builtin_registry_for_imports(true)
}

pub(crate) fn builtin_registry_for_imports(
    imports_build: bool,
) -> BTreeMap<String, ModuleNamespace> {
    [
        "io",
        "fs",
        "net",
        "process",
        "random",
        "control",
        "sandbox",
        "sys",
        "path",
        "math",
        "mem",
        "bytes",
        "crypto",
        "csv",
        "gzip",
        "image",
        "regex",
        "time",
        "http",
        "tensor",
        "json",
        "iter",
        "prelude",
        "simd",
        "toml",
        "log",
        "metrics",
        "trace",
        "numbers",
        "collections",
        "sync",
        "tz",
        "sqlite",
        "zip",
        "tar",
        "zstd",
        "yaml",
        "xml",
    ]
    .into_iter()
    .chain(imports_build.then_some("build"))
    .filter_map(|name| builtin_root_namespace(name).map(|namespace| (name.to_string(), namespace)))
    .collect()
}

pub(crate) fn builtin_imported_binding(
    module_path: &[String],
    name: &str,
    span: Span,
) -> Result<ImportedBinding> {
    let namespace =
        crate::builtin_sources::importable_builtin_namespace(module_path).ok_or_else(|| {
            Diagnostic::at(
                span,
                format!("cannot resolve builtin module `{}`", module_path.join(".")),
            )
        })?;
    if let Some(function) = namespace.functions.get(name) {
        return Ok(ImportedBinding::Function(function.clone()));
    }
    if let Some(constant) = namespace.constants.get(name) {
        return Ok(ImportedBinding::Constant(constant.clone()));
    }
    if let Some(class_info) = namespace.classes.get(name) {
        return Ok(ImportedBinding::Class(class_info.clone()));
    }
    if let Some(enum_info) = namespace.enums.get(name) {
        return Ok(ImportedBinding::Enum(enum_info.clone()));
    }
    if let Some(trait_info) = namespace.traits.get(name) {
        return Ok(ImportedBinding::Trait(trait_info.clone()));
    }
    crate::hardware::check_missing_member(&namespace.path, name, span)?;
    Err(Diagnostic::at(
        span,
        format!(
            "module `{}` has no export named `{}`",
            module_path.join("."),
            name
        ),
    ))
}

pub(crate) fn io_error_type() -> Type {
    builtin_io_error_type()
}

pub(crate) fn process_error_type() -> Type {
    Type::Named("process.Error".to_string(), Vec::new())
}

#[cfg(test)]
#[path = "builtin_modules_tests.rs"]
mod tests;
