use super::*;

fn parse_item_from(source: &str) -> Result<Item> {
    let tokens = lex(source)?;
    let mut parser = Parser::new(tokens);
    parser.parse_item()
}

/// Serializes a syntax tree without its source positions, so two spellings
/// that differ only in layout or trailing commas compare equal.
fn shape_of(value: &impl serde::Serialize) -> serde_json::Value {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.retain(|key, _| !key.ends_with("span"));
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(value).expect("syntax trees serialize");
    strip(&mut value);
    value
}

fn parse_stmt_from(source: &str) -> Result<Stmt> {
    let tokens = lex(source)?;
    let mut parser = Parser::new(tokens);
    parser.parse_stmt()
}

#[test]
fn p64_extern_c_functions_and_opaque_classes_are_bodyless_items() {
    let module = parse(concat!(
        "public extern \"C\" opaque class ProcessHandle\n",
        "public extern \"C\" def getpid() -> int32\n",
        "extern \"C\" def write(fd: int32, bytes: list[uint8]) -> int64\n",
        "def main():\n",
        "    pass\n",
    ))
    .expect("FFI declarations should parse as bodyless module items");

    assert_eq!(module.items.len(), 4);
    assert!(matches!(
        &module.items[0],
        Item::ExternOpaqueClass(ExternOpaqueClassDecl {
            public: true,
            abi,
            name,
            ..
        }) if abi == "C" && name == "ProcessHandle"
    ));
    assert!(matches!(
        &module.items[1],
        Item::ExternFunction(ExternFunctionDecl {
            public: true,
            abi,
            name,
            params,
            return_type,
            ..
        }) if abi == "C"
            && name == "getpid"
            && params.is_empty()
            && matches!(named_type_ref(return_type), Some(("int32", args)) if args.is_empty())
    ));
    assert!(matches!(
        &module.items[2],
        Item::ExternFunction(ExternFunctionDecl {
            public: false,
            abi,
            name,
            params,
            return_type,
            ..
        }) if abi == "C"
            && name == "write"
            && params.len() == 2
            && matches!(named_type_ref(&params[0].ty), Some(("int32", args)) if args.is_empty())
            && matches!(named_type_ref(&params[1].ty), Some(("list", args)) if args.len() == 1)
            && matches!(named_type_ref(return_type), Some(("int64", args)) if args.is_empty())
    ));
    assert!(matches!(&module.items[3], Item::Function(_)));

    let serialized =
        serde_json::to_value(&module.items[1]).expect("extern function AST should serialize");
    assert_eq!(serialized["ExternFunction"]["abi"], "C");
    assert_eq!(serialized["ExternFunction"]["name"], "getpid");
    assert_eq!(
        serialized["ExternFunction"]["params"],
        serde_json::json!([])
    );
    assert!(
        serialized["ExternFunction"].get("body").is_none(),
        "a bodyless declaration must not serialize a synthetic Aura body"
    );
}

#[test]
fn adr0038_parser_rejects_invalid_view_returns_and_capture_lists() {
    let extern_view = parse("extern \"C\" def borrowed(value: int64) -> view int64 from value\n")
        .expect_err("FFI declarations cannot expose Aura view returns");
    assert_eq!(
        extern_view.message,
        "`extern` functions cannot return Aura views"
    );

    let missing_origin = parse("def borrowed(value: int64) -> view int64:\n    pass\n")
        .expect_err("view return annotations require an origin");
    assert_eq!(
        missing_origin.message,
        "a view return type requires `from` and one receiver or parameter origin"
    );

    let duplicate =
        parse_expression("lambda [value, value]: value").expect_err("capture names must be unique");
    assert_eq!(duplicate.message, "duplicate lambda capture `value`");

    let trailing =
        parse_expression("lambda [value,]: value").expect("capture lists accept a trailing comma");
    assert_eq!(
        shape_of(&trailing),
        shape_of(
            &parse_expression("lambda [value]: value")
                .expect("capture list without a trailing comma")
        )
    );

    let empty_slot = parse_expression("lambda [value,,]: value")
        .expect_err("a capture list cannot contain an empty slot");
    assert_eq!(empty_slot.message, "expected identifier");
}

#[test]
fn p64_extern_declarations_reject_unsupported_abis_bodies_and_defaults() {
    let abi = parse("extern \"Rust\" def local() -> int32\n")
        .expect_err("FFI v0 supports only the C ABI");
    assert_eq!(
        abi.message,
        "FFI v0 supports only `extern \"C\"` declarations"
    );

    let body = parse("extern \"C\" def getpid() -> int32:\n    return 1\n")
        .expect_err("extern functions have no Aura body");
    assert_eq!(
        body.message,
        "an `extern` function has no Aura body; its indented block holds only `requires` and `ensures` clauses"
    );

    let missing_return = parse("extern \"C\" def flush()\n")
        .expect_err("extern functions require an explicit ABI return type");
    assert_eq!(
        missing_return.message,
        "`extern` function declarations require an explicit return type; write `-> None` when the function returns no value"
    );

    let default = parse("extern \"C\" def write(fd: int32 = 1) -> int64\n")
        .expect_err("foreign declarations cannot synthesize Aura defaults");
    assert_eq!(
        default.message,
        "`extern` function parameters cannot have default values"
    );

    let generic = parse("extern \"C\" def identity[T](value: T) -> T\n")
        .expect_err("FFI declarations cannot be generic");
    assert_eq!(
        generic.message,
        "FFI v0 `extern` declarations cannot have type parameters"
    );

    let generic_handle = parse("extern \"C\" opaque class Handle[T]\n")
        .expect_err("opaque handles cannot be generic");
    assert_eq!(
        generic_handle.message,
        "FFI v0 opaque handle declarations cannot have type parameters"
    );

    let opaque_body = parse("extern \"C\" opaque class Handle:\n    pass\n")
        .expect_err("opaque handles are declaration-only");
    assert_eq!(
        opaque_body.message,
        "`extern` opaque classes have no Aura body; remove `:` and the indented block"
    );

    // The block holds only a trusted contract.
    let module =
        parse("extern \"C\" def getpid() -> int32:\n    requires true\n\n    ensures result > 0\n")
            .expect("an extern contract parses");
    let Item::ExternFunction(decl) = &module.items[0] else {
        panic!("an extern function");
    };
    assert_eq!(decl.contracts.len(), 2);
    let measure = parse("extern \"C\" def getpid() -> int32:\n    decreases 1\n")
        .expect_err("an extern function has no measure");
    assert_eq!(
        measure.message,
        "an `extern` function states only `requires` and `ensures`"
    );
    for source in [
        "extern \"C\" def getpid() -> int32:\n    requires true\n    return 1\n",
        "extern \"C\" def getpid() -> int32:\n    pass\n",
    ] {
        let error = parse(source).expect_err("only clauses");
        assert_eq!(error.message, "an `extern` function has no Aura body; its indented block holds only `requires` and `ensures` clauses");
    }
}

#[test]
fn p64_extern_declarations_reserve_variadics_callbacks_and_raw_pointers() {
    let variadic = parse("extern \"C\" def printf(format: str, ...) -> int32\n")
        .expect_err("FFI v0 reserves C variadics");
    assert_eq!(
        variadic.message,
        "FFI v0 does not support variadic declarations; declare fixed parameters explicitly"
    );

    // A callback parameter is a function type, which the checker judges.
    let callback = parse("extern \"C\" def visit(callback: def(int32) -> None) -> int32\n")
        .expect("a callback parameter parses");
    let Item::ExternFunction(visit) = &callback.items[0] else {
        panic!("expected an extern function");
    };
    assert!(matches!(
        visit.params[0].ty.kind,
        TypeRefKind::Function { .. }
    ));

    // `cstr` in a callback type is C text the callback receives. It reads
    // as `str` from there on, and a written `str` is refused.
    let text = parse(
        "extern \"C\" def each(visit: def(word: cstr, count: int32, mut cstr, list[cstr]) -> None, plain: int32) -> None\n",
    )
    .expect("a callback that takes C text parses");
    let Item::ExternFunction(each) = &text.items[0] else {
        panic!("expected an extern function");
    };
    let TypeRefKind::Function { params, .. } = &each.params[0].ty.kind else {
        panic!("expected a callback type");
    };
    let names = params
        .iter()
        .map(|param| match &param.ty.kind {
            TypeRefKind::Named { name, .. } => name.as_str(),
            _ => "",
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["str", "int32", "str", "list"]);
    assert_eq!(each.c_string_params, [false, false]);
    let written = parse("extern \"C\" def each(visit: def(word: str) -> None) -> None\n")
        .expect_err("a callback takes text as `cstr`");
    assert_eq!(
        written.message,
        "a callback takes text as `cstr`: C passes a pointer to NUL-terminated bytes, with no length"
    );

    let raw_pointer = parse("extern \"C\" def read(output: *uint8) -> int64\n")
        .expect_err("C-style pointer syntax is rejected");
    assert_eq!(
        raw_pointer.message,
        "use `ptr[T]` for a typed pointer in an extern declaration"
    );
}

#[test]
fn p63_lambda_parameters_are_contextual_and_the_body_is_an_expression() {
    let lambda = parse_expression("lambda value, own text, mut output: output")
        .expect("lambda with all supported parameter modes should parse");
    let ExprKind::Lambda {
        params,
        body: crate::ast::ClosureBody::Expression(body),
        ..
    } = lambda.kind
    else {
        panic!("expected lambda expression");
    };
    assert!(matches!(
        params.as_slice(),
        [
            LambdaParam {
                keyword_only: false,
                name: value,
                mode: ParamMode::Default,
                ..
            },
            LambdaParam {
                keyword_only: false,
                name: text,
                mode: ParamMode::Own,
                ..
            },
            LambdaParam {
                keyword_only: false,
                name: output,
                mode: ParamMode::BorrowMut,
                ..
            },
        ] if value == "value" && text == "text" && output == "output"
    ));
    assert!(matches!(body.kind, ExprKind::Name(ref name) if name == "output"));

    let no_params = parse_expression("lambda: 42").expect("zero-parameter lambda should parse");
    assert!(matches!(
        no_params.kind,
        ExprKind::Lambda { ref params, body: crate::ast::ClosureBody::Expression(ref body), .. }
            if params.is_empty() && matches!(body.kind, ExprKind::Int(42))
    ));

    let contextual_name = parse_expression("lambda from: from")
        .expect("contextual identifier parameter should parse");
    assert!(matches!(
        contextual_name.kind,
        ExprKind::Lambda { ref params, body: crate::ast::ClosureBody::Expression(ref body), .. }
            if params[0].name == "from"
                && matches!(body.kind, ExprKind::Name(ref name) if name == "from")
    ));
}

#[test]
fn p63_lambda_has_python_precedence_and_nests_in_expression_positions() {
    let conditional_body = parse_expression("lambda value: value if ready else fallback")
        .expect("conditional expression should remain inside the lambda body");
    assert!(matches!(
        conditional_body.kind,
        ExprKind::Lambda { body: crate::ast::ClosureBody::Expression(ref body), .. }
            if matches!(body.kind, ExprKind::Conditional { .. })
    ));

    let call = parse_expression("apply(lambda value: value + 1, 41)")
        .expect("lambda should parse as an ordinary call argument");
    assert!(matches!(
        call.kind,
        ExprKind::Call { ref args, .. }
            if matches!(args[0].value.kind, ExprKind::Lambda { .. })
                && matches!(args[1].value.kind, ExprKind::Int(41))
    ));

    let nested = parse_expression("lambda left: lambda right: left + right")
        .expect("lambda bodies should permit nested lambdas");
    assert!(matches!(
        nested.kind,
        ExprKind::Lambda { body: crate::ast::ClosureBody::Expression(ref body), .. }
            if matches!(body.kind, ExprKind::Lambda { .. })
    ));

    let invoked = parse_expression("(lambda value: value)(1)")
        .expect("a grouped lambda should support ordinary postfix calls");
    assert!(matches!(invoked.kind, ExprKind::Call { .. }));

    let lambda_else = parse_expression("fallback if ready else lambda value: value")
        .expect("a lambda should parse in the else branch of a conditional expression");
    assert!(matches!(
        lambda_else.kind,
        ExprKind::Conditional { ref else_expr, .. }
            if matches!(else_expr.kind, ExprKind::Lambda { .. })
    ));

    let map_key = parse_expression("{lambda value: value: \"identity\"}")
        .expect("the map delimiter after a lambda key must not look like a type annotation");
    assert!(matches!(
        map_key.kind,
        ExprKind::Map(ref entries)
            if matches!(entries[0].key.kind, ExprKind::Lambda { .. })
    ));
}

#[test]
fn p63_lambda_rejects_non_contextual_parameter_syntax_with_teaching_diagnostics() {
    let default = parse_expression("lambda value = 1: value")
        .expect_err("lambda parameters must not declare defaults");
    assert_eq!(
        default.message,
        "lambda parameters cannot have defaults; pass values explicitly when calling the closure"
    );

    let typed = parse_expression("lambda value: int32: value")
        .expect_err("lambda parameter types come from context");
    assert_eq!(
        typed.message,
        "write typed lambda parameters in parentheses: `lambda (value: int64): expression`"
    );
    let typed_generic = parse_expression("lambda value: Lookup[int32]: value")
        .expect_err("generic lambda parameter types come from context");
    assert_eq!(
        typed_generic.message,
        "write typed lambda parameters in parentheses: `lambda (value: int64): expression`"
    );
    for source in [
        "lambda value: (int32): value",
        "lambda value: (int32, bool): value",
    ] {
        let error = parse_expression(source)
            .expect_err("grouped and tuple lambda parameter types come from context");
        assert_eq!(
            error.message,
            "write typed lambda parameters in parentheses: `lambda (value: int64): expression`"
        );
    }
    let slice_body_with_extra_colon =
        parse("def main():\n    transform = lambda value: values[:1]: value\n")
            .expect_err("a slice body followed by an extra colon is not a type annotation");
    assert_eq!(slice_body_with_extra_colon.message, "expected Newline");
    let literal_body_with_extra_colon =
        parse("def main():\n    transform = lambda value: 1: value\n")
            .expect_err("a literal body is not a type annotation");
    assert_eq!(literal_body_with_extra_colon.message, "expected Newline");

    parse("def main():\n    transform = lambda value:\n        return value\n")
        .expect("a lambda takes an indented body when its colon ends the line");

    let duplicate = parse_expression("lambda value, value: value")
        .expect_err("lambda parameter names must be unique");
    assert_eq!(duplicate.message, "duplicate lambda parameter `value`");

    let missing_colon =
        parse_expression("lambda value value").expect_err("lambda requires a body delimiter");
    assert_eq!(
        missing_colon.message,
        "expected `:` after lambda parameter list"
    );

    let missing_owned_name = parse_expression("lambda own: 1")
        .expect_err("an ownership marker must be followed by a parameter name");
    assert_eq!(
        missing_owned_name.message,
        "expected a parameter name in lambda parameter list"
    );

    let missing_name_after_comma = parse_expression("lambda value,: value")
        .expect_err("a comma must be followed by another parameter name");
    assert_eq!(
        missing_name_after_comma.message,
        "expected a parameter name after `,` in lambda parameter list"
    );
}

#[test]
fn p63_lambda_nesting_obeys_the_expression_recursion_limit() {
    let source = format!(
        "{}0",
        "lambda: ".repeat(crate::limits::RECURSION_LIMIT + 32)
    );
    let error = parse_expression(&source).expect_err("deeply nested lambdas should fail");
    assert!(error.message.contains("recursion limit"));
}

fn parse_pattern_from(source: &str) -> Result<Pattern> {
    let tokens = lex(source)?;
    let mut parser = Parser::new(tokens);
    parser.parse_pattern()
}

fn named_type_ref(ty: &TypeRef) -> Option<(&str, &[TypeRef])> {
    match &ty.kind {
        TypeRefKind::Named { name, args } => Some((name, args)),
        TypeRefKind::Tuple(_) => None,
        TypeRefKind::Function { .. } | TypeRefKind::Union(_) | TypeRefKind::Callable { .. } => None,
    }
}

fn tokens_with_newline_after_first_indent(source: &str) -> Vec<Token> {
    let mut tokens = lex(source).expect("source should lex");
    let indent = tokens
        .iter()
        .position(|token| token.kind == TokenKind::Indent)
        .expect("source should contain an indent");
    let span = tokens[indent].span;
    tokens.insert(
        indent + 1,
        Token {
            kind: TokenKind::Newline,
            span,
        },
    );
    tokens
}

#[test]
fn d3_parser_accepts_int_alias_as_numeric_cast_target() {
    let cast = parse_expression("value as int").expect("`int` should be a numeric cast target");
    assert!(matches!(
        cast.kind,
        ExprKind::Cast { ty, .. }
            if matches!(named_type_ref(&ty), Some(("int", args)) if args.is_empty())
    ));
}

#[test]
fn tuple_literals_are_parenthesized_and_distinct_from_groups() {
    let pair = parse_expression("(1, \"one\")").expect("pair tuple should parse");
    assert!(matches!(
        pair.kind,
        ExprKind::Tuple(ref elements)
            if elements.len() == 2
                && matches!(elements[0].kind, ExprKind::Int(1))
                && matches!(elements[1].kind, ExprKind::String(ref value) if value == "one")
    ));

    let singleton = parse_expression("(1,)").expect("singleton tuple should parse");
    assert!(matches!(
        singleton.kind,
        ExprKind::Tuple(ref elements)
            if elements.len() == 1 && matches!(elements[0].kind, ExprKind::Int(1))
    ));

    let group = parse_expression("(1)").expect("group should remain valid");
    assert!(matches!(
        group.kind,
        ExprKind::Group(ref inner) if matches!(inner.kind, ExprKind::Int(1))
    ));

    let nested = parse_expression("(\n    (1, \"one\"),\n    (2,)\n)")
        .expect("nested multiline tuples should parse");
    assert!(matches!(
        nested.kind,
        ExprKind::Tuple(ref elements)
            if elements.len() == 2
                && matches!(elements[0].kind, ExprKind::Tuple(ref inner) if inner.len() == 2)
                && matches!(elements[1].kind, ExprKind::Tuple(ref inner) if inner.len() == 1)
    ));

    let unparenthesized =
        parse_expression("1, 2").expect_err("tuple expressions require parentheses");
    assert!(unparenthesized
        .message
        .contains("unexpected trailing tokens after expression"));
}

#[test]
fn tuple_types_are_structural_and_support_singletons_nesting_and_none_unions() {
    let item = parse_item_from(
        "def rotate(value: (int32, str), only: (int64,)) -> ((str, int32), bool) | None:\n    return None\n",
    )
    .expect("tuple parameter and return types should parse");
    let Item::Function(function) = item else {
        panic!("expected function");
    };

    let TypeRefKind::Tuple(value_elements) = &function.params[0].ty.kind else {
        panic!("expected pair tuple type");
    };
    assert_eq!(value_elements.len(), 2);
    assert!(matches!(
        named_type_ref(&value_elements[0]),
        Some(("int32", args)) if args.is_empty()
    ));
    assert!(matches!(
        named_type_ref(&value_elements[1]),
        Some(("str", args)) if args.is_empty()
    ));

    assert!(matches!(
        function.params[1].ty.kind,
        TypeRefKind::Tuple(ref elements) if elements.len() == 1
    ));
    let TypeRefKind::Union(union_members) = &function.return_type.kind else {
        panic!("optional tuple return should parse as a `T | None` union type reference");
    };
    assert!(matches!(
        union_members.as_slice(),
        [
            TypeRef {
                kind: TypeRefKind::Tuple(elements),
                ..
            },
            none
        ] if elements.len() == 2
            && matches!(elements[0].kind, TypeRefKind::Tuple(ref nested) if nested.len() == 2)
            && matches!(named_type_ref(none), Some(("None", args)) if args.is_empty())
    ));

    let suffix = parse_item_from(
        "def rotate(value: (int32, str)) -> ((str, int32), bool)?:\n    return None\n",
    )
    .expect_err("the removed `T?` type suffix is an ordinary parse error");
    assert_eq!(suffix.code, "AU1101");
    assert_eq!(suffix.message, "expected Colon, found Question");

    let indirect = parse_item_from("def invalid(value: indirect (int32,)):\n    pass\n")
        .expect_err("indirect tuple types must not silently discard the modifier");
    assert!(indirect
        .message
        .contains("`indirect` applies only to named types"));
}

#[test]
fn function_types_use_declaration_shaped_syntax_and_nest_structurally() {
    let item = parse_item_from(
        "def apply(callback: def(int32, mut str, own list[int32]) -> bool, factory: def() -> def(own str) -> int64) -> def((int32, str)) -> None:\n    pass\n",
    )
    .expect("function type annotations should parse without changing function declarations");
    let Item::Function(function) = item else {
        panic!("expected named function declaration");
    };
    assert_eq!(function.name, "apply");

    let TypeRefKind::Function {
        params,
        return_type,
        ..
    } = &function.params[0].ty.kind
    else {
        panic!("expected callback function type");
    };
    assert_eq!(params.len(), 3);
    assert_eq!(params[0].mode, ParamMode::Default);
    assert_eq!(params[1].mode, ParamMode::BorrowMut);
    assert_eq!(params[2].mode, ParamMode::Own);
    assert!(matches!(
        named_type_ref(&params[0].ty),
        Some(("int32", args)) if args.is_empty()
    ));
    assert!(matches!(
        named_type_ref(&params[1].ty),
        Some(("str", args)) if args.is_empty()
    ));
    assert!(matches!(
        named_type_ref(&params[2].ty),
        Some(("list", args))
            if matches!(
                args,
                [TypeRef {
                    kind: TypeRefKind::Named { name, args },
                    ..
                }] if name == "int32" && args.is_empty()
            )
    ));
    assert!(matches!(
        named_type_ref(return_type),
        Some(("bool", args)) if args.is_empty()
    ));

    assert!(matches!(
        &function.params[1].ty.kind,
        TypeRefKind::Function {
            params,
            return_type,
            ..
        } if params.is_empty()
            && matches!(
                &return_type.kind,
                TypeRefKind::Function {
                    params,
                    return_type,
                    ..
                } if matches!(
                    params.as_slice(),
                    [FunctionTypeParam {
                        mode: ParamMode::Own,
                        ty: TypeRef {
                            kind: TypeRefKind::Named { name, args },
                            ..
                        },
                        ..
                    }] if name == "str" && args.is_empty()
                )
                    && matches!(
                        named_type_ref(return_type),
                        Some(("int64", args)) if args.is_empty()
                    )
            )
    ));

    let TypeRefKind::Function {
        params,
        return_type,
        ..
    } = &function.return_type.kind
    else {
        panic!("expected function return type");
    };
    assert!(matches!(
        params.as_slice(),
        [FunctionTypeParam {
            mode: ParamMode::Default,
            ty: TypeRef {
                kind: TypeRefKind::Tuple(elements),
                ..
            },
            ..
        }] if elements.len() == 2
    ));
    assert!(matches!(
        named_type_ref(return_type),
        Some(("None", args)) if args.is_empty()
    ));
}

#[test]
fn function_type_syntax_requires_an_arrow_and_rejects_indirect() {
    let missing_open = parse_item_from("def apply(callback: def int32 -> bool):\n    pass\n")
        .expect_err("function types must open their parameter list");
    assert_eq!(missing_open.code, "AU1101");
    assert!(
        missing_open.message.contains("expected LParen"),
        "unexpected missing-opening-delimiter diagnostic: {missing_open}"
    );

    let missing_close = parse_item_from("def apply(callback: def(int32 -> bool):\n    pass\n")
        .expect_err("function types must close their parameter list before the arrow");
    assert_eq!(missing_close.code, "AU1001");
    assert!(
        missing_close
            .message
            .contains("expected `)` before end of file"),
        "unexpected missing-closing-delimiter diagnostic: {missing_close}"
    );

    let trailing_comma = parse_item_from("def apply(callback: def(int32,) -> bool):\n    pass\n")
        .expect("function type parameter lists accept a trailing comma");
    assert_eq!(
        shape_of(&trailing_comma),
        shape_of(
            &parse_item_from("def apply(callback: def(int32) -> bool):\n    pass\n")
                .expect("function type without a trailing comma")
        )
    );

    let empty_slot = parse_item_from("def apply(callback: def(int32,,) -> bool):\n    pass\n")
        .expect_err("function type parameter lists must not accept an empty slot");
    assert_eq!(empty_slot.message, "expected a function parameter type");

    let missing_arrow = parse_item_from("def apply(callback: def(int32) bool):\n    pass\n")
        .expect_err("function types must spell their result after an arrow");
    assert!(missing_arrow.message.contains("expected `->`"));

    let indirect = parse_item_from("def apply(callback: indirect def(int32) -> bool):\n    pass\n")
        .expect_err("function values are already represented by code pointers");
    assert!(indirect
        .message
        .contains("`indirect` is not valid on function types"));
}

#[test]
fn function_type_parameter_capabilities_reject_invalid_placements_precisely() {
    let doubled = parse_stmt_from("callback: def(mut own str) -> None = factory\n")
        .expect_err("a function type parameter has exactly one capability");
    assert!(doubled.message.contains("only one capability modifier"));

    let missing_shared_type =
        parse_item_from("def apply(callback: def(, str) -> None):\n    pass\n")
            .expect_err("an empty function-type parameter slot must be rejected");
    assert_eq!(
        missing_shared_type.message,
        "expected a function parameter type"
    );

    let missing_mutable_type =
        parse_item_from("def apply(callback: def(mut) -> None):\n    pass\n")
            .expect_err("a capability without a parameter type must be rejected");
    assert_eq!(
        missing_mutable_type.message,
        "expected a type after the function parameter capability"
    );

    parse_stmt_from("callback: def(value: str) -> None = factory\n")
        .expect("Batch 1 function type slots retain optional binding names");

    let default = parse_stmt_from("callback: def(str = \"x\") -> None = factory\n")
        .expect_err("function type parameters cannot have defaults");
    assert!(default
        .message
        .contains("callable types use '= ...' to promise a default"));

    let nested_default = parse_stmt_from(
        "callback: def(str = build((1, 2), [3, 4], {5: 6}), int32) -> None = factory\n",
    )
    .expect_err(
        "typed-binding lookahead should preserve the function-type default-value diagnostic",
    );
    assert_eq!(
        nested_default.message,
        "callable types use '= ...' to promise a default"
    );

    let return_capability = parse_stmt_from("callback: def() -> own str = factory\n")
        .expect_err("return capability labels remain invalid");
    assert!(return_capability
        .message
        .contains("`own` is not valid in a type position"));
}

#[test]
fn typed_binding_lookahead_recognizes_function_type_annotations() {
    let stmt = parse_stmt_from("selected: def(int32) -> int32 = increment\n")
        .expect("function-typed local binding should be classified as an assignment");
    let Stmt::Assign(AssignStmt {
        target: AssignTarget::Name(name),
        annotation:
            Some(TypeRef {
                kind:
                    TypeRefKind::Function {
                        params,
                        return_type,
                        ..
                    },
                ..
            }),
        value,
        ..
    }) = stmt
    else {
        panic!("expected a typed assignment");
    };
    assert_eq!(name, "selected");
    assert!(matches!(
        params.as_slice(),
        [FunctionTypeParam {
            mode: ParamMode::Default,
            ty: TypeRef {
                kind: TypeRefKind::Named { name, args },
                ..
            },
            ..
        }] if name == "int32" && args.is_empty()
    ));
    assert!(matches!(
        return_type.kind,
        TypeRefKind::Named { ref name, ref args } if name == "int32" && args.is_empty()
    ));
    assert!(matches!(value.kind, ExprKind::Name(ref name) if name == "increment"));

    let nested = parse_stmt_from(
        "mut pipeline: def(def(int32) -> int32, (str, int32)) -> def() -> bool = choose\n",
    )
    .expect("lookahead should skip nested function and tuple type components");
    assert!(matches!(
        nested,
        Stmt::Assign(AssignStmt {
            mutable: true,
            annotation: Some(TypeRef {
                kind: TypeRefKind::Function { .. },
                ..
            }),
            ..
        })
    ));
}

#[test]
fn destructuring_and_for_targets_use_recursive_binding_target_nodes() {
    let flat = parse_stmt_from("left, right = pair\n").expect("flat destructuring should parse");
    assert!(matches!(
        flat,
        Stmt::Destructure(DestructureStmt {
            target: BindingTarget::Tuple { ref elements, .. },
            ..
        }) if matches!(
            elements.as_slice(),
            [
                BindingTarget::Name { name: left, .. },
                BindingTarget::Name { name: right, .. }
            ] if left == "left" && right == "right"
        )
    ));

    let nested = parse_stmt_from("(left, (middle, right)) = value\n")
        .expect("nested parenthesized destructuring should parse");
    assert!(matches!(
        nested,
        Stmt::Destructure(DestructureStmt {
            target:
                BindingTarget::Tuple {
                    ref elements,
                    ..
                },
            ..
        }) if matches!(
            elements.as_slice(),
            [
                BindingTarget::Name { name: left, .. },
                BindingTarget::Tuple {
                    elements: nested,
                    ..
                }
            ] if left == "left" && nested.len() == 2
        )
    ));

    let for_stmt = parse_stmt_from("for index, label in rows:\n    pass\n")
        .expect("tuple for target should parse");
    assert!(matches!(
        for_stmt,
        Stmt::For(ForStmt {
            target: BindingTarget::Tuple { ref elements, .. },
            ..
        }) if elements.len() == 2
    ));

    let ordinary =
        parse_stmt_from("for item in rows:\n    pass\n").expect("name for target should parse");
    assert!(matches!(
        ordinary,
        Stmt::For(ForStmt {
            target: BindingTarget::Name { ref name, .. },
            ..
        }) if name == "item"
    ));
}

#[test]
fn tuple_patterns_are_recursive_and_do_not_reuse_variant_payload_nodes() {
    let pattern = parse_pattern_from("(0, (name,))").expect("recursive tuple pattern should parse");
    assert!(matches!(
        pattern,
        Pattern::Tuple(TuplePattern {
            ref elements,
            ..
        }) if elements.len() == 2
            && matches!(elements[0], Pattern::Literal(_))
            && matches!(
                elements[1],
                Pattern::Tuple(TuplePattern {
                    elements: ref nested,
                    ..
                }) if nested.len() == 1
            )
    ));
}

#[test]
fn tuple_parsing_keeps_container_commas_and_rejects_unsupported_forms() {
    let call = parse_expression("consume((1, 2), 3)").expect("call separators should remain owned");
    assert!(matches!(
        call.kind,
        ExprKind::Call { ref args, .. }
            if args.len() == 2
                && matches!(args[0].value.kind, ExprKind::Tuple(ref elements) if elements.len() == 2)
                && matches!(args[1].value.kind, ExprKind::Int(3))
    ));

    let list = parse_expression("[(1, 2), (3,)]").expect("list separators should remain owned");
    assert!(matches!(
        list.kind,
        ExprKind::List(ref elements)
            if elements.len() == 2
                && elements
                    .iter()
                    .all(|element| matches!(element.kind, ExprKind::Tuple(_)))
    ));

    for source in [
        "value: dict[str, int32] = values\n",
        "value: (str, int32) = pair\n",
    ] {
        assert!(
            matches!(parse_stmt_from(source), Ok(Stmt::Assign(_))),
            "commas inside an annotation belong to the type: {source}"
        );
    }

    for source in ["()", "(1, 2,,)", "(1,)", "(1, 2)", "(1, 2,)"] {
        let parsed = parse_expression(source);
        if source == "(1,)" || source == "(1, 2)" || source == "(1, 2,)" {
            assert!(parsed.is_ok(), "{source} should be a valid tuple");
        } else {
            let error = parsed.expect_err("unsupported tuple form should fail");
            assert_eq!(error.code, "AU1101");
        }
    }

    let grouped_type = parse_item_from("def read(value: (str)):\n    pass\n")
        .expect("Batch 1 permits grouping a type without forming a tuple");
    let Item::Function(function) = grouped_type else {
        panic!("expected function")
    };
    assert_eq!(function.params[0].ty.named_parts().unwrap().0, "str");

    let duplicate = parse_stmt_from("left, left = pair\n")
        .expect_err("duplicate destructuring names should fail in the parser");
    assert!(duplicate
        .message
        .contains("duplicate binding target `left`"));

    let compound =
        parse_stmt_from("left, right += pair\n").expect_err("compound destructuring should fail");
    assert!(compound
        .message
        .contains("destructuring only supports plain `=`"));

    let mutable = parse_stmt_from("mut left, right = pair\n")
        .expect_err("mutable destructuring is outside the minimal tuple ticket");
    assert!(mutable
        .message
        .contains("`mut` destructuring is not supported"));

    assert!(matches!(
        parse_pattern_from("(name)").expect("parentheses group one pattern"),
        Pattern::Binding(BindingPattern { ref name, .. }) if name == "name"
    ));

    let error = parse_pattern_from("()")
        .expect_err("unsupported tuple pattern syntax must produce a teaching diagnostic");
    assert_eq!(error.message, "empty tuple patterns are not supported");

    let error = parse_item_from("def invalid(value: ()):\n    pass\n")
        .expect_err("unsupported tuple type syntax must produce a teaching diagnostic");
    assert_eq!(error.message, "empty tuple types are not supported");

    for (source, expected) in [
        (
            "left, = pair\n",
            "an unparenthesized destructuring target cannot end with a comma; write `(name,)` for a singleton tuple target",
        ),
        (
            "left, right, = pair\n",
            "an unparenthesized destructuring target cannot end with a comma; wrap the targets in parentheses",
        ),
        (
            "((), right) = pair\n",
            "empty tuple binding targets are not supported",
        ),
        (
            "left, 1 = pair\n",
            "binding targets must be names, `*name` rest targets, or recursively nested tuple targets",
        ),
    ] {
        let error = parse_stmt_from(source)
            .expect_err("unsupported tuple target syntax must produce a teaching diagnostic");
        assert_eq!(error.message, expected);
    }

    let tokens = lex("left, right\n").expect("diagnostic source should lex");
    let mut parser = Parser::new(tokens);
    let missing_equal = parser
        .parse_destructure_stmt()
        .expect_err("a parsed destructuring target still requires `=`");
    assert_eq!(
        missing_equal.message,
        "expected `=` after destructuring target"
    );

    assert!(matches!(
        parse_stmt_from("pair: (int32, str) | None = None\n"),
        Ok(Stmt::Assign(_))
    ));
    let suffix = parse_stmt_from("pair: (int32, str)? = None\n")
        .expect_err("the removed `T?` type suffix is an ordinary parse error");
    assert_eq!(suffix.code, "AU1101");
    assert_eq!(suffix.message, "expected Newline");
}

#[test]
fn comprehensions_parse_list_set_map_nested_filters_targets_and_multiline_forms() {
    for source in [
        "[value * 2 for value in values]",
        "{value for value in values if value > 0 if value < 10}",
        "{key: value for key, value in entries}",
        "[left + right for left in lefts for right in rights if left != right]",
        "[\n    left + right\n    for (left, right) in pairs\n    if left > 0\n]",
        "[value if choose_left else fallback for value in values]",
        "[value for value in (primary if ready else fallback)]",
    ] {
        parse_expression(source)
            .unwrap_or_else(|error| panic!("{source} should parse as a comprehension: {error}"));
    }

    let nested = parse_expression(
        "[left + right for left in lefts for right in rights if left != right if right > 0]",
    )
    .expect("nested comprehension should parse");
    assert!(matches!(
        nested.kind,
        ExprKind::Comprehension {
            output: ComprehensionOutput::List(_),
            ref clauses,
        } if clauses.len() == 2
            && clauses[0].filters.is_empty()
            && clauses[1].filters.len() == 2
            && matches!(
                clauses[0].target,
                BindingTarget::Name { ref name, .. } if name == "left"
            )
            && matches!(
                clauses[1].target,
                BindingTarget::Name { ref name, .. } if name == "right"
            )
    ));

    let set =
        parse_expression("{value for value in values}").expect("set comprehension should parse");
    assert!(matches!(
        set.kind,
        ExprKind::Comprehension {
            output: ComprehensionOutput::Set(_),
            ref clauses,
        } if clauses.len() == 1
    ));

    let map = parse_expression("{key: value for (key, value) in entries}")
        .expect("map comprehension with a tuple target should parse");
    assert!(matches!(
        map.kind,
        ExprKind::Comprehension {
            output: ComprehensionOutput::Map { .. },
            ref clauses,
        } if matches!(
            clauses.as_slice(),
            [ComprehensionClause {
                target: BindingTarget::Tuple { elements, .. },
                ..
            }] if elements.len() == 2
        )
    ));
}

#[test]
fn comprehension_iterables_and_filters_preserve_unparenthesized_lambda_ast() {
    let iterable = parse_expression("[item for item in lambda: values]")
        .expect("a lambda should parse as a comprehension iterable");
    let ExprKind::Comprehension { clauses, .. } = iterable.kind else {
        panic!("expected a comprehension");
    };
    assert!(matches!(
        clauses.as_slice(),
        [ComprehensionClause {
            iterable:
                Expr {
                    kind: ExprKind::Lambda { params, body: crate::ast::ClosureBody::Expression(body), .. },
                    ..
                },
            ..
        }] if params.is_empty()
            && matches!(body.kind, ExprKind::Name(ref name) if name == "values")
    ));

    let filtered = parse_expression("[item for item in values if lambda candidate: candidate]")
        .expect("a lambda should parse as a comprehension filter");
    let ExprKind::Comprehension { clauses, .. } = filtered.kind else {
        panic!("expected a comprehension");
    };
    assert!(matches!(
        clauses.as_slice(),
        [ComprehensionClause { filters, .. }]
            if matches!(
                filters.as_slice(),
                [Expr {
                    kind: ExprKind::Lambda { params, body: crate::ast::ClosureBody::Expression(body), .. },
                    ..
                }] if matches!(
                    params.as_slice(),
                    [LambdaParam {
                        name,
                        mode: ParamMode::Default,
                        ..
                    }] if name == "candidate"
                ) && matches!(body.kind, ExprKind::Name(ref name) if name == "candidate")
            )
    ));
}

#[test]
fn comprehensions_reject_capability_modifiers_and_generator_expressions_with_guidance() {
    for source in [
        "[value for value in mut values]",
        "[value for value in own values]",
        "[value for mut value in values]",
        "[value for own value in values]",
    ] {
        let error = parse_expression(source)
            .expect_err("comprehension capability modifiers should be rejected");
        assert_eq!(error.code, "AU1101");
        assert!(
            error.message.contains("comprehensions use bare iteration"),
            "unexpected diagnostic for {source}: {}",
            error.message
        );
    }

    for source in [
        "(value for value in values)",
        "consume(value for value in values)",
        "consume((value for value in values), 1)",
    ] {
        let expr = parse_expression(source).expect("generator expressions parse");
        let generator = match &expr.kind {
            ExprKind::Call { args, .. } => args[0].value.clone(),
            _ => expr.clone(),
        };
        assert!(
            matches!(
                generator.kind,
                ExprKind::Comprehension {
                    output: ComprehensionOutput::Generator(_),
                    ..
                }
            ),
            "{source} should parse as a generator expression"
        );
    }
    for source in [
        "consume(1, value for value in values)",
        "consume(value for value in values, 1)",
        "consume(key=value for value in values)",
    ] {
        let generator = parse_expression(source)
            .expect_err("a bare generator expression is a call's only argument");
        assert_eq!(generator.code, "AU2005");
        assert_eq!(
            generator.message,
            "a generator expression must be the only argument of a call; put it in parentheses"
        );
    }
}

#[test]
fn comprehensions_reject_mixed_literals_trailing_commas_and_malformed_clauses_precisely() {
    for source in [
        "[first, value for value in values]",
        "{first, value for value in values}",
        "{\"first\": 1, key: value for key, value in entries}",
        "[value for value in values, other]",
        "{value for value in values, other}",
        "{key: value for key, value in entries, \"other\": 1}",
    ] {
        let error = parse_expression(source)
            .expect_err("literal elements and comprehension clauses cannot be mixed");
        assert!(
            error
                .message
                .contains("cannot mix literal entries with a comprehension"),
            "unexpected diagnostic for {source}: {}",
            error.message
        );
    }

    for source in [
        "[value for value in values,]",
        "{value for value in values,}",
        "{key: value for key, value in entries,}",
    ] {
        let error =
            parse_expression(source).expect_err("a comprehension cannot have a trailing comma");
        assert!(
            error
                .message
                .contains("comprehensions do not allow trailing commas"),
            "unexpected diagnostic for {source}: {}",
            error.message
        );
    }

    for (source, expected) in [
        (
            "[value for in values]",
            "expected a binding target after `for`",
        ),
        (
            "[value for value values]",
            "expected `in` after comprehension target",
        ),
        (
            "[value for value in]",
            "expected an iterable expression after `in`",
        ),
        (
            "[value for value in values if]",
            "expected a filter expression after `if`",
        ),
    ] {
        let error =
            parse_expression(source).expect_err("malformed comprehension should be rejected");
        assert!(
            error.message.contains(expected),
            "unexpected diagnostic for {source}: {}",
            error.message
        );
    }

    let unexpected_component = parse_expression("[value for value in values else fallback]")
        .expect_err("unexpected tokens after a clause should receive comprehension guidance");
    assert_eq!(unexpected_component.code, "AU1101");
    assert_eq!(
        unexpected_component.message,
        "expected `for`, `if`, or the end of the comprehension"
    );
    assert_eq!(unexpected_component.span, Some(Span::new(1, 28)));
}

#[test]
fn comprehension_clause_and_filter_chains_obey_the_expression_complexity_limit() {
    let mut supported = String::from("[value");
    for index in 0..127 {
        supported.push_str(&format!(" for value{index} in values"));
    }
    supported.push(']');
    parse_expression(&supported).expect("127 comprehension clauses should remain supported");

    let mut excessive = String::from("[value");
    for index in 0..128 {
        excessive.push_str(&format!(" for value{index} in values"));
    }
    excessive.push(']');
    let error =
        parse_expression(&excessive).expect_err("128 comprehension clauses should hit the limit");
    assert!(error
        .message
        .contains("expression chain exceeds the supported recursion limit of 128"));

    let mut excessive_filters = String::from("[value for value in values");
    for _ in 0..127 {
        excessive_filters.push_str(" if ready");
    }
    excessive_filters.push(']');
    let error = parse_expression(&excessive_filters)
        .expect_err("clauses and filters should share one complexity budget");
    assert!(error
        .message
        .contains("expression chain exceeds the supported recursion limit of 128"));
}

#[test]
fn conditional_expressions_are_low_precedence_and_right_associative() {
    let expression = parse_expression("a or b if c else d if e else f or g")
        .expect("conditional expression should parse");
    let ExprKind::Conditional {
        then_expr,
        condition,
        else_expr,
    } = expression.kind
    else {
        panic!("expected outer conditional expression");
    };
    assert!(matches!(
        then_expr.kind,
        ExprKind::Binary {
            op: BinaryOp::Or,
            ..
        }
    ));
    assert!(matches!(condition.kind, ExprKind::Name(ref name) if name == "c"));
    assert!(matches!(
        else_expr.kind,
        ExprKind::Conditional {
            else_expr,
            ..
        } if matches!(
            else_expr.kind,
            ExprKind::Binary {
                op: BinaryOp::Or,
                ..
            }
        )
    ));
}

#[test]
fn conditional_expression_requires_else_arm() {
    let error = parse_expression("value if ready")
        .expect_err("a conditional expression without `else` must be rejected");
    assert_eq!(
        error.message,
        "conditional expression requires `else` and an alternative value"
    );
    assert_eq!(error.span, Some(Span::new(1, 7)));
}

#[test]
fn d3_parser_preserves_assert_forms_keyword_span_and_comma_boundary() {
    let bare = parse_stmt_from("assert ready\n").expect("bare assertion should parse");
    let Stmt::Assert(bare) = bare else {
        panic!("expected assertion statement");
    };
    assert_eq!(bare.span, Span::new(1, 1));
    assert!(matches!(bare.condition.kind, ExprKind::Name(ref name) if name == "ready"));
    assert!(bare.message.is_none());

    let custom =
        parse_stmt_from("assert left == right, message\n").expect("custom assertion should parse");
    let Stmt::Assert(custom) = custom else {
        panic!("expected assertion statement");
    };
    assert_eq!(custom.span, Span::new(1, 1));
    assert!(matches!(
        custom.condition.kind,
        ExprKind::Binary {
            op: BinaryOp::Eq,
            ..
        }
    ));
    assert!(matches!(
        custom.message,
        Some(Expr {
            kind: ExprKind::Name(ref name),
            ..
        }) if name == "message"
    ));

    let nested = parse_stmt_from("assert check(1, 2), format(3, 4)\n")
        .expect("commas inside calls must not terminate either assertion expression");
    assert!(matches!(
        nested,
        Stmt::Assert(AssertStmt {
            condition:
                Expr {
                    kind: ExprKind::Call { ref args, .. },
                    ..
                },
            message:
                Some(Expr {
                    kind: ExprKind::Call {
                        args: ref message_args,
                        ..
                    },
                    ..
                }),
            ..
        }) if args.len() == 2 && message_args.len() == 2
    ));

    let missing_message =
        parse_stmt_from("assert true,\n").expect_err("trailing assertion comma needs a message");
    assert_eq!(missing_message.code, "AU1101");
    assert_eq!(missing_message.span, Some(Span::new(1, 13)));
}

#[test]
fn parser_preserves_duration_nanoseconds_and_keeps_literal_payloads_nonnegative() {
    for (source, expected_nanos) in [
        ("5ms", 5_000_000),
        ("2s", 2_000_000_000),
        ("1m", 60_000_000_000),
    ] {
        let parsed = parse_expression(source).expect("duration literal should parse");
        assert!(matches!(
            parsed.kind,
            ExprKind::DurationNanos(value) if value == expected_nanos
        ));
    }

    let parsed = parse_expression("-1ms").expect("negative duration expression should parse");
    assert!(matches!(
        parsed.kind,
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } if matches!(expr.kind, ExprKind::DurationNanos(1_000_000))
    ));
}

#[test]
fn parse_expression_reports_trailing_tokens_and_primary_errors() {
    let lex_error =
        parse_expression("\"unterminated").expect_err("expected expression lexing failure");
    assert!(lex_error.message.contains("unterminated string literal"));
    assert_eq!(lex_error.code, "AU1001");

    let trailing = parse_expression("1 2").expect_err("expected trailing-token parse failure");
    assert!(trailing
        .message
        .contains("unexpected trailing tokens after expression"));
    assert_eq!(trailing.code, "AU1101");

    let unexpected = parse_expression(")").expect_err("expected unmatched-delimiter failure");
    assert!(unexpected.message.contains("no matching opener"));
    assert_eq!(unexpected.code, "AU1001");

    let borrow_sequence =
        parse_expression("borrow value").expect_err("expected adjacent-name failure");
    let arbitrary_sequence =
        parse_expression("legacy value").expect_err("expected adjacent-name failure");
    assert_eq!(borrow_sequence.message, arbitrary_sequence.message);
    assert!(borrow_sequence.help.is_empty());
    assert!(borrow_sequence.edits.is_empty());
    assert_eq!(borrow_sequence.code, "AU1101");

    let identity = parse_expression("value is None").expect("Batch 1 admits contextual None tests");
    assert!(matches!(
        identity.kind,
        ExprKind::IsNone { negated: false, .. }
    ));

    let bool_expr = parse_expression("true").expect("bool literal should parse");
    assert!(matches!(bool_expr.kind, ExprKind::Bool(true)));

    let string_expr = parse_expression("\"aura\"").expect("string literal should parse");
    assert!(matches!(string_expr.kind, ExprKind::String(ref value) if value == "aura"));
}

#[test]
fn d4_parser_accepts_single_quoted_expressions_patterns_and_fstring_arguments() {
    let single_quoted_fstring =
        parse_expression("f'aura'").expect_err("single-quoted f-strings remain unsupported");
    assert_eq!(
        single_quoted_fstring.message,
        "f-strings must be double-quoted; use `f\"...\"`"
    );
    assert_eq!(single_quoted_fstring.code, "AU1002");

    let string_expr = parse_expression("'aura'").expect("single-quoted string should parse");
    assert!(matches!(
        string_expr.kind,
        ExprKind::String(ref value) if value == "aura"
    ));

    let pattern = parse_pattern_from("'ready'").expect("single-quoted pattern should parse");
    assert!(matches!(
        pattern,
        Pattern::Literal(LiteralPattern {
            kind: LiteralPatternKind::String(ref value),
            ..
        }) if value == "ready"
    ));

    let formatted = parse_expression("f\"{echo('{left')}\"")
        .expect("braces inside a single-quoted interpolation argument should stay literal");
    let ExprKind::FString(parts) = formatted.kind else {
        panic!("expected f-string expression");
    };
    let [FormatPart::Expr(interpolation)] = parts.as_slice() else {
        panic!("expected one interpolation");
    };
    let ExprKind::Call { args, .. } = &interpolation.kind else {
        panic!("expected interpolation call");
    };
    assert!(matches!(
        args.as_slice(),
        [Argument {
            value: Expr {
                kind: ExprKind::String(value),
                ..
            },
            ..
        }] if value == "{left"
    ));
}

#[test]
fn parses_static_f_string_format_specifications_after_complete_expressions() {
    let expression = parse_expression("f\"{values[1:3]} {count:*>+12,d}\"")
        .expect("format specifications should follow complete interpolation expressions");
    let ExprKind::FString(parts) = expression.kind else {
        panic!("expected an f-string");
    };
    assert!(matches!(parts.first(), Some(FormatPart::Expr(_))));
    assert!(matches!(
        parts.last(),
        Some(FormatPart::Formatted { spec, .. }) if spec == "*>+12,d"
    ));
}

#[test]
fn nested_f_string_format_fields_become_a_run_time_spec() {
    let expression = parse_expression("f\"{value:>{width}.{digits}f}\"")
        .expect("a spec with replacement fields parses");
    let ExprKind::FString(parts) = expression.kind else {
        panic!("expected an f-string");
    };
    let [FormatPart::Expr(part)] = parts.as_slice() else {
        panic!("expected one run-time formatted part, found {parts:?}");
    };
    let (value, spec) = crate::sema::dynamic_format_parts(part).expect("a run-time spec part");
    assert!(matches!(&value.kind, ExprKind::Name(name) if name == "value"));
    let ExprKind::FString(spec_parts) = &spec.kind else {
        panic!("the spec is an f-string");
    };
    assert_eq!(spec_parts.len(), 5, "{spec_parts:?}");
    let error = parse_expression("f\"{value:{width:>3}}\"")
        .expect_err("a field inside a spec has no spec of its own");
    assert_eq!(error.code, "AU1101");
    assert!(error.message.contains("cannot have its own specification"));
}

#[test]
fn comparison_chains_keep_every_operator_at_one_precedence_level() {
    for (source, expected_ops, expected_columns) in [
        (
            "1 < 2 < 3",
            vec![CompareOp::Less, CompareOp::Less],
            vec![3, 7],
        ),
        (
            "1 == 1 == 1",
            vec![CompareOp::Eq, CompareOp::Eq],
            vec![3, 8],
        ),
        (
            "1 < 2 == 2",
            vec![CompareOp::Less, CompareOp::Eq],
            vec![3, 7],
        ),
        (
            "1 == 1 < 2",
            vec![CompareOp::Eq, CompareOp::Less],
            vec![3, 8],
        ),
        (
            "1 in xs not in ys",
            vec![CompareOp::In, CompareOp::NotIn],
            vec![3, 9],
        ),
    ] {
        let expr = parse_expression(source).expect("a comparison chain should parse");
        let ExprKind::CompareChain { links, .. } = &expr.kind else {
            panic!("{source} should parse as one comparison chain, found {expr:?}");
        };
        assert_eq!(
            links.iter().map(|link| link.op).collect::<Vec<_>>(),
            expected_ops,
            "{source}"
        );
        assert_eq!(
            links
                .iter()
                .map(|link| link.op_span.column)
                .collect::<Vec<_>>(),
            expected_columns,
            "{source}"
        );
    }

    for (source, expected_negated) in [("1 in xs", false), ("1 not in xs", true)] {
        let expr = parse_expression(source).expect("a membership test should parse");
        let ExprKind::Membership { negated, .. } = &expr.kind else {
            panic!("{source} should parse as a membership test, found {expr:?}");
        };
        assert_eq!(*negated, expected_negated, "{source}");
    }
}

#[test]
fn d6_parser_preserves_parameter_modes_and_keeps_own_out_of_match() {
    let item = parse_item_from(
        "def modes(copy_value: int32, inferred: str, owned: own str, shared: str, mutable: mut str):\n    pass\n",
    )
    .expect("all ordinary parameter modes should parse");
    let Item::Function(function) = item else {
        panic!("expected function item");
    };
    assert_eq!(
        function
            .params
            .iter()
            .map(|param| param.mode)
            .collect::<Vec<_>>(),
        vec![
            ParamMode::Default,
            ParamMode::Default,
            ParamMode::Own,
            ParamMode::Default,
            ParamMode::BorrowMut,
        ]
    );

    let own_loop = parse_stmt_from("for item in own values:\n    pass\n")
        .expect("owned place iteration should parse");
    assert!(matches!(
        own_loop,
        Stmt::For(ForStmt {
            borrow_mode: Some(ReceiverKind::Value),
            ..
        })
    ));

    // ADR-0022 Q2 inverts this: bare `match` is shared and `match own` is the
    // consuming form, so `own` is now exactly what a consuming match writes.
    let own_match = parse_stmt_from("match own value:\n    case _:\n        pass\n")
        .expect("`match own` is the consuming form");
    let Stmt::Match(own_match) = own_match else {
        panic!("expected match statement");
    };
    assert_eq!(own_match.capability, ReceiverKind::Value);
}

#[test]
fn parse_item_rejects_public_impl_and_non_item_tokens() {
    let public_impl =
        parse_item_from("public impl Show for Point:\n    pass\n").expect_err("public impl");
    assert!(public_impl
        .message
        .contains("`public` is not allowed on `impl` blocks"));

    let non_item = parse_item_from("return 1\n").expect_err("non-item token");
    assert!(non_item
        .message
        .contains("expected `class`, `enum`, `extern`, `def`, `trait`, or `impl`"));
}

#[test]
fn parse_module_imports_and_generic_bounds_cover_success_paths() {
    let module = parse(
        [
            "import pkg.tools",
            "from pkg.user import Box, wrap",
            "",
            "public def map[T: Show + Clone](value: T):",
            "    return",
            "",
            "public def main():",
            "    return",
            "",
            "count = 1",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("module should parse");

    assert_eq!(module.imports.len(), 2);
    assert_eq!(module.items.len(), 2);
    assert_eq!(module.constants.len(), 1);
    assert_eq!(module.constants[0].name, "count");
    assert_eq!(module.top_level_stmts.len(), 0);

    let Item::Function(function_decl) = &module.items[0] else {
        panic!("expected first item to be a function");
    };
    assert_eq!(function_decl.type_params, vec!["T"]);
    assert_eq!(
        function_decl
            .type_param_bounds
            .get("T")
            .expect("function bound")
            .len(),
        2
    );
}

#[test]
fn parse_module_constants_preserves_visibility_annotation_and_source_order() {
    let module =
        parse("first = 1\npublic second: int64 = first + 1\ndef main():\n    print(second)\n")
            .expect("module constants");
    assert_eq!(module.constants.len(), 2);
    assert_eq!(module.constants[0].name, "first");
    assert!(!module.constants[0].public);
    assert_eq!(module.constants[1].name, "second");
    assert!(module.constants[1].public);
    assert!(module.constants[1].annotation.is_some());
    assert!(module.top_level_stmts.is_empty());
}

#[test]
fn parse_module_accepts_a_public_copy_class_beside_a_public_constant() {
    let module = parse(
        "public copy class Pair:\n    public left: float64\n    public right: float64\n\npublic copy = 1\n",
    )
    .expect("a public copy class should parse");
    let class_decl = module
        .items
        .iter()
        .find_map(|item| match item {
            Item::Class(class_decl) => Some(class_decl),
            _ => None,
        })
        .expect("the module should hold the class");
    assert!(class_decl.public);
    assert!(class_decl.copy);
    assert_eq!(class_decl.name, "Pair");
    // `copy` is still an ordinary name for a constant.
    assert_eq!(module.constants.len(), 1);
    assert_eq!(module.constants[0].name, "copy");
}

#[test]
fn parse_preserves_module_mutability_beside_an_explicit_entry() {
    let module = parse("mut counter = 0\ndef main():\n    pass\n")
        .expect("the explicit entry permits a module binding");
    let [counter] = module.constants.as_slice() else {
        panic!("expected one module binding");
    };
    assert_eq!(counter.name, "counter");
    assert!(counter.mutable);
    assert!(module.top_level_stmts.is_empty());
}

#[test]
fn parse_script_mode_keeps_mutable_locals_beside_module_constants() {
    let module = parse(
        "limit: int32 = 2\nmut counter: int32 = 0\nwhile counter < limit:\n    counter += 1\nprint(counter)\n",
    )
    .expect("script-mode mutable locals must parse");
    assert_eq!(module.constants.len(), 1);
    assert_eq!(module.constants[0].name, "limit");
    assert!(matches!(
        module.top_level_stmts.as_slice(),
        [
            Stmt::Assign(AssignStmt { mutable: true, .. }),
            Stmt::While(_),
            Stmt::Expr(_)
        ]
    ));
}

#[test]
fn parse_top_level_plain_assignment_reuses_an_existing_mutable_script_local() {
    let module = parse("mut count = 0\ncount = count + 1\ncount += 1\nprint(count)\n")
        .expect("top-level reassignment must remain in the script statement stream");

    assert!(module.constants.is_empty());
    assert!(matches!(
        module.top_level_stmts.as_slice(),
        [
            Stmt::Assign(AssignStmt {
                mutable: true,
                target: AssignTarget::Name(first),
                op: None,
                ..
            }),
            Stmt::Assign(AssignStmt {
                mutable: false,
                target: AssignTarget::Name(second),
                op: None,
                ..
            }),
            Stmt::Assign(AssignStmt {
                mutable: false,
                target: AssignTarget::Name(third),
                op: Some(BinaryOp::Add),
                ..
            }),
            Stmt::Expr(_),
        ] if first == "count" && second == "count" && third == "count"
    ));
}

#[test]
fn parse_import_aliases_preserve_target_and_local_names() {
    let module = parse(
        [
            "import pkg.tools as tools",
            "from pkg.user import Box as UserBox, wrap, User as Person",
            "",
            "def main():",
            "    return",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("import aliases should parse");

    let ImportKind::Module { path, alias } = &module.imports[0].kind else {
        panic!("expected module import");
    };
    assert_eq!(path, &vec!["pkg".to_string(), "tools".to_string()]);
    assert_eq!(alias.as_deref(), Some("tools"));

    let ImportKind::From { module_path, names } = &module.imports[1].kind else {
        panic!("expected from import");
    };
    assert_eq!(module_path, &vec!["pkg".to_string(), "user".to_string()]);
    assert_eq!(names.len(), 3);
    assert_eq!(names[0].name, "Box");
    assert_eq!(names[0].alias.as_deref(), Some("UserBox"));
    assert_eq!(names[1].name, "wrap");
    assert_eq!(names[1].alias, None);
    assert_eq!(names[2].name, "User");
    assert_eq!(names[2].alias.as_deref(), Some("Person"));
}

#[test]
fn keyword_only_parameter_markers_preserve_the_binding_boundary() {
    let item = parse_item_from("def configure(path: str, *, retries: int32):\n    return\n")
        .expect("Batch 1 ratifies keyword-only parameters");
    let Item::Function(function) = item else {
        panic!("expected function")
    };
    assert!(!function.params[0].keyword_only);
    assert!(function.params[1].keyword_only);
}

#[test]
fn import_alias_diagnostics_cover_invalid_and_duplicate_bindings() {
    let cases = [
        (
            "import pkg.tools as\n",
            "AU1101",
            "expected identifier after `as`",
        ),
        (
            "from pkg.tools import run as\n",
            "AU1101",
            "expected identifier after `as`",
        ),
        (
            "import pkg.tools as _\n",
            "AU2999",
            "`_` cannot be used as an import alias",
        ),
        (
            "import pkg.tools as def\n",
            "AU2999",
            "reserved words cannot be used as import aliases",
        ),
        (
            "from pkg.tools import run, run as again\n",
            "AU2999",
            "import target `run` appears more than once",
        ),
        (
            "from pkg.tools import run as task, stop as task\n",
            "AU2999",
            "duplicate import binding `task`",
        ),
    ];

    for (source, code, message) in cases {
        let error = parse(source).expect_err(source);
        assert_eq!(error.code, code, "unexpected code for {source:?}");
        assert!(
            error.message.contains(message),
            "unexpected diagnostic for {source:?}: {}",
            error.message
        );
    }
}

#[test]
fn parse_structural_items_tolerate_blank_lines_and_pass() {
    let class_item = parse_item_from(
        [
            "copy class Box[T]:",
            "",
            "    pass",
            "    value: T",
            "    public def read(own self) -> T:",
            "        return self.value",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("class should parse");
    match &class_item {
        Item::Class(class_decl) => {
            assert!(class_decl.copy);
            assert_eq!(class_decl.type_params, vec!["T"]);
            assert_eq!(class_decl.fields.len(), 1);
            assert_eq!(class_decl.methods.len(), 1);
        }
        other => panic!("expected class item, got {other:?}"),
    }

    let enum_item = parse_item_from(
        ["enum Flag[T]:", "", "    On", "    Off(T)"]
            .join("\n")
            .as_str(),
    )
    .expect("enum should parse");
    match &enum_item {
        Item::Enum(enum_decl) => {
            assert_eq!(enum_decl.type_params, vec!["T"]);
            assert_eq!(enum_decl.variants.len(), 2);
        }
        other => panic!("expected enum item, got {other:?}"),
    }

    let trait_item = parse_item_from(
        ["trait Show:", "", "    pass", "    def render(self)"]
            .join("\n")
            .as_str(),
    )
    .expect("trait should parse");
    match &trait_item {
        Item::Trait(trait_decl) => {
            assert!(trait_decl.supertraits.is_empty());
            assert_eq!(trait_decl.methods.len(), 1);
            assert!(matches!(
                named_type_ref(&trait_decl.methods[0].return_type),
                Some(("None", args)) if args.is_empty()
            ));
        }
        other => panic!("expected trait item, got {other:?}"),
    }

    let supertrait_item = parse_item_from(
        ["trait Child: Parent, Debug[T]:", "    def render(self)"]
            .join("\n")
            .as_str(),
    )
    .expect("trait with supertraits should parse");
    match &supertrait_item {
        Item::Trait(trait_decl) => {
            assert_eq!(trait_decl.supertraits.len(), 2);
            assert!(matches!(
                named_type_ref(&trait_decl.supertraits[0]),
                Some(("Parent", args)) if args.is_empty()
            ));
            assert!(matches!(
                named_type_ref(&trait_decl.supertraits[1]),
                Some(("Debug", args)) if args.len() == 1
            ));
        }
        other => panic!("expected trait item, got {other:?}"),
    }

    let impl_item = parse_item_from(
        [
            "impl[T] Show for Box[T]:",
            "",
            "    pass",
            "    def render(self) -> None:",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("impl should parse");
    match &impl_item {
        Item::Impl(impl_decl) => {
            assert_eq!(impl_decl.type_params, vec!["T"]);
            assert_eq!(impl_decl.methods.len(), 1);
        }
        other => panic!("expected impl item, got {other:?}"),
    }
}

#[test]
fn parser_skips_synthetic_newlines_inside_indented_item_blocks() {
    let mut class_parser = Parser::new(tokens_with_newline_after_first_indent(
        "class Box:\n    value: int32\n",
    ));
    let class_item = class_parser
        .parse_item()
        .expect("class parser should skip synthetic newlines");
    assert!(matches!(class_item, Item::Class(_)));

    let mut enum_parser = Parser::new(tokens_with_newline_after_first_indent(
        "enum Flag:\n    On\n",
    ));
    let enum_item = enum_parser
        .parse_item()
        .expect("enum parser should skip synthetic newlines");
    assert!(matches!(enum_item, Item::Enum(_)));

    let mut trait_parser = Parser::new(tokens_with_newline_after_first_indent(
        "trait Show:\n    def render(self)\n",
    ));
    let trait_item = trait_parser
        .parse_item()
        .expect("trait parser should skip synthetic newlines");
    assert!(matches!(trait_item, Item::Trait(_)));

    let mut impl_parser = Parser::new(tokens_with_newline_after_first_indent(
        "impl Show for Box:\n    def render(self):\n        pass\n",
    ));
    let impl_item = impl_parser
        .parse_item()
        .expect("impl parser should skip synthetic newlines");
    assert!(matches!(impl_item, Item::Impl(_)));
}

#[test]
fn parse_params_and_receivers_cover_error_and_receiver_only_forms() {
    let class_item = parse_item_from(
        [
            "class Counter:",
            "    def read(self):",
            "        pass",
            "    def read_explicit(self):",
            "        pass",
            "    def consume(own self):",
            "        pass",
            "    def bump(mut self, amount: int32 = 1):",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("class should parse");

    let Item::Class(class_decl) = class_item else {
        panic!("expected class");
    };
    assert_eq!(class_decl.methods.len(), 4);
    assert_eq!(class_decl.methods[0].receiver, Some(ReceiverKind::Borrow));
    assert_eq!(class_decl.methods[0].params.len(), 0);
    assert_eq!(class_decl.methods[1].receiver, Some(ReceiverKind::Borrow));
    assert_eq!(class_decl.methods[1].params.len(), 0);
    assert_eq!(class_decl.methods[2].receiver, Some(ReceiverKind::Value));
    assert_eq!(class_decl.methods[2].params.len(), 0);
    assert_eq!(
        class_decl.methods[3].receiver,
        Some(ReceiverKind::BorrowMut)
    );
    assert_eq!(class_decl.methods[3].params.len(), 1);

    let typed_self = parse_item_from(
        [
            "class Counter:",
            "    def read(self: Counter) -> int32:",
            "        return self.value",
        ]
        .join("\n")
        .as_str(),
    )
    .expect_err("typed self should fail with the receiver teaching diagnostic");
    assert_eq!(
        typed_self.message,
        "`self: Type` is not a method receiver; use `self` for shared access, `own self` to consume, or `mut self` to mutate"
    );

    let borrow_param_sequence = parse_item_from(
        ["def read(borrow counter: Counter):", "    pass"]
            .join("\n")
            .as_str(),
    )
    .expect_err("an adjacent-name parameter sequence should fail");
    let arbitrary_param_sequence = parse_item_from(
        ["def read(legacy counter: Counter):", "    pass"]
            .join("\n")
            .as_str(),
    )
    .expect_err("the same arbitrary adjacent-name sequence should fail");
    assert_eq!(
        borrow_param_sequence.message,
        arbitrary_param_sequence.message
    );
    assert!(borrow_param_sequence.help.is_empty());
    assert!(borrow_param_sequence.edits.is_empty());

    let bad_owned_param = parse_item_from(
        ["def read(own counter: Counter):", "    pass"]
            .join("\n")
            .as_str(),
    )
    .expect_err("prefix owned parameter should fail");
    assert_eq!(
        bad_owned_param.message,
        "ordinary owned parameters must be written as `name: own Type`"
    );

    let late_borrow_receiver = parse_item_from(
        [
            "class Counter:",
            "    def read(value: int32, mut self):",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect_err("mutable method receivers must come first");
    assert!(late_borrow_receiver
        .message
        .contains("method receiver must be the first parameter"));

    let late_owned_receiver = parse_item_from(
        [
            "class Counter:",
            "    def consume(value: int32, own self):",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect_err("owned method receivers must come first");
    assert!(late_owned_receiver
        .message
        .contains("method receiver must be the first parameter"));
}

#[test]
fn parser_treats_from_as_a_contextual_expression_and_argument_name() {
    let name = parse_expression("from").expect("`from` should parse as an expression name");
    assert!(matches!(name.kind, ExprKind::Name(ref value) if value == "from"));

    let call = parse_expression("choose(from=\"source\")")
        .expect("`from` should parse as a named argument");
    let ExprKind::Call { args, .. } = call.kind else {
        panic!("expected call expression");
    };
    assert!(matches!(
        args.as_slice(),
        [Argument {
            name: Some(name),
            ..
        }] if name == "from"
    ));

    let module = parse("from pkg.tools import choose\n").expect("from-import should still parse");
    assert!(matches!(
        module.imports.as_slice(),
        [ImportDecl {
            kind: ImportKind::From { .. },
            ..
        }]
    ));

    let local_bindings = parse(
        [
            "def main() -> int32:",
            "    mut from = 1",
            "    from += 1",
            "    return from",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("`from` should parse in local bindings and reassignment targets");
    let Item::Function(main) = &local_bindings.items[0] else {
        panic!("expected function item");
    };
    assert!(matches!(
        main.body.as_slice(),
        [
            Stmt::Assign(AssignStmt {
                target: AssignTarget::Name(first),
                mutable: true,
                ..
            }),
            Stmt::Assign(AssignStmt {
                target: AssignTarget::Name(second),
                op: Some(BinaryOp::Add),
                ..
            }),
            Stmt::Return(_),
        ] if first == "from" && second == "from"
    ));

    let top_level_bindings = parse("mut from = 1\nfrom = 2\nprint(from)\n")
        .expect("`from` should parse in top-level bindings and reassignment targets");
    assert_eq!(top_level_bindings.imports.len(), 0);
    assert!(matches!(
        top_level_bindings.top_level_stmts.as_slice(),
        [Stmt::Assign(_), Stmt::Assign(_), Stmt::Expr(_)]
    ));
}

#[test]
fn parse_statement_and_operator_variants_cover_remaining_forms() {
    let less_eq = parse_expression("a <= b").expect("<= expression should parse");
    assert!(matches!(
        less_eq.kind,
        ExprKind::Binary {
            op: BinaryOp::LessEq,
            ..
        }
    ));

    let greater_eq = parse_expression("a >= b").expect(">= expression should parse");
    assert!(matches!(
        greater_eq.kind,
        ExprKind::Binary {
            op: BinaryOp::GreaterEq,
            ..
        }
    ));

    for (source, expected) in [
        ("value -= 1\n", Some(BinaryOp::Sub)),
        ("value *= 1\n", Some(BinaryOp::Mul)),
        ("value /= 1\n", Some(BinaryOp::Div)),
        ("value //= 1\n", Some(BinaryOp::FloorDiv)),
        ("value %= 1\n", Some(BinaryOp::Mod)),
    ] {
        let stmt = parse_stmt_from(source).expect("compound assignment should parse");
        let Stmt::Assign(assign) = stmt else {
            panic!("expected assignment statement");
        };
        assert_eq!(assign.op, expected);
    }

    let floor_chain = parse_expression("8 // 3 * 2").expect("floor division should parse");
    assert!(matches!(
        floor_chain.kind,
        ExprKind::Binary {
            op: BinaryOp::Mul,
            left,
            ..
        } if matches!(left.kind, ExprKind::Binary { op: BinaryOp::FloorDiv, .. })
    ));

    let tokens = lex("==\n").expect("tokens");
    let mut parser = Parser::new(tokens);
    let bad = parser
        .parse_assignment_operator()
        .expect_err("invalid assignment operator should fail");
    assert!(bad
        .message
        .contains("expected assignment operator, found EqEq"));
}

#[test]
fn bitwise_shift_and_power_precedence_matches_the_accepted_grammar() {
    let expression = parse_expression("1 | 2 ^ 3 & 4 << 1 + 1 < 100")
        .expect("bitwise precedence expression should parse");
    let ExprKind::Binary {
        op: BinaryOp::Less,
        left,
        ..
    } = expression.kind
    else {
        panic!("comparison should remain looser than bitwise operators");
    };
    let ExprKind::Binary {
        op: BinaryOp::BitOr,
        right: xor,
        ..
    } = left.kind
    else {
        panic!("bitwise-or should be the loosest bitwise level");
    };
    let ExprKind::Binary {
        op: BinaryOp::BitXor,
        right: and,
        ..
    } = xor.kind
    else {
        panic!("bitwise-xor should bind inside bitwise-or");
    };
    let ExprKind::Binary {
        op: BinaryOp::BitAnd,
        right: shift,
        ..
    } = and.kind
    else {
        panic!("bitwise-and should bind inside bitwise-xor");
    };
    let ExprKind::Binary {
        op: BinaryOp::Shl,
        right: additive,
        ..
    } = shift.kind
    else {
        panic!("shift should bind inside bitwise-and");
    };
    assert!(matches!(
        additive.kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));

    let power = parse_expression("2 ** 3 ** 2").expect("power should parse");
    assert!(matches!(
        power.kind,
        ExprKind::Binary {
            op: BinaryOp::Pow,
            right,
            ..
        } if matches!(right.kind, ExprKind::Binary { op: BinaryOp::Pow, .. })
    ));
    let negated = parse_expression("-2 ** 2").expect("unary-left power should parse");
    assert!(matches!(
        negated.kind,
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } if matches!(expr.kind, ExprKind::Binary { op: BinaryOp::Pow, .. })
    ));
    let negative_exponent = parse_expression("2 ** -2").expect("unary exponent should parse");
    assert!(matches!(
        negative_exponent.kind,
        ExprKind::Binary {
            op: BinaryOp::Pow,
            right,
            ..
        } if matches!(right.kind, ExprKind::Unary { op: UnaryOp::Neg, .. })
    ));
    assert!(matches!(
        parse_expression("~1")
            .expect("bitwise not should parse")
            .kind,
        ExprKind::Unary {
            op: UnaryOp::BitNot,
            ..
        }
    ));

    for (source, expected) in [
        ("value &= 1\n", BinaryOp::BitAnd),
        ("value |= 1\n", BinaryOp::BitOr),
        ("value ^= 1\n", BinaryOp::BitXor),
        ("value <<= 1\n", BinaryOp::Shl),
        ("value >>= 1\n", BinaryOp::Shr),
        ("value **= 2\n", BinaryOp::Pow),
    ] {
        let Stmt::Assign(assign) = parse_stmt_from(source).expect("compound operator should parse")
        else {
            panic!("expected assignment statement");
        };
        assert_eq!(assign.op, Some(expected), "{source}");
    }
}

#[test]
fn parser_helpers_cover_brackets_keywords_and_member_names() {
    let tokens = lex("list[dict[str, int32]] | None\n").expect("tokens");
    let parser = Parser::new(tokens);
    assert_eq!(parser.skip_type_tokens(0), 11);

    let unclosed_type =
        lex("list[dict[str, int32]\n").expect_err("unclosed type brackets should fail lexing");
    assert_eq!(unclosed_type.code, "AU1001");
    assert!(unclosed_type.message.contains("expected `]`"));

    let tokens = lex("[value]\n").expect("tokens");
    let parser = Parser::new(tokens);
    assert_eq!(parser.skip_bracketed_tokens(0), Some(3));

    let unclosed_bracket = lex("[value\n").expect_err("unclosed bracket should fail lexing");
    assert_eq!(unclosed_bracket.code, "AU1001");
    assert!(unclosed_bracket.message.contains("expected `]`"));

    let tokens = lex("import name\n").expect("tokens");
    let mut parser = Parser::new(tokens);
    assert!(parser.at_keyword_import());
    assert!(!parser.at_keyword_from());
    assert!(parser.eat_simple(&TokenKind::KwImport).is_some());
    assert!(parser.eat_simple(&TokenKind::KwFrom).is_none());

    let tokens = lex("spawn\n").expect("tokens");
    let mut parser = Parser::new(tokens);
    assert_eq!(
        parser.expect_member_name().expect("spawn member name"),
        "spawn".to_string()
    );

    let tokens = lex("1\n").expect("tokens");
    let mut parser = Parser::new(tokens);
    let err = parser
        .expect_member_name()
        .expect_err("numeric member name should fail");
    assert!(err
        .message
        .contains("expected member name, found IntLiteral"));

    let tokens = lex("1\n").expect("tokens");
    let mut parser = Parser::new(tokens);
    let err = parser
        .expect_identifier()
        .expect_err("numeric identifier should fail");
    assert!(err.message.contains("expected identifier"));

    let custom = parser.error_here("custom parser error");
    assert_eq!(custom.message, "custom parser error");
}

#[test]
fn parse_expression_reports_recursion_limit_for_deep_nesting() {
    let depth = crate::limits::RECURSION_LIMIT + 32;
    let mut source = "(".repeat(depth);
    source.push('1');
    source.push_str(&")".repeat(depth));

    let error = parse_expression(&source).expect_err("deeply nested expressions should fail");
    assert!(error.message.contains("recursion limit"));
}

#[test]
fn parse_expression_reports_the_chain_limit_for_many_not_operators() {
    let supported = format!("{}true", "not ".repeat(crate::limits::RECURSION_LIMIT - 1));
    parse_expression(&supported).expect("a supported-length `not` chain should parse");

    let excessive = format!("{}true", "not ".repeat(crate::limits::RECURSION_LIMIT + 32));
    let error = parse_expression(&excessive).expect_err("an excessive `not` chain should fail");
    assert!(error.message.contains("expression chain exceeds"));
}

#[test]
fn parse_expression_accepts_reasonably_deep_generated_expressions() {
    let depth = 32usize;
    let mut source = "(".repeat(depth);
    source.push('1');
    source.push_str(&")".repeat(depth));

    let expr = parse_expression(&source).expect("generated nested expressions should parse");
    assert!(matches!(expr.kind, ExprKind::Group(_)));
}

#[test]
fn parser_reports_recursion_limits_for_nested_statements_types_and_patterns() {
    let depth = crate::limits::RECURSION_LIMIT + 32;

    let mut statement_source = String::from("def main() -> None:\n");
    for level in 0..depth {
        statement_source.push_str(&"    ".repeat(level + 1));
        statement_source.push_str("if true:\n");
    }
    statement_source.push_str(&"    ".repeat(depth + 1));
    statement_source.push_str("pass\n");
    let statement_error =
        parse(&statement_source).expect_err("deeply nested statements should fail");
    assert!(statement_error.message.contains("nesting exceeds"));

    let mut type_source = String::from("def main(value: ");
    type_source.push_str(&"list[".repeat(depth));
    type_source.push_str("int32");
    type_source.push_str(&"]".repeat(depth));
    type_source.push_str(") -> None:\n    pass\n");
    let type_error = parse_item_from(&type_source).expect_err("deeply nested types should fail");
    assert!(type_error.message.contains("nesting exceeds"));

    let mut pattern_source = "Wrap(".repeat(depth);
    pattern_source.push('_');
    pattern_source.push_str(&")".repeat(depth));
    let pattern_error =
        parse_pattern_from(&pattern_source).expect_err("deeply nested patterns should fail");
    assert!(pattern_error.message.contains("nesting exceeds"));
}

#[test]
fn parser_helpers_cover_specialization_and_format_parts() {
    let named = parse_expression("Value[int32](1)").expect("specialized call should parse");
    let ExprKind::Call { callee, .. } = named.kind else {
        panic!("expected call");
    };
    assert!(matches!(&callee.kind, ExprKind::Specialize { .. }));

    let indexed = parse_expression("values[idx]").expect("index expression");
    assert!(matches!(indexed.kind, ExprKind::Index { .. }));

    let multi_index = parse_expression("triple[str, int32, Lookup[bool]]")
        .expect("comma-separated index expression");
    let ExprKind::Index { index, .. } = multi_index.kind else {
        panic!("a bare multi-type suffix remains an index until callable context resolves it");
    };
    let ExprKind::Tuple(elements) = index.kind else {
        panic!("comma-separated index elements should be represented as a tuple");
    };
    assert_eq!(elements.len(), 3);
    assert!(matches!(
        elements[2].kind,
        ExprKind::Index {
            object: _,
            index: _
        }
    ));

    let tokens = lex("[Type].field\n").expect("tokens");
    let parser = Parser::new(tokens);
    assert!(!parser.starts_specialization_suffix(&indexed));

    let mut parser = Parser::new(vec![Token {
        kind: TokenKind::Eof,
        span: Span::new(1, 1),
    }]);
    let parts = parser
        .parse_format_parts("hello {config[\"name\"]} tail", Span::new(1, 1))
        .expect("format parts");
    assert_eq!(parts.len(), 3);

    let escaped = parser
        .parse_format_parts("{call(\"x\\\"y\")}", Span::new(1, 1))
        .expect("escaped interpolation");
    assert_eq!(escaped.len(), 1);

    let brace_escaped = parser
        .parse_format_parts("literal {{value}} tail", Span::new(1, 1))
        .expect("escaped literal braces should parse");
    assert_eq!(brace_escaped.len(), 1);
    let FormatPart::Literal(text) = &brace_escaped[0] else {
        panic!("expected literal brace escape to stay literal");
    };
    assert_eq!(text, "literal {value} tail");

    let empty = parser
        .parse_format_parts("value {}", Span::new(1, 1))
        .expect_err("empty interpolation should fail");
    assert!(empty
        .message
        .contains("f-string interpolation cannot be empty"));

    let invalid = parser
        .parse_format_parts("value {1 + }", Span::new(1, 1))
        .expect_err("invalid interpolation should fail");
    assert!(invalid.message.contains("invalid f-string interpolation"));

    let unterminated = parser
        .parse_format_parts("value {name", Span::new(1, 1))
        .expect_err("unterminated interpolation should fail");
    assert!(unterminated
        .message
        .contains("unterminated f-string interpolation"));
}

#[test]
fn array_coordinate_assignment_preserves_a_tuple_index_target() {
    let module = parse("def main():\n    values[0, 1] = 7\n")
        .expect("comma-separated Array coordinate assignment should parse");
    let Item::Function(function) = &module.items[0] else {
        panic!("expected main function");
    };
    let Stmt::Assign(assign) = &function.body[0] else {
        panic!("expected indexed assignment");
    };
    let AssignTarget::Index { index, .. } = &assign.target else {
        panic!("expected index assignment target");
    };
    let ExprKind::Tuple(coordinates) = &index.kind else {
        panic!("Array coordinates should remain a tuple index");
    };
    assert_eq!(coordinates.len(), 2);

    let single = parse("def main():\n    values[0] = 7\n")
        .expect("ordinary one-coordinate assignment should remain valid");
    let Item::Function(single_function) = &single.items[0] else {
        panic!("expected main function");
    };
    let Stmt::Assign(single_assign) = &single_function.body[0] else {
        panic!("expected indexed assignment");
    };
    let AssignTarget::Index { index, .. } = &single_assign.target else {
        panic!("expected one-coordinate index target");
    };
    assert!(matches!(index.kind, ExprKind::Int(0)));

    assert!(parse("def main():\n    values[0,] = 7\n").is_err());
    let mixed = parse("def main():\n    values[0, 1:] = 7\n")
        .expect("a coordinate and a slice select part of an Array");
    let Item::Function(mixed_function) = &mixed.items[0] else {
        panic!("expected main function");
    };
    let Stmt::Assign(mixed_assign) = &mixed_function.body[0] else {
        panic!("expected a selection assignment");
    };
    let AssignTarget::Index { index, .. } = &mixed_assign.target else {
        panic!("expected a selection target");
    };
    assert!(index_has_slice(index));
    let ExprKind::Tuple(components) = &index.kind else {
        panic!("a selection keeps one component for each axis");
    };
    assert!(array_axis_slice_parts(&components[0]).is_none());
    let slice = array_axis_slice_parts(&components[1]).expect("the second axis is a slice");
    assert!(slice.start.is_some() && slice.end.is_none() && slice.step.is_none());
}

#[test]
fn phase72_parser_preserves_owned_slice_forms_and_colon_spans() {
    for (source, has_start, has_end, colon_column) in [
        ("values[1:3]", true, true, 9),
        ("values[:3]", false, true, 8),
        ("values[1:]", true, false, 9),
        ("values[:]", false, false, 8),
        ("text[1:3]", true, true, 7),
    ] {
        let expr = parse_expression(source).expect("owned slice syntax should parse");
        let ExprKind::Slice {
            object,
            start,
            end,
            colon_span,
        } = expr.kind
        else {
            panic!("expected `{source}` to produce a distinct slice AST node");
        };
        assert!(matches!(object.kind, ExprKind::Name(_)));
        assert_eq!(start.is_some(), has_start, "{source}");
        assert_eq!(end.is_some(), has_end, "{source}");
        assert_eq!(colon_span.column, colon_column, "{source}");
    }

    let grouped = parse_expression("values[-2:(limit)]")
        .expect("grouped and negative endpoints should parse");
    let ExprKind::Slice { start, end, .. } = grouped.kind else {
        panic!("expected a slice");
    };
    assert!(matches!(
        start.as_deref().map(|expr| &expr.kind),
        Some(ExprKind::Unary {
            op: UnaryOp::Neg,
            ..
        })
    ));
    assert!(matches!(
        end.as_deref().map(|expr| &expr.kind),
        Some(ExprKind::Group(_))
    ));

    let multiline = parse_expression("values[\n    1\n    :\n    3\n]")
        .expect("slice endpoints may use delimiter continuation");
    let ExprKind::Slice { colon_span, .. } = multiline.kind else {
        panic!("expected a multiline slice");
    };
    assert_eq!((colon_span.line, colon_span.column), (3, 5));

    let fstring = parse_expression("f\"{values[1:3]}\"").expect("slice in f-string should parse");
    let ExprKind::FString(parts) = fstring.kind else {
        panic!("expected an f-string");
    };
    let FormatPart::Expr(interpolation) = &parts[0] else {
        panic!("expected an interpolation");
    };
    let ExprKind::Slice { colon_span, .. } = &interpolation.kind else {
        panic!("expected a slice interpolation");
    };
    assert_eq!(colon_span.column, 12);
}

#[test]
fn phase72_parser_keeps_index_specialization_and_postfix_chains_distinct() {
    let chained = parse_expression("values[1:][0]").expect("slice then index should parse");
    let ExprKind::Index { object, .. } = chained.kind else {
        panic!("outer postfix should remain an index");
    };
    assert!(matches!(object.kind, ExprKind::Slice { .. }));

    let specialized = parse_expression("list[int32]()[1:]")
        .expect("specialization, call, and slice should chain");
    let ExprKind::Slice { object, .. } = specialized.kind else {
        panic!("outer postfix should be a slice");
    };
    let ExprKind::Call { callee, .. } = object.kind else {
        panic!("slice base should remain a call");
    };
    assert!(matches!(callee.kind, ExprKind::Specialize { .. }));

    let indexed = parse_expression("values[index]").expect("plain indexing should remain valid");
    assert!(matches!(indexed.kind, ExprKind::Index { .. }));
}

#[test]
fn phase72_parser_reads_slice_steps_and_rejects_slice_assignment() {
    // A written step calls the hidden stepped-slice builtin with its
    // object, both endpoints (omitted ones marked), and the step. An empty
    // step leaves a one-colon slice.
    for (source, start_omitted, end_omitted) in [
        ("values[::2]", true, true),
        ("values[:3:2]", true, false),
        ("values[1::2]", false, true),
        ("values[1:3:-1]", false, false),
    ] {
        let expr = parse_expression(source).expect("stepped slices parse");
        let ExprKind::Call { callee, args } = &expr.kind else {
            panic!(
                "{source}: expected a stepped slice call, found {:?}",
                expr.kind
            );
        };
        assert!(
            matches!(&callee.kind, ExprKind::Name(name) if name == crate::call::STEPPED_SLICE_BUILTIN),
            "{source}"
        );
        assert_eq!(
            callee.span,
            Span::new(1, 8 + usize::from(!start_omitted)),
            "{source}"
        );
        assert_eq!(args.len(), 4, "{source}");
        assert!(matches!(&args[0].value.kind, ExprKind::Name(name) if name == "values"));
        assert_eq!(
            matches!(args[1].value.kind, ExprKind::BuiltinOmitted),
            start_omitted,
            "{source}"
        );
        assert_eq!(
            matches!(args[2].value.kind, ExprKind::BuiltinOmitted),
            end_omitted,
            "{source}"
        );
        assert!(!matches!(args[3].value.kind, ExprKind::BuiltinOmitted));
    }
    for source in ["values[::]", "values[1:3:]"] {
        let expr = parse_expression(source).expect("an empty step parses");
        assert!(
            matches!(expr.kind, ExprKind::Slice { .. }),
            "{source}: {:?}",
            expr.kind
        );
    }

    for (source, column, has_start, has_end) in [
        ("values[1:3] = replacement\n", 9, true, true),
        ("values[:] += replacement\n", 8, false, false),
    ] {
        let Stmt::Assign(assign) = parse_stmt_from(source).expect("a slice target parses") else {
            panic!("{source} should parse as an assignment");
        };
        let AssignTarget::Index { index, .. } = &assign.target else {
            panic!("{source} should assign through an index target");
        };
        let slice = array_axis_slice_parts(index).expect("the target is one slice");
        assert_eq!(slice.colon_span, Span::new(1, column), "{source}");
        assert_eq!(slice.start.is_some(), has_start, "{source}");
        assert_eq!(slice.end.is_some(), has_end, "{source}");
        assert!(slice.step.is_none(), "{source}");
    }
}

#[test]
fn index_components_mix_coordinates_and_slices() {
    for (source, slices) in [
        ("values[0:1,2]", [true, false]),
        ("values[0,1:2]", [false, true]),
        ("values[::2,:]", [true, true]),
    ] {
        let expr = parse_expression(source).expect("a slice may be one component of an index");
        let ExprKind::Index { index, .. } = &expr.kind else {
            panic!("{source} should stay an index expression: {:?}", expr.kind);
        };
        assert!(index_has_slice(index), "{source}");
        let ExprKind::Tuple(components) = &index.kind else {
            panic!("{source} should keep one component for each axis");
        };
        let found: Vec<bool> = components
            .iter()
            .map(|component| array_axis_slice_parts(component).is_some())
            .collect();
        assert_eq!(found, slices, "{source}");
    }
    let stepped = parse_expression("values[::-1, 1:3:2]").expect("stepped components parse");
    let ExprKind::Index { index, .. } = &stepped.kind else {
        panic!("expected an index expression");
    };
    let ExprKind::Tuple(components) = &index.kind else {
        panic!("expected two components");
    };
    let first = array_axis_slice_parts(&components[0]).expect("the first axis is a slice");
    assert!(first.start.is_none() && first.end.is_none() && first.step.is_some());
    let second = array_axis_slice_parts(&components[1]).expect("the second axis is a slice");
    assert!(second.start.is_some() && second.end.is_some() && second.step.is_some());
    assert!(!index_has_slice(&parse_expression("0").unwrap()));

    for source in ["values[0,]", "values[1:2:3:4]", "values[,1]"] {
        assert!(parse_expression(source).is_err(), "{source}");
    }
}

#[test]
fn parse_format_parts_reuses_the_current_recursion_budget() {
    let mut parser = Parser::new(lex("value\n").expect("tokenization should succeed"));
    parser.recursion_depth = crate::limits::RECURSION_LIMIT;
    let error = parser
        .parse_format_parts("value {1}", Span::new(1, 1))
        .expect_err("f-string interpolation should share the parser recursion budget");
    assert!(error.message.contains("expression nesting"));
}

#[test]
fn parser_helper_functions_cover_assignment_targets_and_span_offsets() {
    let span = Span::new(1, 1);
    assert_eq!(
        specialization_target_name(&Expr {
            kind: ExprKind::Name("Thing".to_string()),
            span,
        }),
        Some("Thing")
    );
    assert_eq!(
        specialization_target_name(&Expr {
            kind: ExprKind::Member {
                object: Box::new(Expr {
                    kind: ExprKind::Name("pkg".to_string()),
                    span,
                }),
                field: "Thing".to_string(),
            },
            span,
        }),
        Some("Thing")
    );
    assert_eq!(
        specialization_target_name(&Expr {
            kind: ExprKind::Bool(true),
            span,
        }),
        None
    );
    assert!(is_static_specialization_target_name("Thing"));
    assert!(!is_static_specialization_target_name("thing"));

    let member_target = assign_target_to_expr(
        AssignTarget::Member {
            object: Box::new(Expr {
                kind: ExprKind::Name("point".to_string()),
                span,
            }),
            field: "x".to_string(),
        },
        span,
    );
    assert!(matches!(member_target.kind, ExprKind::Member { .. }));

    let index_target = assign_target_to_expr(
        AssignTarget::Index {
            object: Box::new(Expr {
                kind: ExprKind::Name("values".to_string()),
                span,
            }),
            index: Box::new(Expr {
                kind: ExprKind::Int(0),
                span,
            }),
        },
        span,
    );
    assert!(matches!(index_target.kind, ExprKind::Index { .. }));

    let mut expr = Expr {
            kind: ExprKind::FString(vec![
                FormatPart::Literal("prefix".to_string()),
                FormatPart::Expr(Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(Expr {
                            kind: ExprKind::Member {
                                object: Box::new(Expr {
                                    kind: ExprKind::Name("task".to_string()),
                                    span,
                                }),
                                field: "join".to_string(),
                            },
                            span,
                        }),
                        args: vec![Argument {
                            name: Some("value".to_string()),
                            value: Expr {
                                kind: ExprKind::Map(vec![MapEntryExpr {
                                    key: Expr {
                                        kind: ExprKind::String("k".to_string()),
                                        span,
                                    },
                                    value: Expr {
                                        kind: ExprKind::List(vec![
                                            Expr {
                                                kind: ExprKind::Set(vec![Expr {
                                                    kind: ExprKind::Bool(true),
                                                    span,
                                                }]),
                                                span,
                                            },
                                            Expr {
                                                kind: ExprKind::Group(Box::new(Expr {
                                                    kind: ExprKind::Try(Box::new(Expr {
                                                        kind: ExprKind::Cast {
                                                            expr: Box::new(Expr {
                                                                kind: ExprKind::Unary {
                                                                    op: UnaryOp::Neg,
                                                                    expr: Box::new(Expr {
                                                                        kind: ExprKind::Binary {
                                                                            op: BinaryOp::Add,
                                                                            left: Box::new(Expr {
                                                                                kind: ExprKind::Float(
                                                                                    1.0,
                                                                                ),
                                                                                span,
                                                                            }),
                                                                            right: Box::new(Expr {
                                                                                kind: ExprKind::DurationNanos(
                                                                                    5_000_000,
                                                                                ),
                                                                                span,
                                                                            }),
                                                                        },
                                                                        span,
                                                                    }),
                                                                },
                                                                span,
                                                            }),
                                                            ty: TypeRef::named(
                                                                "float64",
                                                                vec![TypeRef::named(
                                                                    "list",
                                                                    vec![TypeRef::named(
                                                                        "int32",
                                                                        vec![],
                                                                        false,
                                                                        span,
                                                                    )],
                                                                    false,
                                                                    span,
                                                                )],
                                                                false,
                                                                span,
                                                            ),
                                                        },
                                                        span,
                                                    })),
                                                    span,
                                                })),
                                                span,
                                            },
                                        ]),
                                        span,
                                    },
                                }]),
                                span,
                            },
                            span,
                        }],
                    },
                    span,
                }),
            ]),
            span,
        };

    offset_expr_span(&mut expr, 7, 3);
    assert_eq!(expr.span.line, 7);
    assert_eq!(expr.span.column, 4);

    let mut ty = TypeRef::named(
        "dict",
        vec![TypeRef::named(
            "list",
            vec![TypeRef::named("int32", vec![], false, span)],
            false,
            span,
        )],
        false,
        span,
    );
    offset_type_ref_span(&mut ty, 9, 5);
    assert_eq!(ty.span.line, 9);
    assert_eq!(ty.span.column, 6);
    let (_, ty_args) = named_type_ref(&ty).expect("named Map type");
    assert_eq!(ty_args[0].span.line, 9);
    let (_, nested_args) = named_type_ref(&ty_args[0]).expect("named Vec type");
    assert_eq!(nested_args[0].span.column, 6);
}

#[test]
fn parse_control_flow_patterns_and_helper_errors_cover_more_branches() {
    let return_stmt = parse_stmt_from("return\n").expect("bare return should parse");
    assert!(matches!(
        return_stmt,
        Stmt::Return(ReturnStmt { value: None, .. })
    ));

    let assign_stmt =
        parse_stmt_from("mut count: int32 = 1\n").expect("annotated assignment should parse");
    assert!(matches!(
        assign_stmt,
        Stmt::Assign(AssignStmt {
            mutable: true,
            annotation: Some(_),
            ..
        })
    ));

    let match_stmt = parse_stmt_from(
        [
            "match mut value:",
            "    case true:",
            "        pass",
            "    case \"ok\":",
            "        pass",
            "    case -1:",
            "        pass",
            "    case Status.Ready(item):",
            "        pass",
            "    case _:",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("match with literal and variant patterns should parse");
    let Stmt::Match(match_stmt) = match_stmt else {
        panic!("expected match statement");
    };
    assert_eq!(match_stmt.capability, ReceiverKind::BorrowMut);
    assert!(matches!(
        match_stmt.arms[0].pattern,
        Pattern::Literal(LiteralPattern {
            kind: LiteralPatternKind::Bool(true),
            ..
        })
    ));
    assert!(matches!(
        match_stmt.arms[1].pattern,
        Pattern::Literal(LiteralPattern {
            kind: LiteralPatternKind::String(ref value),
            ..
        }) if value == "ok"
    ));
    assert!(matches!(
        match_stmt.arms[2].pattern,
        Pattern::Literal(LiteralPattern {
            kind: LiteralPatternKind::Int(_),
            ..
        })
    ));
    assert!(matches!(
        &match_stmt.arms[3].pattern,
        Pattern::Variant(VariantPattern {
            enum_name: Some(ref name),
            variant_name: ref variant,
            subpatterns,
            ..
        }) if name == "Status"
            && variant == "Ready"
            && matches!(subpatterns.as_slice(), [Pattern::Binding(binding)] if binding.name == "item")
    ));
    assert!(matches!(match_stmt.arms[4].pattern, Pattern::Wildcard(_)));

    let for_stmt = parse_stmt_from("for item in mut values:\n    pass\n")
        .expect("borrow-mut for should parse");
    assert!(matches!(
        for_stmt,
        Stmt::For(ForStmt {
            borrow_mode: Some(ReceiverKind::BorrowMut),
            ..
        })
    ));

    let with_binding = parse_stmt_from("with handle = open():\n    pass\n")
        .expect("with binding form should parse");
    assert!(matches!(
        with_binding,
        Stmt::With(WithStmt { ref binding, .. }) if binding == "handle"
    ));

    let start_soon_stmt = parse_stmt_from("group.start_soon(worker)\n")
        .expect("start_soon expression statements should parse");
    assert!(matches!(
        start_soon_stmt,
        Stmt::Expr(ExprStmt {
            expr: Expr {
                kind: ExprKind::Call { .. },
                ..
            },
            ..
        })
    ));

    let removed_select = parse_stmt_from("select:\n    case ready = jobs.get():\n        pass\n")
        .expect_err("select syntax should be rejected");
    assert!(!removed_select.message.is_empty());

    let while_stmt = parse_stmt_from("while true:\n    break\n").expect("while should parse");
    assert!(matches!(while_stmt, Stmt::While(_)));
    let continue_stmt = parse_stmt_from("continue\n").expect("continue should parse");
    assert!(matches!(continue_stmt, Stmt::Continue(_)));

    let bad_pattern = parse_stmt_from("match value:\n    case -name:\n        pass\n")
        .expect_err("invalid negative match pattern should fail");
    assert!(bad_pattern
        .message
        .contains("boolean/string/integer/float literals"));

    let out_of_range_pattern = parse_pattern_from("-170141183460469231731687303715884105729")
        .expect_err("negative pattern should fit the signed literal range");
    assert!(out_of_range_pattern
        .message
        .contains("negative integer literal in pattern is outside the supported range"));

    let bad_member = parse_expression("value.1").expect_err("numeric member should fail");
    assert!(bad_member
        .message
        .contains("expected member name, found IntLiteral"));
}

#[test]
fn match_guards_and_or_patterns_parse_in_statement_and_expression_forms() {
    let stmt = parse_stmt_from(
        "match value:\n    case Pair(1 | 2, (3 | 4)) if ready and mask | 1 == 3:\n        pass\n    case _:\n        pass\n",
    )
    .expect("guarded nested or-pattern should parse");
    let Stmt::Match(stmt) = stmt else {
        panic!("expected match statement");
    };
    let Pattern::Variant(variant) = &stmt.arms[0].pattern else {
        panic!("expected variant pattern");
    };
    assert!(matches!(variant.subpatterns[0], Pattern::Or(_)));
    assert!(matches!(variant.subpatterns[1], Pattern::Or(_)));
    assert!(stmt.arms[0].guard.is_some());
    assert!(stmt.arms[1].guard.is_none());

    let expr = parse_expression("match value:\n    case 1 | 2 if ready: 10\n    case _: 20\n")
        .expect("guarded match expression should parse");
    let ExprKind::Match { arms, .. } = expr.kind else {
        panic!("expected match expression");
    };
    assert!(matches!(arms[0].pattern, Pattern::Or(_)));
    assert!(arms[0].guard.is_some());

    let missing = parse_stmt_from("match value:\n    case 1 |:\n        pass\n")
        .expect_err("missing alternative should be rejected");
    assert_eq!(missing.code, "AU1101");
    assert!(missing.message.contains("requires a pattern after"));
}

#[test]
fn s1_frontend_every_pattern_form_can_anchor_an_or_pattern_at_its_own_source_span() {
    for (source, expected) in [
        ("(1 | 2) | 3", Span::new(1, 2)),
        ("Choice(1) | Choice(2)", Span::new(1, 1)),
        ("(1, value) | (2, value)", Span::new(1, 1)),
        ("value | value", Span::new(1, 1)),
        ("1 | 2", Span::new(1, 1)),
        ("_ | _", Span::new(1, 1)),
    ] {
        let pattern = parse_pattern_from(source).expect("or-pattern should parse");
        let Pattern::Or(pattern) = pattern else {
            panic!("expected `{source}` to produce an or-pattern");
        };
        assert_eq!(pattern.span, expected, "{source}");
        assert_eq!(pattern.alternatives.len(), 2, "{source}");
    }
}

#[test]
fn or_patterns_preserve_every_alternative_in_source_order() {
    let pattern = parse_pattern_from("1 | 2 | 3").expect("three-way or-pattern should parse");
    let Pattern::Or(pattern) = pattern else {
        panic!("expected an or-pattern");
    };

    assert_eq!(pattern.span, Span::new(1, 1));
    let values = pattern
        .alternatives
        .iter()
        .map(|alternative| match alternative {
            Pattern::Literal(LiteralPattern {
                kind: LiteralPatternKind::Int(value),
                ..
            }) => *value,
            other => panic!("expected integer alternative, got {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        vec![
            crate::integer::IntegerValue::from_literal(1),
            crate::integer::IntegerValue::from_literal(2),
            crate::integer::IntegerValue::from_literal(3),
        ]
    );
}

#[test]
fn s1_frontend_fstring_parser_treats_braces_inside_triple_quoted_arguments_as_string_content() {
    let expression = parse_expression("f\"{echo('''left } right''')}\"")
        .expect("triple-quoted argument content must not close interpolation");
    let ExprKind::FString(parts) = expression.kind else {
        panic!("expected an f-string");
    };
    let [FormatPart::Expr(interpolation)] = parts.as_slice() else {
        panic!("expected exactly one interpolation");
    };
    let ExprKind::Call { args, .. } = &interpolation.kind else {
        panic!("expected an interpolated call");
    };
    assert!(matches!(
        args.as_slice(),
        [Argument {
            value: Expr {
                kind: ExprKind::String(value),
                ..
            },
            ..
        }] if value == "left } right"
    ));
}

#[test]
fn s1_frontend_fstring_format_specs_require_a_real_expression_before_the_colon() {
    let error = parse_expression("f\"{:>10}\"")
        .expect_err("a format specification without an expression must fail");
    assert_eq!(error.code, "AU1101");
    assert!(error
        .message
        .contains("invalid f-string interpolation `:>10`"));
}

#[test]
fn s1_frontend_multi_element_tuple_types_accept_a_trailing_comma() {
    assert_eq!(
        shape_of(
            &parse_item_from("def accept(value: (int64, str,)):\n    pass\n")
                .expect("a multi-element tuple type accepts a trailing comma")
        ),
        shape_of(
            &parse_item_from("def accept(value: (int64, str)):\n    pass\n")
                .expect("tuple type without a trailing comma")
        )
    );
}

#[test]
fn parser_helper_functions_cover_format_offsets_and_specialization_checks() {
    let tokens = lex("Value[int32](1)\n").expect("tokenization should succeed");
    let mut parser = Parser::new(tokens);
    parser.index = 1;
    let expr = Expr {
        kind: ExprKind::Name("Value".to_string()),
        span: Span::new(1, 1),
    };
    assert!(parser.starts_specialization_suffix(&expr));
    assert_eq!(parser.skip_bracketed_tokens(1), Some(4));

    let tokens = lex("values[idx].clone()\n").expect("tokenization should succeed");
    let mut parser = Parser::new(tokens);
    parser.index = 1;
    let expr = Expr {
        kind: ExprKind::Name("values".to_string()),
        span: Span::new(1, 1),
    };
    assert!(!parser.starts_specialization_suffix(&expr));
    assert_eq!(parser.skip_bracketed_tokens(1), Some(4));

    let mut parser = Parser::new(lex("value\n").expect("tokenization should succeed"));
    let format_error = parser
        .parse_format_parts("{ }", Span::new(3, 4))
        .expect_err("empty interpolation should fail");
    assert!(format_error
        .message
        .contains("f-string interpolation cannot be empty"));

    let mut parser = Parser::new(lex("value\n").expect("tokenization should succeed"));
    let unterminated = parser
        .parse_format_parts("{value", Span::new(3, 4))
        .expect_err("unterminated interpolation should fail");
    assert!(unterminated
        .message
        .contains("unterminated f-string interpolation"));
}

#[test]
fn offset_helpers_cover_fstring_expression_parts() {
    let mut expr =
        parse_expression("f\"value={items[0]}\"").expect("f-string expression should parse");
    offset_expr_span(&mut expr, 7, 3);

    let ExprKind::FString(parts) = &expr.kind else {
        panic!("expected f-string expression");
    };
    let FormatPart::Expr(inner) = &parts[1] else {
        panic!("expected interpolation part");
    };
    assert_eq!(inner.span.line, 7);
    assert!(inner.span.column >= 3);

    let mut specialized = parse_expression("f\"value={Box[list[int32]](items[0])}\"")
        .expect("specialized f-string interpolation should parse");
    offset_expr_span(&mut specialized, 9, 5);
    let ExprKind::FString(specialized_parts) = &specialized.kind else {
        panic!("expected specialized f-string expression");
    };
    let FormatPart::Expr(specialized_inner) = &specialized_parts[1] else {
        panic!("expected specialized interpolation part");
    };
    let ExprKind::Call { callee, .. } = &specialized_inner.kind else {
        panic!("expected specialized call inside interpolation");
    };
    let ExprKind::Specialize { type_args, .. } = &callee.kind else {
        panic!("expected specialized callee inside interpolation");
    };
    assert_eq!(type_args[0].span.line, 9);
    assert!(type_args[0].span.column >= 5);
    let (_, specialized_args) = named_type_ref(&type_args[0]).expect("named Box type");
    assert_eq!(specialized_args[0].span.line, 9);
    assert!(specialized_args[0].span.column >= type_args[0].span.column);

    let mut comprehension =
        parse_expression("f\"values={[value for value in values if value > 0]}\"")
            .expect("comprehension inside f-string interpolation should parse");
    offset_expr_span(&mut comprehension, 11, 7);
    let ExprKind::FString(parts) = &comprehension.kind else {
        panic!("expected f-string expression");
    };
    let FormatPart::Expr(inner) = &parts[1] else {
        panic!("expected comprehension interpolation");
    };
    let ExprKind::Comprehension { output, clauses } = &inner.kind else {
        panic!("expected comprehension inside interpolation");
    };
    assert!(matches!(output, ComprehensionOutput::List(_)));
    assert_eq!(clauses[0].span.line, 11);
    assert!(clauses[0].span.column >= 7);
    assert!(matches!(
        clauses[0].target,
        BindingTarget::Name { span, .. } if span.line == 11 && span.column >= 7
    ));
    assert_eq!(clauses[0].iterable.span.line, 11);
    assert_eq!(clauses[0].filters[0].span.line, 11);

    let mut type_ref = TypeRef::named(
        "Box",
        vec![TypeRef::named(
            "list",
            vec![TypeRef::named("int32", Vec::new(), false, Span::new(1, 11))],
            false,
            Span::new(1, 7),
        )],
        false,
        Span::new(1, 3),
    );
    offset_type_ref_span(&mut type_ref, 12, 4);
    assert_eq!(type_ref.span, Span::new(12, 7));
    let (_, type_ref_args) = named_type_ref(&type_ref).expect("named Box type");
    assert_eq!(type_ref_args[0].span, Span::new(12, 11));
    let (_, inner_args) = named_type_ref(&type_ref_args[0]).expect("named Vec type");
    assert_eq!(inner_args[0].span, Span::new(12, 15));

    let mut function_type = TypeRef::function(
        vec![TypeRef::named("str", Vec::new(), false, Span::new(1, 7))],
        TypeRef::named("bool", Vec::new(), false, Span::new(1, 18)),
        Span::new(1, 3),
    );
    offset_type_ref_span(&mut function_type, 14, 5);
    assert_eq!(function_type.span, Span::new(14, 8));
    let (params, return_type) = function_type
        .function_parts()
        .expect("function type should remain structural after span offset");
    assert_eq!(params[0].span, Span::new(14, 12));
    assert_eq!(params[0].ty.span, Span::new(14, 12));
    assert_eq!(return_type.span, Span::new(14, 23));
}

#[test]
fn fstring_interpolation_preserves_nested_operator_source_spans() {
    let expression = parse_expression(
        "f\"{left if ready else right}|{needle in haystack}|{low < value <= high}\"",
    )
    .expect("supported operators should parse inside f-string interpolations");

    let ExprKind::FString(parts) = expression.kind else {
        panic!("expected an f-string expression");
    };
    let [FormatPart::Expr(conditional), FormatPart::Literal(first_separator), FormatPart::Expr(membership), FormatPart::Literal(second_separator), FormatPart::Expr(comparison)] =
        parts.as_slice()
    else {
        panic!("expected three interpolations separated by literal pipes");
    };
    assert_eq!(first_separator, "|");
    assert_eq!(second_separator, "|");

    let ExprKind::Conditional {
        then_expr,
        condition,
        else_expr,
    } = &conditional.kind
    else {
        panic!("expected a conditional interpolation");
    };
    assert_eq!(conditional.span, Span::new(1, 4));
    assert_eq!(then_expr.span, Span::new(1, 4));
    assert_eq!(condition.span, Span::new(1, 12));
    assert_eq!(else_expr.span, Span::new(1, 23));

    let ExprKind::Membership {
        value,
        container,
        operator_span,
        ..
    } = &membership.kind
    else {
        panic!("expected a membership interpolation");
    };
    assert_eq!(membership.span, Span::new(1, 31));
    assert_eq!(value.span, Span::new(1, 31));
    assert_eq!(*operator_span, Span::new(1, 38));
    assert_eq!(container.span, Span::new(1, 41));

    let ExprKind::CompareChain { first, links } = &comparison.kind else {
        panic!("expected a comparison-chain interpolation");
    };
    assert_eq!(comparison.span, Span::new(1, 52));
    assert_eq!(first.span, Span::new(1, 52));
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].op_span, Span::new(1, 56));
    assert_eq!(links[0].operand.span, Span::new(1, 58));
    assert_eq!(links[1].op_span, Span::new(1, 64));
    assert_eq!(links[1].operand.span, Span::new(1, 67));
}

#[test]
fn fstring_map_comprehension_preserves_exact_nested_source_spans() {
    let expression = parse_expression(
        "f\"mapped={ {Box[def(mut list[int32], own (str, bool)) -> bool](lambda own item, mut sink: item): right for (left, (right,)) in pairs if ready} }\"",
    )
    .expect("a map comprehension with nested typed expressions should parse in an f-string");

    assert_eq!(expression.span, Span::new(1, 1));
    let ExprKind::FString(parts) = &expression.kind else {
        panic!("expected an f-string");
    };
    let FormatPart::Expr(comprehension) = &parts[1] else {
        panic!("expected a comprehension interpolation");
    };
    assert_eq!(comprehension.span, Span::new(1, 12));

    let ExprKind::Comprehension { output, clauses } = &comprehension.kind else {
        panic!("expected an interpolated comprehension");
    };
    let ComprehensionOutput::Map { key, value } = output else {
        panic!("expected a map comprehension");
    };
    assert_eq!(key.span, Span::new(1, 13));
    assert_eq!(value.span, Span::new(1, 98));

    let ExprKind::Call { callee, args } = &key.kind else {
        panic!("expected the map key to be a specialized call");
    };
    let ExprKind::Specialize { type_args, .. } = &callee.kind else {
        panic!("expected the map key callee to be specialized");
    };
    let TypeRefKind::Function {
        params,
        return_type,
        ..
    } = &type_args[0].kind
    else {
        panic!("expected a structural function type argument");
    };
    assert_eq!(type_args[0].span, Span::new(1, 17));
    assert_eq!(params[0].mode, ParamMode::BorrowMut);
    assert_eq!(params[0].span, Span::new(1, 21));
    assert_eq!(params[0].ty.span, Span::new(1, 25));
    let (_, list_args) = named_type_ref(&params[0].ty).expect("expected list parameter type");
    assert_eq!(list_args[0].span, Span::new(1, 30));

    assert_eq!(params[1].mode, ParamMode::Own);
    assert_eq!(params[1].span, Span::new(1, 38));
    assert_eq!(params[1].ty.span, Span::new(1, 42));
    let tuple_elements = params[1]
        .ty
        .elements()
        .expect("expected tuple parameter type");
    assert_eq!(tuple_elements[0].span, Span::new(1, 43));
    assert_eq!(tuple_elements[1].span, Span::new(1, 48));
    assert_eq!(return_type.span, Span::new(1, 58));

    assert_eq!(args[0].span, Span::new(1, 64));
    let ExprKind::Lambda {
        params: lambda_params,
        body: crate::ast::ClosureBody::Expression(body),
        ..
    } = &args[0].value.kind
    else {
        panic!("expected the specialized call argument to be a lambda");
    };
    assert_eq!(lambda_params[0].mode, ParamMode::Own);
    assert_eq!(lambda_params[0].span, Span::new(1, 75));
    assert_eq!(lambda_params[1].mode, ParamMode::BorrowMut);
    assert_eq!(lambda_params[1].span, Span::new(1, 85));
    assert_eq!(body.span, Span::new(1, 91));

    assert_eq!(clauses[0].span, Span::new(1, 104));
    let BindingTarget::Tuple {
        elements,
        span: target_span,
    } = &clauses[0].target
    else {
        panic!("expected a tuple comprehension target");
    };
    assert_eq!(*target_span, Span::new(1, 109));
    assert!(matches!(
        &elements[0],
        BindingTarget::Name { name, span }
            if name == "left" && *span == Span::new(1, 109)
    ));
    let BindingTarget::Tuple {
        elements: nested,
        span: nested_span,
    } = &elements[1]
    else {
        panic!("expected a recursively nested tuple target");
    };
    assert_eq!(*nested_span, Span::new(1, 116));
    assert!(matches!(
        &nested[0],
        BindingTarget::Name { name, span }
            if name == "right" && *span == Span::new(1, 116)
    ));
    assert_eq!(clauses[0].iterable.span, Span::new(1, 128));
    assert_eq!(clauses[0].filters[0].span, Span::new(1, 137));
}

#[test]
fn parser_covers_blank_lines_empty_literals_and_specialization_offsets() {
    let class_decl = parse_item_from("class Box:\n\n    value: int32\n")
        .expect("class with blank lines should parse");
    assert_eq!(class_decl.name(), "Box");

    let enum_decl =
        parse_item_from("enum Flag:\n\n    On\n").expect("enum with blank lines should parse");
    assert_eq!(enum_decl.name(), "Flag");

    let trait_decl = parse_item_from("trait Named:\n\n    def name(self) -> str\n")
        .expect("trait with blank lines should parse");
    assert_eq!(trait_decl.name(), "Named");

    let impl_decl = parse_item_from(
        "impl Named for Box:\n\n    def name(self) -> str:\n        return \"box\"\n",
    )
    .expect("impl with blank lines should parse");
    assert_eq!(impl_decl.name(), "Named");

    let match_stmt = parse_stmt_from("match value:\n\n    case 1:\n        pass\n")
        .expect("match with blank lines should parse");
    assert!(matches!(match_stmt, Stmt::Match(_)));

    let start_soon_stmt = parse_stmt_from("group.start_soon(worker)\n")
        .expect("start_soon expression statements should parse");
    assert!(matches!(start_soon_stmt, Stmt::Expr(_)));

    let empty_list = parse_expression("[]").expect("empty list should parse");
    assert!(matches!(empty_list.kind, ExprKind::List(ref items) if items.is_empty()));

    let empty_map = parse_expression("{}").expect("empty map should parse");
    assert!(matches!(empty_map.kind, ExprKind::Map(ref items) if items.is_empty()));

    let tokens = lex("Value[int32].make()\n").expect("tokenization should succeed");
    let mut parser = Parser::new(tokens);
    parser.index = 1;
    let expr = Expr {
        kind: ExprKind::Name("Value".to_string()),
        span: Span::new(1, 1),
    };
    assert!(parser.starts_specialization_suffix(&expr));
    assert_eq!(parser.skip_bracketed_tokens(1), Some(4));

    for expression in [
        "list[int64].with_capacity(4)",
        "dict[str, int64].with_capacity(4)",
        "set[str].with_capacity(4)",
    ] {
        parse_expression(expression).expect("builtin collection associated call should parse");
    }

    let unclosed_specialization =
        lex("Value[int32\n").expect_err("unclosed specialization should fail lexing");
    assert_eq!(unclosed_specialization.code, "AU1001");
    assert!(unclosed_specialization.message.contains("expected `]`"));

    let invalid_pattern = parse_stmt_from("match value:\n    case +name:\n        pass\n")
        .expect_err("invalid match pattern should fail");
    assert!(invalid_pattern
        .message
        .contains("boolean/string/integer/float literals"));

    let mut specialize =
        parse_expression("Value[int32](1)").expect("specialization expression should parse");
    offset_expr_span(&mut specialize, 9, 4);
    let ExprKind::Call { callee, .. } = &specialize.kind else {
        panic!("expected call expression");
    };
    let ExprKind::Specialize {
        expr: inner,
        type_args,
    } = &callee.kind
    else {
        panic!("expected specialization callee");
    };
    assert_eq!(inner.span.line, 9);
    assert_eq!(type_args[0].span.line, 9);
}

#[test]
fn parse_match_expressions_in_argument_and_nested_block_positions() {
    let call_expr = parse_expression(
        [
            "print_text(match value:",
            "    case 1: \"a\"",
            "    case _: \"b\")",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("match expression argument should parse");
    let ExprKind::Call { args, .. } = &call_expr.kind else {
        panic!("expected call expression");
    };
    assert_eq!(args.len(), 1);
    assert!(matches!(args[0].value.kind, ExprKind::Match { .. }));

    let nested_match_return = parse_stmt_from(
        [
            "return match outer:",
            "    case Outer.A:",
            "        match inner:",
            "            case Inner.X: 1",
            "            case Inner.Y: 2",
            "    case Outer.B: 3",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("nested block-form match expression should parse");
    let Stmt::Return(ReturnStmt {
        value: Some(expr), ..
    }) = nested_match_return
    else {
        panic!("expected return statement with value");
    };
    let ExprKind::Match { arms, .. } = &expr.kind else {
        panic!("expected outer match expression");
    };
    assert_eq!(arms.len(), 2);
    assert!(matches!(arms[0].value.kind, ExprKind::Match { .. }));
}

#[test]
fn parser_accepts_multiline_expressions_without_newline_skipping_workarounds() {
    let function = parse_item_from(
        [
            "def add(",
            "    left: int32,",
            "    right: int32",
            ") -> int32:",
            "    return left + right",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("function parameters should continue inside parentheses");
    let Item::Function(function) = function else {
        panic!("expected function item");
    };
    assert_eq!(function.params.len(), 2);

    let call = parse_expression(["add(", "    1,", "    2", ")"].join("\n").as_str())
        .expect("call arguments should continue inside parentheses");
    assert!(matches!(
        call.kind,
        ExprKind::Call { ref args, .. } if args.len() == 2
    ));

    let list = parse_expression(["[", "    1,", "    2", "]"].join("\n").as_str())
        .expect("list elements should continue inside brackets");
    assert!(matches!(list.kind, ExprKind::List(ref values) if values.len() == 2));

    let map = parse_expression(
        ["{", "    \"left\": 1,", "    \"right\": 2", "}"]
            .join("\n")
            .as_str(),
    )
    .expect("map entries should continue inside braces");
    assert!(matches!(map.kind, ExprKind::Map(ref entries) if entries.len() == 2));

    let grouped = parse_expression(["(", "    1 +", "    2", ")"].join("\n").as_str())
        .expect("grouped arithmetic should continue inside parentheses");
    assert!(matches!(grouped.kind, ExprKind::Group(_)));
}

#[test]
fn parser_preserves_match_layout_islands_nested_in_delimiters() {
    let call = parse_expression(
        [
            "choose(",
            "    match value:",
            "        case 1: \"one\"",
            "        case _: \"other\"",
            ")",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("a block-form match should parse as a multiline call argument");
    let ExprKind::Call { args, .. } = call.kind else {
        panic!("expected call expression");
    };
    assert!(matches!(args[0].value.kind, ExprKind::Match { .. }));

    let list = parse_expression(
        [
            "[match value:",
            "    case 1: \"one\"",
            "    case _: \"other\"]",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("the match suite should dedent before a same-line closing bracket");
    let ExprKind::List(values) = list.kind else {
        panic!("expected list expression");
    };
    assert!(matches!(values[0].kind, ExprKind::Match { .. }));

    let nested = parse_expression(
        [
            "consume([",
            "    match outer:",
            "        case 1:",
            "            match inner:",
            "                case 2: \"two\"",
            "                case _: \"other\"",
            "        case _: \"outer\"",
            "])",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("nested match islands should coexist with ordinary delimiter continuation");
    assert!(matches!(nested.kind, ExprKind::Call { .. }));

    let multiline_scrutinee = parse_expression(
        [
            "choose(",
            "    match inspect(",
            "        value",
            "    ):",
            "        case 1: \"one\"",
            "        case _: \"other\"",
            ")",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("a delimited match header may contain a continued scrutinee");
    assert!(matches!(
        multiline_scrutinee.kind,
        ExprKind::Call { ref args, .. }
            if matches!(args[0].value.kind, ExprKind::Match { .. })
    ));

    let visually_indented_closer = parse_item_from(
        [
            "def main():",
            "    print(",
            "        match 1:",
            "            case 1: \"one\"",
            "                )",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("a match container closer may use arbitrary continuation indentation");
    assert!(matches!(visually_indented_closer, Item::Function(_)));
}

#[test]
fn parser_additional_payload_return_and_match_expression_edges_are_covered() {
    let mixed_payload = parse_item_from("enum Bad:\n    Value(first: int32, str)\n")
        .expect_err("mixed named and positional payloads should fail");
    assert!(mixed_payload
        .message
        .contains("enum variant payloads must be either all named or all positional"));

    let match_expr = parse_expression(
        ["match mut value:", "    case Ready: 1", "    case _: 2"]
            .join("\n")
            .as_str(),
    )
    .expect("borrow-mut match expression should parse");
    let ExprKind::Match {
        capability, arms, ..
    } = &match_expr.kind
    else {
        panic!("expected match expression");
    };
    assert_eq!(*capability, ReceiverKind::BorrowMut);
    assert_eq!(arms.len(), 2);

    let delimited_match_expr = parse_expression("(match value:\n    case Ready:\n        1\n)")
        .expect("delimited multiline match expression should parse");
    assert!(matches!(delimited_match_expr.kind, ExprKind::Group(_)));

    let span = Span::new(1, 1);
    let mut manual_match = Expr {
        kind: ExprKind::Match {
            scrutinee: Box::new(Expr {
                kind: ExprKind::Name("value".to_string()),
                span,
            }),
            capability: ReceiverKind::Borrow,
            arms: vec![MatchExprArm {
                guard: None,
                pattern: Pattern::Wildcard(span),
                value: Expr {
                    kind: ExprKind::Int(1),
                    span,
                },
                span,
            }],
        },
        span,
    };
    offset_expr_span(&mut manual_match, 4, 2);
    let ExprKind::Match {
        scrutinee, arms, ..
    } = &manual_match.kind
    else {
        panic!("expected manual match expression");
    };
    assert_eq!(scrutinee.span.line, 4);
    assert_eq!(scrutinee.span.column, 3);
    assert_eq!(arms[0].span.line, 4);
    assert_eq!(arms[0].span.column, 3);
    assert_eq!(arms[0].value.span.column, 3);
}

#[test]
fn parser_additional_blank_line_and_pattern_overflow_edges_are_covered() {
    let class_item = parse_item_from("class Box:\n\n\n    pass\n")
        .expect("class with repeated blank lines should parse");
    assert_eq!(class_item.name(), "Box");

    let enum_item = parse_item_from("enum Flag:\n\n\n    On\n")
        .expect("enum with repeated blank lines should parse");
    assert_eq!(enum_item.name(), "Flag");

    let while_stmt = parse_stmt_from("while true:\n\n    pass\n")
        .expect("while body should tolerate leading blank lines");
    assert!(matches!(while_stmt, Stmt::While(_)));

    let expr_stmt = parse_stmt_from("value\n").expect("plain expression statements should parse");
    assert!(matches!(expr_stmt, Stmt::Expr(_)));

    let overflow = parse_stmt_from(
        "match value:\n    case -170141183460469231731687303715884105729:\n        pass\n",
    )
    .expect_err("negative pattern literals outside the signed range should fail");
    assert!(overflow.message.contains("outside the supported range"));
}

#[test]
fn parser_additional_trait_impl_block_and_helper_edges_are_covered() {
    let class_item = parse_item_from(
        ["class Box:", "    value: int32", "", "    pass"]
            .join("\n")
            .as_str(),
    )
    .expect("class with blank lines between members should parse");
    assert_eq!(class_item.name(), "Box");

    let enum_item = parse_item_from(["enum Flag:", "    On", "", "    Off"].join("\n").as_str())
        .expect("enum with blank lines between variants should parse");
    assert_eq!(enum_item.name(), "Flag");

    let trait_item = parse_item_from(
        ["trait Mapper[T]:", "    def map(value: T)", "", "    pass"]
            .join("\n")
            .as_str(),
    )
    .expect("trait with repeated blank lines should parse");
    match trait_item {
        Item::Trait(trait_decl) => {
            assert_eq!(trait_decl.type_params, vec!["T"]);
            assert_eq!(trait_decl.methods.len(), 1);
        }
        other => panic!("expected trait item, found {other:?}"),
    }

    let impl_item = parse_item_from(
        [
            "impl Mapper[T] for Box[T]:",
            "    def map(self):",
            "        pass",
            "",
            "    pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("impl with trait args and repeated blank lines should parse");
    match impl_item {
        Item::Impl(impl_decl) => {
            assert_eq!(impl_decl.trait_name, "Mapper");
            assert_eq!(impl_decl.trait_args.len(), 1);
            assert_eq!(impl_decl.methods.len(), 1);
        }
        other => panic!("expected impl item, found {other:?}"),
    }

    let match_stmt = parse_stmt_from(
        [
            "match value:",
            "    case _:",
            "        pass",
            "",
            "    case _:",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("match with blank lines should parse");
    let Stmt::Match(match_stmt) = match_stmt else {
        panic!("expected match statement");
    };
    assert_eq!(match_stmt.capability, ReceiverKind::Borrow);
    assert_eq!(match_stmt.arms.len(), 2);

    // ADR-0022: bare iteration is shared, spelled with no modifier at all.
    let for_stmt =
        parse_stmt_from("for item in values:\n    pass\n").expect("bare for-loop should parse");
    let Stmt::For(for_stmt) = for_stmt else {
        panic!("expected for statement");
    };
    assert_eq!(for_stmt.borrow_mode, None);

    let with_stmt =
        parse_stmt_from("with resource as handle:\n    pass\n").expect("with/as form should parse");
    let Stmt::With(with_stmt) = with_stmt else {
        panic!("expected with statement");
    };
    assert_eq!(with_stmt.binding, "handle");

    let wait_any_stmt = parse_stmt_from("winner = wait_any(tasks, timeout=1ms)\n")
        .expect("wait_any assignments should parse");
    assert!(matches!(wait_any_stmt, Stmt::Assign(_)));

    let whitespace_heavy_item = parse_item_from(
        [
            "class Holder:",
            "    value: int32",
            "    ",
            "    def read(self) -> int32:",
            "        return self.value",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("class with whitespace-only blank lines should parse");
    let Item::Class(class_decl) = whitespace_heavy_item else {
        panic!("expected class item");
    };
    assert_eq!(class_decl.methods.len(), 1);

    let whitespace_heavy_enum = parse_item_from(
        ["enum State:", "    Ready", "    ", "    Waiting"]
            .join("\n")
            .as_str(),
    )
    .expect("enum with whitespace-only blank lines should parse");
    let Item::Enum(enum_decl) = whitespace_heavy_enum else {
        panic!("expected enum item");
    };
    assert_eq!(enum_decl.variants.len(), 2);

    let whitespace_heavy_trait = parse_item_from(
        [
            "trait Show:",
            "    def show(self) -> str",
            "    ",
            "    pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("trait with whitespace-only blank lines should parse");
    let Item::Trait(trait_decl) = whitespace_heavy_trait else {
        panic!("expected trait item");
    };
    assert_eq!(trait_decl.methods.len(), 1);

    let whitespace_heavy_impl = parse_item_from(
        [
            "impl Show for Holder:",
            "    def show(self) -> str:",
            "        return \"ok\"",
            "    ",
            "    pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("impl with whitespace-only blank lines should parse");
    let Item::Impl(impl_decl) = whitespace_heavy_impl else {
        panic!("expected impl item");
    };
    assert_eq!(impl_decl.methods.len(), 1);

    let if_stmt = parse_stmt_from(["if true:", "    pass", "", "    pass"].join("\n").as_str())
        .expect("if block with blank lines should parse");
    assert!(matches!(if_stmt, Stmt::If(_)));

    let match_with_whitespace_only_gap = parse_stmt_from(
        [
            "match value:",
            "    case _:",
            "        pass",
            "    ",
            "    case _:",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("match should tolerate whitespace-only blank lines between arms");
    assert!(matches!(match_with_whitespace_only_gap, Stmt::Match(_)));

    let removed_select = parse_stmt_from(
        [
            "select:",
            "    case after(1ms):",
            "        pass",
            "    ",
            "    case after(2ms):",
            "        pass",
        ]
        .join("\n")
        .as_str(),
    )
    .expect_err("select syntax should stay removed");
    assert!(!removed_select.message.is_empty());

    let with_binding_equals_stmt = parse_stmt_from("with handle = open():\n    pass\n")
        .expect("with binding=value form should parse");
    let Stmt::With(with_binding_equals_stmt) = with_binding_equals_stmt else {
        panic!("expected with statement");
    };
    assert_eq!(with_binding_equals_stmt.binding, "handle");

    let whitespace_only_block_stmt =
        parse_stmt_from(["if true:", "    ", "    pass"].join("\n").as_str())
            .expect("blocks should tolerate whitespace-only blank lines");
    assert!(matches!(whitespace_only_block_stmt, Stmt::If(_)));

    let tokens = lex("value[\n]\n").expect("tokens");
    let parser = Parser::new(tokens);
    assert!(!parser.is_assignment_stmt());

    let tokens = lex("indirect Value\n").expect("tokens");
    let parser = Parser::new(tokens);
    assert_eq!(parser.skip_type_tokens(0), 2);

    let tokens = lex("[[value]]\n").expect("tokens");
    let parser = Parser::new(tokens);
    assert_eq!(parser.skip_bracketed_tokens(0), Some(5));

    let fstring = parse_expression("f\"{{1}}\"")
        .expect("f-string interpolation with nested set braces should parse");
    assert!(matches!(fstring.kind, ExprKind::FString(_)));

    let trait_with_default_method = parse_item_from(
        [
            "trait Named:",
            "    def name(self) -> str",
            "    def label(self) -> str:",
            "        return self.name()",
        ]
        .join("\n")
        .as_str(),
    )
    .expect("trait default method should parse");
    let Item::Trait(trait_decl) = trait_with_default_method else {
        panic!("expected trait item");
    };
    assert_eq!(trait_decl.methods.len(), 2);
    assert!(trait_decl.methods[0].body.is_empty());
    assert!(matches!(
        trait_decl.methods[1].body.as_slice(),
        [Stmt::Return(ReturnStmt { value: Some(_), .. })]
    ));
}

#[test]
fn parser_skips_synthetic_newlines_inside_statement_and_expression_blocks() {
    let mut function_parser = Parser::new(tokens_with_newline_after_first_indent(
        "def main():\n    return 1\n",
    ));
    let function_item = function_parser
        .parse_item()
        .expect("function body should skip synthetic newlines");
    assert!(matches!(function_item, Item::Function(_)));

    let mut match_stmt_parser = Parser::new(tokens_with_newline_after_first_indent(
        "match value:\n    case _:\n        pass\n",
    ));
    let match_stmt = match_stmt_parser
        .parse_stmt()
        .expect("match statement should skip synthetic newlines");
    assert!(matches!(match_stmt, Stmt::Match(_)));

    let mut match_expr_parser = Parser::new(tokens_with_newline_after_first_indent(
        "match value:\n    case _: 1\n",
    ));
    let match_expr = match_expr_parser
        .parse_expr()
        .expect("match expression should skip synthetic newlines");
    assert!(matches!(match_expr.kind, ExprKind::Match { .. }));
}

#[test]
fn parser_internal_helpers_cover_member_names_patterns_and_match_terminators() {
    let member = parse_expression("object.from").expect("keyword member names should parse");
    assert!(matches!(member.kind, ExprKind::Member { ref field, .. } if field == "from"));

    let variant_pattern =
        parse_pattern_from("Result.Ok(value, _)").expect("variant subpatterns should parse");
    assert!(matches!(
        variant_pattern,
        Pattern::Variant(VariantPattern { subpatterns, .. }) if subpatterns.len() == 2
    ));

    let empty_class_pattern =
        parse_pattern_from("Result.Ok()").expect("empty parentheses parse as a class pattern");
    assert!(matches!(
        empty_class_pattern,
        Pattern::Class(ClassPattern { fields, .. }) if fields.is_empty()
    ));

    let span = Span::new(1, 1);
    let mut parser = Parser::new(vec![
        Token {
            kind: TokenKind::Dedent,
            span,
        },
        Token {
            kind: TokenKind::Identifier("next".to_string()),
            span,
        },
        Token {
            kind: TokenKind::Eof,
            span,
        },
    ]);
    parser.index = 1;
    parser
        .expect_match_expr_arm_terminator()
        .expect("a consumed dedent should terminate a match expression arm");

    let mut parser = Parser::new(vec![Token {
        kind: TokenKind::Eof,
        span,
    }]);
    parser
        .expect_match_expr_arm_terminator()
        .expect("EOF should terminate a match expression arm");

    let mut parser = Parser::new(vec![
        Token {
            kind: TokenKind::Identifier("next".to_string()),
            span,
        },
        Token {
            kind: TokenKind::Eof,
            span,
        },
    ]);
    let error = parser
        .expect_match_expr_arm_terminator()
        .expect_err("non-terminator token should fail");
    assert!(error.message.contains("expected Newline"));

    let mut parser = Parser::new(vec![
        Token {
            kind: TokenKind::KwMatch,
            span,
        },
        Token {
            kind: TokenKind::Identifier("value".to_string()),
            span,
        },
        Token {
            kind: TokenKind::Colon,
            span,
        },
        Token {
            kind: TokenKind::Newline,
            span,
        },
        Token {
            kind: TokenKind::Indent,
            span,
        },
        Token {
            kind: TokenKind::Eof,
            span,
        },
    ]);
    let error = parser
        .parse_expr()
        .expect_err("unterminated match expression should report its missing end");
    assert!(error.message.contains("expected end of match expression"));
}

#[test]
fn capability_prefixes_parse_as_bare_mut_and_own() {
    // ADR-0022: bare means shared everywhere, `mut` is mutable access, and
    // `own` is ownership transfer. `borrow` no longer appears in any position.
    let params = parse_item_from(
        "def f(shared: str, mutable: mut str, owned: own str) -> int32:\n    return 0\n",
    )
    .expect("the three parameter capabilities should parse");
    let Item::Function(function) = params else {
        panic!("expected a function item");
    };
    let modes: Vec<_> = function.params.iter().map(|param| param.mode).collect();
    assert_eq!(
        modes,
        vec![ParamMode::Default, ParamMode::BorrowMut, ParamMode::Own]
    );

    for (receiver_source, expected) in [
        ("self", ReceiverKind::Borrow),
        ("mut self", ReceiverKind::BorrowMut),
        ("own self", ReceiverKind::Value),
    ] {
        let source =
            format!("class C:\n    value: int32\n    def read({receiver_source}) -> int32:\n        return 0\n");
        let Item::Class(class) = parse_item_from(&source).expect(&source) else {
            panic!("expected a class item");
        };
        assert_eq!(class.methods[0].receiver, Some(expected), "{source}");
    }

    for (source, expected) in [
        (
            "match value:\n    case _:\n        pass\n",
            ReceiverKind::Borrow,
        ),
        (
            "match mut value:\n    case _:\n        pass\n",
            ReceiverKind::BorrowMut,
        ),
        (
            "match own value:\n    case _:\n        pass\n",
            ReceiverKind::Value,
        ),
    ] {
        let Stmt::Match(match_stmt) = parse_stmt_from(source).expect(source) else {
            panic!("expected a match statement");
        };
        assert_eq!(match_stmt.capability, expected, "{source}");
    }

    for (source, expected) in [
        ("for item in values:\n    pass\n", None),
        (
            "for item in mut values:\n    pass\n",
            Some(ReceiverKind::BorrowMut),
        ),
        (
            "for item in own values:\n    pass\n",
            Some(ReceiverKind::Value),
        ),
    ] {
        let Stmt::For(for_stmt) = parse_stmt_from(source).expect(source) else {
            panic!("expected a for statement");
        };
        assert_eq!(for_stmt.borrow_mode, expected, "{source}");
    }
}

#[test]
fn misplaced_capability_prefixes_name_the_valid_positions() {
    let type_position_message = |capability: &str| {
        format!(
            "`{capability}` is not valid in a type position; capability modifiers belong only on parameters and receivers or on supported `for` and `match` selectors (`mut` also declares mutable local bindings)"
        )
    };
    let expression_position_message = |capability: &str| {
        format!(
            "`{capability}` cannot prefix a call argument or other expression; pass the value directly because the callee parameter declares shared, mutable, or owned access. Capability modifiers belong only on parameters and receivers or on supported `for` and `match` selectors (`mut` also declares mutable local bindings)"
        )
    };

    for capability in ["mut", "own"] {
        for source in [
            format!("class C:\n    value: {capability} str\n"),
            format!("enum Maybe:\n    Some({capability} str)\n"),
            format!("def pick(value: str) -> {capability} str:\n    return value\n"),
            format!(
                "def convert(value: int32) -> int32:\n    return value as {capability} int32\n"
            ),
        ] {
            let error = parse_item_from(&source).expect_err(&source);
            assert_eq!(error.code, "AU1101", "{source}");
            assert_eq!(error.message, type_position_message(capability), "{source}");
        }

        let source = format!(
            "def use(value: str):\n    pass\n\ndef main():\n    value = \"aura\"\n    use({capability} value)\n"
        );
        let error = parse(&source).expect_err(&source);
        assert_eq!(error.code, "AU1101", "{source}");
        assert_eq!(
            error.message,
            expression_position_message(capability),
            "{source}"
        );
    }

    // Existing capability-bearing positions remain unambiguous.
    parse_item_from(
        "def use(shared: str, changed: mut str, consumed: own str):\n    mut local = shared\n",
    )
    .expect("parameter capabilities and mutable local bindings remain valid");
    parse_stmt_from("for item in mut values:\n    pass\n")
        .expect("mutable loop selectors remain valid");
    parse_stmt_from("match own value:\n    case _:\n        pass\n")
        .expect("owned match selectors remain valid");
}

#[test]
fn declaration_parser_reports_the_exact_stage_that_rejected_incomplete_syntax() {
    // Each row is a source-level recovery contract.  These are deliberately
    // distinct parse stages: editors use the diagnostic span and message to
    // decide which token the user should repair next.
    let cases = [
        ("import \n", "expected identifier"),
        ("import app.\n", "expected identifier"),
        ("import app extra\n", "expected Newline"),
        ("from app import \n", "expected identifier"),
        ("from app import one,,\n", "expected identifier"),
        ("from app import one two\n", "expected Newline"),
        ("extern \"C\" opaque nope Handle\n", "expected KwClass"),
        ("extern \"C\" opaque class \n", "expected identifier"),
        (
            "extern \"C\" opaque class Handle extra\n",
            "expected Newline",
        ),
        ("extern \"C\" class Handle\n", "expected Colon"),
        ("extern \"C\" def \n", "expected identifier"),
        ("extern \"C\" def read -> int32\n", "expected LParen"),
        (
            "extern \"C\" def read(value: int32 extra) -> int32\n",
            "expected RParen",
        ),
        ("extern \"C\" def read() -> \n", "expected identifier"),
        (
            "extern \"C\" def read() -> int32 extra\n",
            "expected Newline",
        ),
        ("class \n", "expected identifier"),
        ("class Box\n", "expected Colon"),
        ("class Box:\n", "expected Indent"),
        ("class Box:\n    value int32\n", "expected Colon"),
        ("class Box:\n    value: \n", "expected identifier"),
        (
            "class Box:\n    value: int32 =\n",
            "unexpected token in expression",
        ),
        ("enum \n", "expected identifier"),
        ("enum Result\n", "expected Colon"),
        ("enum Result:\n", "expected Indent"),
        ("enum Result:\n    Ok(int32 extra)\n", "expected RParen"),
        ("trait \n", "expected identifier"),
        ("trait Display\n", "expected Colon"),
        ("trait Display: Show\n", "expected Colon"),
        ("trait Display:\n", "expected Indent"),
        ("impl \n", "expected identifier"),
        ("impl Display Point:\n    pass\n", "expected KwFor"),
        ("impl Display for \n", "expected identifier"),
        ("impl Display for Point extra\n", "expected Newline"),
        (
            "impl Display[int32 Extra] for Point:\n    pass\n",
            "expected RBracket",
        ),
        ("impl Display for Point:\n", "expected Indent"),
        (
            "impl Display for Point:\n    value: int32\n",
            "expected KwDef",
        ),
        ("def \n", "expected identifier"),
        ("def render\n", "expected LParen"),
        (
            "def render(value: int32 extra):\n    pass\n",
            "expected RParen",
        ),
        ("def render()\n", "expected Colon"),
        ("def render():\n", "expected Indent"),
    ];

    for (source, expected_message_fragment) in cases {
        let diagnostic = parse(source).expect_err(source);
        assert_eq!(diagnostic.code, "AU1101", "{source}");
        assert!(
            diagnostic.message.contains(expected_message_fragment),
            "source `{source}` produced `{}` instead of a diagnostic containing `{expected_message_fragment}`",
            diagnostic.message
        );
        assert!(
            diagnostic.span.is_some(),
            "parser diagnostics must identify the token to repair: {source}"
        );
    }
}

// Batch 1 coverage: lookahead helpers on hand-built token streams and
// annotation spellings the lexer alone cannot reach.
fn token(kind: crate::lexer::TokenKind) -> crate::lexer::Token {
    crate::lexer::Token {
        kind,
        span: Span::new(1, 1),
    }
}

fn parser_over(kinds: Vec<crate::lexer::TokenKind>) -> Parser {
    Parser::new(kinds.into_iter().map(token).collect())
}

fn ident(name: &str) -> crate::lexer::TokenKind {
    crate::lexer::TokenKind::Identifier(name.to_string())
}

#[test]
fn type_alias_lookahead_handles_nested_brackets_and_missing_closers() {
    let nested = Parser::new(lex("type Alias[dict[str, T]] = int64\n").expect("tokens"));
    assert!(nested.at_type_alias_start());
    let truncated = parser_over(vec![
        ident("type"),
        ident("Alias"),
        TokenKind::LBracket,
        ident("T"),
        TokenKind::Eof,
    ]);
    assert!(!truncated.at_type_alias_start());
}

#[test]
fn view_return_lookahead_requires_a_following_type_token() {
    let module = parse("def f() -> view:\n    pass\n").expect("bare `view` parses as a named type");
    let Item::Function(function) = &module.items[0] else {
        panic!("expected a function item");
    };
    assert_eq!(
        function.return_type.named_parts().map(|(name, _)| name),
        Some("view")
    );

    let Stmt::Assign(assign) =
        parse_stmt_from("f: def() -> view = g\n").expect("function annotation parses")
    else {
        panic!("expected an assignment");
    };
    let annotation = assign.annotation.expect("annotated assignment");
    let (_, return_type) = annotation
        .function_parts()
        .expect("function annotation stays structural");
    assert_eq!(
        return_type.named_parts().map(|(name, _)| name),
        Some("view")
    );

    let error = parse_stmt_from("f: def(a: int64) -> view int64 = g\n")
        .expect_err("view returns need a `from` origin");
    assert!(
        error.message.contains("requires `from`"),
        "unexpected message {:?}",
        error.message
    );
}

#[test]
fn type_token_lookaheads_stop_at_malformed_annotations() {
    use crate::lexer::TokenKind::{
        Colon, Comma, Eof, Equal, IntLiteral, KwDef, LBracket, LParen, RBrace, RBracket, RParen,
    };

    assert!(parse_stmt_from("x: int64 | = 5\n").is_err());
    assert!(parse_stmt_from("x: def = 1\n").is_err());
    assert_eq!(
        parser_over(vec![KwDef, LParen, Equal, RParen, Eof]).skip_type_atom_tokens(0),
        2
    );
    assert_eq!(
        parser_over(vec![KwDef, LParen, ident("a"), Colon, Equal, Eof]).skip_type_atom_tokens(0),
        3
    );
    assert_eq!(
        parser_over(vec![
            KwDef,
            LParen,
            ident("a"),
            Colon,
            ident("int64"),
            Equal,
            IntLiteral(1),
            Eof,
        ])
        .skip_type_atom_tokens(0),
        7
    );
    assert_eq!(
        parser_over(vec![KwDef, LParen, ident("a"), ident("b"), Eof]).skip_type_atom_tokens(0),
        3
    );
    assert_eq!(
        parser_over(vec![KwDef, LParen, RParen, Equal, Eof]).skip_type_atom_tokens(0),
        3
    );
    assert_eq!(
        parser_over(vec![LParen, ident("int64"), Comma, Eof]).skip_type_atom_tokens(0),
        3
    );
    assert_eq!(
        parser_over(vec![ident("list"), LBracket, ident("int64")]).skip_type_atom_tokens(0),
        3
    );
    assert_eq!(
        parser_over(vec![LBracket, ident("x")]).skip_bracketed_tokens(0),
        None
    );
    assert!(!parser_over(vec![ident("x")]).at_type_pattern());
    assert!(!parser_over(vec![ident("x"), LBracket, ident("i")]).is_assignment_stmt());
    for closer in [RParen, RBracket, RBrace] {
        assert!(!parser_over(vec![closer, Eof]).is_destructure_assignment_stmt());
    }
}

#[test]
fn index_assignment_targets_accept_multi_element_tuples() {
    let Stmt::Assign(assign) =
        parse_stmt_from("grid[1, 2, 3] = 4\n").expect("tuple index targets parse")
    else {
        panic!("expected an assignment");
    };
    let AssignTarget::Index { index, .. } = &assign.target else {
        panic!("expected an index target");
    };
    assert!(matches!(&index.kind, ExprKind::Tuple(elements) if elements.len() == 3));
}

#[test]
fn fstring_format_specs_fall_back_to_earlier_top_level_colons() {
    let expr = parse_expression("f\"{a:b:c}\"").expect("format spec fallback parses");
    let ExprKind::FString(parts) = &expr.kind else {
        panic!("expected an f-string");
    };
    assert!(
        matches!(&parts[0], FormatPart::Formatted { spec, .. } if spec == "b:c"),
        "unexpected parts {parts:?}"
    );
    assert_eq!(top_level_format_colons("'a\\'b':5"), vec![6]);
}

#[test]
fn type_ref_span_offsets_cover_callables_and_view_returns() {
    let span = Span::new(1, 1);
    let signature = TypeRef::function_with_view_return(
        vec![crate::ast::FunctionTypeParam::new(
            crate::ast::ParamMode::Default,
            TypeRef::named("int64", Vec::new(), false, span),
            span,
        )],
        TypeRef::named("int64", Vec::new(), false, span),
        Some(crate::ast::ViewReturn {
            mutable: false,
            origin: "a".to_string(),
            span,
        }),
        span,
    );
    let mut callable = TypeRef::callable(false, crate::ast::ReceiverKind::Borrow, signature, span);
    offset_type_ref_span(&mut callable, 4, 2);
    assert_eq!((callable.span.line, callable.span.column), (4, 3));
    let crate::ast::TypeRefKind::Callable { signature, .. } = &callable.kind else {
        panic!("expected a callable type ref");
    };
    assert_eq!((signature.span.line, signature.span.column), (4, 3));
    let crate::ast::TypeRefKind::Function { view_return, .. } = &signature.kind else {
        panic!("expected a function signature");
    };
    let view_return = view_return
        .as_ref()
        .expect("view return survives offsetting");
    assert_eq!((view_return.span.line, view_return.span.column), (4, 3));
}

fn doc_text(doc: &Option<DocString>) -> Option<&str> {
    doc.as_ref().map(|doc| doc.text.as_str())
}

#[test]
fn docstrings_attach_to_every_first_slot_and_produce_no_statement() {
    let module = parse(concat!(
        "# leading comment\n",
        "\n",
        "\"\"\"Module docs.\"\"\"\n",
        "import math\n",
        "public class Point:\n",
        "    # comment before the class docstring\n",
        "    '''Class docs.'''\n",
        "    x: int64\n",
        "    \"\"\"Field x.\"\"\"\n",
        "    y: int64 = (\n",
        "        1\n",
        "    )\n",
        "    \"\"\"Field y after a multi-line default.\"\"\"\n",
        "    z: int64\n",
        "    def norm(self) -> int64:\n",
        "        \"\"\"Method docs.\"\"\"\n",
        "        return self.x\n",
        "enum Color:\n",
        "    \"\"\"Enum docs.\"\"\"\n",
        "    Red\n",
        "trait Shape:\n",
        "    \"\"\"Trait docs.\"\"\"\n",
        "    def area(self) -> int64:\n",
        "        \"\"\"Signature-only method docs.\"\"\"\n",
        "    def twice(self) -> int64:\n",
        "        \"\"\"Default method docs.\"\"\"\n",
        "        return self.area() * 2\n",
        "impl Shape for Point:\n",
        "    def area(self) -> int64:\n",
        "        \"\"\"Implementation docs.\"\"\"\n",
        "        return 0\n",
        "def only_docs():\n",
        "    \"\"\"Only docs.\"\"\"\n",
    ))
    .expect("documented declarations should parse");
    assert_eq!(doc_text(&module.doc), Some("Module docs."));
    assert_eq!(module.imports.len(), 1);
    let Item::Class(class_decl) = &module.items[0] else {
        panic!("expected a class");
    };
    assert_eq!(doc_text(&class_decl.doc), Some("Class docs."));
    assert_eq!(doc_text(&class_decl.fields[0].doc), Some("Field x."));
    assert_eq!(
        doc_text(&class_decl.fields[1].doc),
        Some("Field y after a multi-line default.")
    );
    assert_eq!(class_decl.fields[2].doc, None);
    assert_eq!(doc_text(&class_decl.methods[0].doc), Some("Method docs."));
    assert_eq!(class_decl.methods[0].body.len(), 1);
    assert!(matches!(class_decl.methods[0].body[0], Stmt::Return(_)));
    let Item::Enum(enum_decl) = &module.items[1] else {
        panic!("expected an enum");
    };
    assert_eq!(doc_text(&enum_decl.doc), Some("Enum docs."));
    let Item::Trait(trait_decl) = &module.items[2] else {
        panic!("expected a trait");
    };
    assert_eq!(doc_text(&trait_decl.doc), Some("Trait docs."));
    assert_eq!(
        doc_text(&trait_decl.methods[0].doc),
        Some("Signature-only method docs.")
    );
    assert!(trait_decl.methods[0].body.is_empty());
    assert_eq!(
        doc_text(&trait_decl.methods[1].doc),
        Some("Default method docs.")
    );
    assert_eq!(trait_decl.methods[1].body.len(), 1);
    let Item::Impl(impl_decl) = &module.items[3] else {
        panic!("expected an impl");
    };
    assert_eq!(
        doc_text(&impl_decl.methods[0].doc),
        Some("Implementation docs.")
    );
    let Item::Function(function_decl) = &module.items[4] else {
        panic!("expected a function");
    };
    assert_eq!(doc_text(&function_decl.doc), Some("Only docs."));
    assert!(matches!(function_decl.body.as_slice(), [Stmt::Pass(_)]));
}

#[test]
fn only_a_complete_plain_triple_string_in_a_first_slot_is_documentation() {
    let module = parse(concat!(
        "import math\n",
        "\"\"\"After an import, this is a statement.\"\"\"\n",
        "def raw() -> int64:\n",
        "    r\"\"\"\n",
        "    return 1\n",
        "def single() -> int64:\n",
        "    \"single quoted\"\n",
        "    return 1\n",
        "def fstring() -> int64:\n",
        "    f\"text {1}\"\n",
        "    return 1\n",
        "def concatenated() -> str:\n",
        "    return \"\"\"a\"\"\" + \"b\"\n",
        "def expression():\n",
        "    \"\"\"a\"\"\".upper()\n",
        "def later() -> int64:\n",
        "    value = 1\n",
        "    \"\"\"Later string.\"\"\"\n",
        "    return value\n",
    ));
    // `r"""` is a lexical error, which keeps raw strings out of first slots.
    assert!(module.is_err());

    let module = parse(concat!(
        "import math\n",
        "\"\"\"After an import, this is a statement.\"\"\"\n",
        "def single() -> int64:\n",
        "    \"single quoted\"\n",
        "    return 1\n",
        "def fstring() -> int64:\n",
        "    f\"text {1}\"\n",
        "    return 1\n",
        "def concatenated() -> str:\n",
        "    return \"\"\"a\"\"\" + \"b\"\n",
        "def expression():\n",
        "    \"\"\"a\"\"\".upper()\n",
        "def later() -> int64:\n",
        "    value = 1\n",
        "    \"\"\"Later string.\"\"\"\n",
        "    return value\n",
    ))
    .expect("ordinary strings should parse as statements");
    assert_eq!(module.doc, None);
    assert_eq!(module.top_level_stmts.len(), 1);
    for item in &module.items {
        let Item::Function(function_decl) = item else {
            panic!("expected functions");
        };
        assert_eq!(function_decl.doc, None, "{}", function_decl.name);
    }
    let Item::Function(later) = &module.items[4] else {
        panic!("expected a function");
    };
    assert_eq!(later.body.len(), 3);
    assert!(
        matches!(&later.body[1], Stmt::Expr(ExprStmt { expr, .. }) if matches!(&expr.kind, ExprKind::String(text) if text == "Later string."))
    );
}

#[test]
fn misplaced_docstrings_in_declaration_bodies_are_au2042() {
    for (source, fragment) in [
        (
            "class Point:\n    x: int64\n\n    \"\"\"Not adjacent.\"\"\"\n",
            "class body",
        ),
        (
            "class Point:\n    \"\"\"Docs.\"\"\"\n    \"\"\"Second.\"\"\"\n",
            "class body",
        ),
        (
            "enum Color:\n    Red\n    \"\"\"Variant.\"\"\"\n",
            "enum body",
        ),
        (
            "trait Shape:\n    def area(self) -> int64\n    \"\"\"Late.\"\"\"\n",
            "trait body",
        ),
        (
            "impl Shape for Point:\n    \"\"\"Impl.\"\"\"\n    pass\n",
            "implementation block",
        ),
    ] {
        let error = parse(source).expect_err("misplaced docstring should be rejected");
        assert_eq!(error.code, "AU2042", "{source}");
        assert!(error.message.contains(fragment), "{}", error.message);
    }

    let error = parse("enum Empty:\n    \"\"\"Only docs.\"\"\"\n")
        .expect_err("a docstring is not an enum variant");
    assert!(
        error.message.contains("at least one variant"),
        "{}",
        error.message
    );
    let module = parse(
        "class Marker:\n    \"\"\"Only docs.\"\"\"\ntrait Tag:\n    \"\"\"Only docs.\"\"\"\n",
    )
    .expect("docstring-only class and trait bodies are empty bodies");
    assert_eq!(module.items.len(), 2);
}

#[test]
fn docstring_size_limits_count_utf8_bytes_after_escapes() {
    let limit = MAX_DOCSTRING_BYTES;
    let at_limit = format!("def f():\n    \"\"\"{}\"\"\"\n", "a".repeat(limit));
    parse(&at_limit).expect("a docstring of exactly the limit is accepted");

    let over = format!("def f():\n    \"\"\"{}\"\"\"\n", "a".repeat(limit + 1));
    let error = parse(&over).expect_err("one byte over the limit is rejected");
    assert_eq!(error.code, "AU2042");
    assert_eq!(error.span, Some(Span::new(2, 5)));
    assert!(error.message.contains(&format!("{} bytes", limit + 1)));
    assert!(error.message.contains(&format!("limit is {limit} bytes")));

    // `é` is two bytes, so one fewer `a` plus the scalar crosses the limit.
    let multibyte = format!("def f():\n    \"\"\"{}é\"\"\"\n", "a".repeat(limit - 1));
    assert_eq!(
        parse(&multibyte).expect_err("multibyte overflow").code,
        "AU2042"
    );
    // An escape counts its decoded bytes, not its spelling.
    let escaped = format!("def f():\n    \"\"\"{}\\n\"\"\"\n", "a".repeat(limit - 1));
    parse(&escaped).expect("a decoded newline counts as one byte");
}

#[test]
fn module_documentation_limit_counts_public_documentation_only() {
    let chunk = MAX_DOCSTRING_BYTES;
    let count = MAX_MODULE_DOCUMENTATION_BYTES / chunk;
    let function = |index: usize, public: bool, size: usize| {
        format!(
            "{}def f{index}():\n    \"\"\"{}\"\"\"\n",
            if public { "public " } else { "" },
            "a".repeat(size)
        )
    };
    let exact = (0..count)
        .map(|index| function(index, true, chunk))
        .collect::<String>();
    parse(&exact).expect("exactly the module limit is accepted");

    let private_extra = format!("{exact}{}", function(count, false, chunk));
    parse(&private_extra).expect("private documentation is not counted");

    let over = format!("{exact}{}", function(count, true, 1));
    let error = parse(&over).expect_err("one public byte over the module limit");
    assert_eq!(error.code, "AU2042");
    assert_eq!(error.span, Some(Span::new(count * 2 + 2, 5)));
    assert!(error.message.contains(&format!(
        "{} bytes; the limit is {MAX_MODULE_DOCUMENTATION_BYTES} bytes",
        MAX_MODULE_DOCUMENTATION_BYTES + 1
    )));

    let members = concat!(
        "\"\"\"m\"\"\"\n",
        "public class C:\n",
        "    \"\"\"c\"\"\"\n",
        "    public x: int64\n",
        "    \"\"\"x\"\"\"\n",
        "    y: int64\n",
        "    \"\"\"private field\"\"\"\n",
        "    public def m(self):\n",
        "        \"\"\"pm\"\"\"\n",
        "    def p(self):\n",
        "        \"\"\"private method\"\"\"\n",
        "class Hidden:\n",
        "    \"\"\"hidden\"\"\"\n",
        "public enum E:\n",
        "    \"\"\"e\"\"\"\n",
        "    A\n",
        "enum PrivateEnum:\n",
        "    \"\"\"private enum\"\"\"\n",
        "    A\n",
        "public trait T:\n",
        "    \"\"\"t\"\"\"\n",
        "    def tm(self):\n",
        "        \"\"\"tm\"\"\"\n",
        "trait PrivateTrait:\n",
        "    \"\"\"private trait\"\"\"\n",
        "impl T for C:\n",
        "    def tm(self):\n",
        "        \"\"\"im\"\"\"\n",
        "type Alias = int64\n",
    );
    let module = parse(members).expect("members parse");
    let texts = public_docstrings(&module)
        .into_iter()
        .map(|doc| doc.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(texts, ["m", "c", "x", "pm", "e", "t", "tm", "im"]);
}

#[test]
fn structural_patterns_parse_rest_sequence_and_class_forms() {
    let tuple = parse_pattern_from("(first, *rest)").expect("tuple rest pattern should parse");
    let Pattern::Tuple(tuple) = tuple else {
        panic!("expected a tuple pattern");
    };
    assert!(matches!(
        &tuple.elements[1],
        Pattern::Rest(RestPattern { name: Some(name), .. }) if name == "rest"
    ));

    let sequence = parse_pattern_from("[head, *_, last,]").expect("sequence pattern should parse");
    let Pattern::Sequence(sequence) = sequence else {
        panic!("expected a sequence pattern");
    };
    assert_eq!(sequence.elements.len(), 3);
    assert!(matches!(
        &sequence.elements[1],
        Pattern::Rest(RestPattern { name: None, .. })
    ));
    assert!(matches!(
        parse_pattern_from("[]").expect("empty sequence pattern should parse"),
        Pattern::Sequence(SequencePattern { elements, .. }) if elements.is_empty()
    ));

    let class = parse_pattern_from("geometry.Point(x=0, y=[_, *_])")
        .expect("keyword class pattern should parse");
    let Pattern::Class(class) = class else {
        panic!("expected a class pattern");
    };
    assert_eq!(class.class_name, "geometry.Point");
    assert_eq!(
        class
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        vec!["x", "y"]
    );
    assert!(matches!(class.fields[1].pattern, Pattern::Sequence(_)));

    let positional = parse_pattern_from("Point(x=0, 1)").expect_err("positional field");
    assert_eq!(positional.code, "AU2040");

    let target = parse_stmt_from("first, *rest = values\n").expect("rest target should parse");
    let Stmt::Destructure(destructure) = target else {
        panic!("expected a destructuring statement, got {target:?}");
    };
    let BindingTarget::Tuple { elements, .. } = &destructure.target else {
        panic!("expected a tuple target");
    };
    assert!(matches!(&elements[1], BindingTarget::Rest { name, .. } if name == "rest"));
    assert!(elements[1].is_rest());

    let twice = parse_stmt_from("*a, *b = values\n").expect_err("two rest targets");
    assert_eq!(twice.code, "AU2041");
}

#[test]
fn rest_element_ranges_split_fixed_positions_around_the_rest() {
    assert_eq!(
        crate::ast::rest_element_ranges(&[false, true, false], 5),
        Some(vec![0..1, 1..4, 4..5])
    );
    assert_eq!(
        crate::ast::rest_element_ranges(&[false, false], 2),
        Some(vec![0..1, 1..2])
    );
    assert_eq!(crate::ast::rest_element_ranges(&[false, false], 3), None);
    assert_eq!(
        crate::ast::rest_element_ranges(&[false, true, false], 1),
        None
    );
}

#[test]
fn batch4_trailing_commas_parse_like_the_list_without_them() {
    let pairs = [
        (
            "from app.tools import (\n    one,\n    two as second,\n)\n",
            "from app.tools import one, two as second\n",
        ),
        ("from app import (one)\n", "from app import one\n"),
        (
            "enum Shape:\n    Pair(int64, int64,)\n    Named(width: int64,)\n",
            "enum Shape:\n    Pair(int64, int64)\n    Named(width: int64)\n",
        ),
        (
            "class Box[T, U,]:\n    value: T\n",
            "class Box[T, U]:\n    value: T\n",
        ),
        (
            "impl[T: Show,] Render[T,] for Box[T,]:\n    pass\n",
            "impl[T: Show] Render[T] for Box[T]:\n    pass\n",
        ),
        (
            "class Calc:\n    def add(self, left: int64, *, right: int64 = 1,) -> int64:\n        return left\n",
            "class Calc:\n    def add(self, left: int64, *, right: int64 = 1) -> int64:\n        return left\n",
        ),
        (
            "class Calc:\n    def touch(mut self,):\n        pass\n",
            "class Calc:\n    def touch(mut self):\n        pass\n",
        ),
        (
            "class Calc:\n    def take(own self,):\n        pass\n",
            "class Calc:\n    def take(own self):\n        pass\n",
        ),
        ("class Calc:\n    def read(self,):\n        pass\n", "class Calc:\n    def read(self):\n        pass\n"),
        (
            "def apply(callback: def(value: int64, *, scale: int64 = ...,) -> int64):\n    pass\n",
            "def apply(callback: def(value: int64, *, scale: int64 = ...) -> int64):\n    pass\n",
        ),
        (
            "def main():\n    total = add(1, scale=2,)\n",
            "def main():\n    total = add(1, scale=2)\n",
        ),
        (
            "def main():\n    values = [1, 2,]\n    unique = {1, 2,}\n    ages = {\"a\": 1,}\n",
            "def main():\n    values = [1, 2]\n    unique = {1, 2}\n    ages = {\"a\": 1}\n",
        ),
        (
            "def main():\n    pair = (1, 2,)\n    (left, right,) = pair\n",
            "def main():\n    pair = (1, 2)\n    (left, right) = pair\n",
        ),
        (
            "def main():\n    for (left, right,) in pairs:\n        pass\n",
            "def main():\n    for (left, right) in pairs:\n        pass\n",
        ),
        (
            "def main():\n    match pair:\n        case (left, Shape.Pair(x, y,),):\n            pass\n",
            "def main():\n    match pair:\n        case (left, Shape.Pair(x, y)):\n            pass\n",
        ),
        (
            "def main():\n    box = Box[int64, str,](value=1)\n    item = grid[0, 1,]\n    grid[0, 1,] = item\n",
            "def main():\n    box = Box[int64, str](value=1)\n    item = grid[0, 1]\n    grid[0, 1] = item\n",
        ),
        (
            "def main():\n    value: dict[str, (int64, str,),] = {}\n",
            "def main():\n    value: dict[str, (int64, str)] = {}\n",
        ),
        (
            "def main():\n    count = lambda [own values, mut total,]: total\n",
            "def main():\n    count = lambda [own values, mut total]: total\n",
        ),
        (
            "def main():\n    values = [\n        1,\n        2,\n    ]\n",
            "def main():\n    values = [1, 2]\n",
        ),
    ];
    for (with_comma, without_comma) in pairs {
        let with_comma_module =
            parse(with_comma).unwrap_or_else(|error| panic!("{with_comma:?}: {error}"));
        let without_comma_module =
            parse(without_comma).unwrap_or_else(|error| panic!("{without_comma:?}: {error}"));
        assert_eq!(
            shape_of(&with_comma_module),
            shape_of(&without_comma_module),
            "{with_comma:?} should parse like {without_comma:?}"
        );
    }
}

#[test]
fn batch4_trailing_commas_keep_grouping_and_singleton_tuples_distinct() {
    assert!(matches!(
        parse_expression("(1)").expect("grouping").kind,
        ExprKind::Group(_)
    ));
    assert!(matches!(
        parse_expression("(1,)").expect("singleton tuple").kind,
        ExprKind::Tuple(ref elements) if elements.len() == 1
    ));
    assert!(matches!(
        parse_expression("(1, 2,)").expect("pair").kind,
        ExprKind::Tuple(ref elements) if elements.len() == 2
    ));
}

#[test]
fn batch4_trailing_commas_reject_empty_slots_and_open_lists() {
    for (source, expected) in [
        ("def main():\n    f(,)\n", "unexpected token in expression: Comma"),
        ("def main():\n    values = [,]\n", "unexpected token in expression: Comma"),
        ("def main():\n    values = [1,,]\n", "unexpected token in expression: Comma"),
        ("def main():\n    f(1,,)\n", "unexpected token in expression: Comma"),
        ("def main():\n    item = grid[0,]\n", "unexpected token in expression: RBracket"),
        (
            "from app import one,\n",
            "an unparenthesized import list cannot end with a comma; wrap the names in parentheses",
        ),
        ("from app import ()\n", "expected identifier"),
        ("from app import (,)\n", "expected identifier"),
        ("import (app)\n", "expected identifier"),
        (
            "def main():\n    left, right, = pair\n",
            "an unparenthesized destructuring target cannot end with a comma; wrap the targets in parentheses",
        ),
        (
            "def main():\n    for left, right, in pairs:\n        pass\n",
            "an unparenthesized destructuring target cannot end with a comma; wrap the targets in parentheses",
        ),
        ("def add(left: int64,,):\n    pass\n", "expected identifier"),
    ] {
        let error = parse(source).expect_err(source);
        assert_eq!(error.code, "AU1101", "{source}");
        assert!(
            error.message.contains(expected),
            "{source:?} produced {:?}, expected {expected:?}",
            error.message
        );
    }
}

#[test]
fn batch4_structural_patterns_accept_one_trailing_comma() {
    for (with_comma, without) in [
        ("[a, *rest,]", "[a, *rest]"),
        ("[only,]", "[only]"),
        ("(a, *_,)", "(a, *_)"),
        ("Point(x=1, y=_,)", "Point(x=1, y=_)"),
        ("geometry.Point(x=[a, *_,],)", "geometry.Point(x=[a, *_])"),
    ] {
        let left = parse_pattern_from(with_comma).expect(with_comma);
        let right = parse_pattern_from(without).expect(without);
        assert_eq!(
            format!("{:?}", strip_spans(&left)),
            format!("{:?}", strip_spans(&right)),
            "{with_comma}"
        );
    }
    let target = parse_stmt_from("(head, *tail,) = values\n").expect("rest target trailing comma");
    let Stmt::Destructure(destructure) = target else {
        panic!("expected a destructuring statement");
    };
    assert!(matches!(
        destructure.target,
        BindingTarget::Tuple { ref elements, .. } if elements.len() == 2 && elements[1].is_rest()
    ));
    for source in ["[,]", "[a,,]", "Point(x=1,,)", "Point(,)", "(a, *_,,)"] {
        assert!(
            parse_pattern_from(source).is_err(),
            "{source} must be rejected"
        );
    }
}

fn strip_spans(pattern: &Pattern) -> String {
    let rendered = format!("{pattern:?}");
    let mut out = String::new();
    let mut rest = rendered.as_str();
    while let Some(start) = rest.find("Span {") {
        out.push_str(&rest[..start]);
        let end = rest[start..].find('}').expect("span closes") + start + 1;
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn triple_strings_outside_documentation_slots_are_ordinary_literals() {
    let error = parse("extern \"\"\"C\"\"\" def f() -> int32\n")
        .expect_err("a triple-quoted ABI string is not `\"C\"`");
    assert!(
        error.message.contains("supports only `extern \"C\"`"),
        "{}",
        error.message
    );

    let module = parse(concat!(
        "def kind(name: str) -> int64:\n",
        "    match name:\n",
        "        case \"\"\"aura\"\"\":\n",
        "            return 1\n",
        "        case _:\n",
        "            return 0\n",
    ))
    .expect("a triple-quoted string is a literal pattern");
    let Item::Function(function_decl) = &module.items[0] else {
        panic!("expected a function");
    };
    let Stmt::Match(match_stmt) = &function_decl.body[0] else {
        panic!("expected a match statement");
    };
    assert!(matches!(
        &match_stmt.arms[0].pattern,
        Pattern::Literal(LiteralPattern {
            kind: LiteralPatternKind::String(text),
            ..
        }) if text == "aura"
    ));
}

#[test]
fn an_impl_without_a_body_is_marked_derived() {
    let module = parse("impl json.Codec for Point\nimpl Show for Point:\n    pass\n")
        .expect("a bodyless impl should parse");
    let impls = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Impl(decl) => Some((decl.trait_name.as_str(), decl.derived, decl.methods.len())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(impls, vec![("json.Codec", true, 0), ("Show", false, 0)]);
}

#[test]
fn contract_clauses_parse_before_the_body_and_keep_their_text() {
    let module = crate::parser::parse(concat!(
        "def f(x: int64, xs: list[int64]) -> int64:\n",
        "    \"\"\"Doc.\"\"\"\n",
        "    requires x > 0\n",
        "    requires (x < 10 or\n",
        "        x == 20)\n",
        "    requires [x][0] == x\n",
        "    requires -x < 0\n",
        "    ensures result >= 0\n",
        "    requires(x)\n",
        "    requires[0]\n",
        "    requires-x\n",
        "    return x\n",
        "\n",
        "class C:\n",
        "    n: int64\n",
        "\n",
        "    def get(self) -> int64:\n",
        "        ensures result == self.n\n",
        "\n",
        "def empty(x: int64):\n",
        "    requires x > 0\n",
    ))
    .expect("contract clauses parse");
    let Item::Function(function) = &module.items[0] else {
        panic!("first item is a function");
    };
    let kinds = function
        .contracts
        .iter()
        .map(|clause| (clause.kind, clause.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec![
            (ContractKind::Requires, "x > 0"),
            (ContractKind::Requires, "(x < 10 or x == 20)"),
            (ContractKind::Requires, "[x][0] == x"),
            (ContractKind::Requires, "-x < 0"),
            (ContractKind::Ensures, "result >= 0"),
        ]
    );
    // `requires(x)`, `requires[0]`, and `requires-x` after the clauses are
    // body statements; the last is an ordinary subtraction.
    assert_eq!(function.body.len(), 4);
    let Item::Class(class) = &module.items[1] else {
        panic!("second item is a class");
    };
    assert_eq!(class.methods[0].contracts.len(), 1);
    assert_eq!(
        class.methods[0].body.len(),
        1,
        "a clause-only body gets a `pass`"
    );
    let Item::Function(empty) = &module.items[2] else {
        panic!("third item is a function");
    };
    assert_eq!(empty.body.len(), 1);
    assert_eq!(ContractKind::from_keyword("assert"), None);

    let misplaced =
        crate::parser::parse("def f(x: int64):\n    if x > 0:\n        ensures x > 1\n")
            .expect_err("a clause inside a block is misplaced");
    assert_eq!(misplaced.code, "AU2048");
    assert!(misplaced
        .message
        .contains("`ensures` clauses must come first"));
}

#[test]
fn loop_clauses_parse_at_the_top_of_loop_bodies() {
    let module = crate::parser::parse(concat!(
        "def f(n: int64):\n",
        "    mut k = n\n",
        "    while k > 0:\n",
        "        invariant k <= n\n",
        "        decreases k\n",
        "        k -= 1\n",
        "    for x in [1]:\n",
        "        invariant (x >\n",
        "            0)\n",
        "    while k < 0:\n",
        "        decreases(k)\n",
        "        k += 1\n",
    ))
    .expect("loop clauses parse");
    let Item::Function(function) = &module.items[0] else {
        panic!("first item is a function");
    };
    let Stmt::While(first) = &function.body[1] else {
        panic!("a while loop");
    };
    let clauses = first
        .contracts
        .iter()
        .map(|clause| (clause.kind, clause.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        clauses,
        vec![
            (ContractKind::Invariant, "k <= n"),
            (ContractKind::Decreases, "k"),
        ]
    );
    assert_eq!(first.body.len(), 1);
    let Stmt::For(for_stmt) = &function.body[2] else {
        panic!("a for loop");
    };
    assert_eq!(for_stmt.contracts[0].text, "(x > 0)");
    assert_eq!(for_stmt.body.len(), 1, "a clause-only body gets a `pass`");
    let serialized = serde_json::to_string(for_stmt).expect("for loops serialize");
    assert!(serialized.contains("\"contracts\""));
    // `decreases(k)` is a call statement, not a clause.
    let Stmt::While(second) = &function.body[3] else {
        panic!("a second while loop");
    };
    assert!(second.contracts.is_empty());
    assert_eq!(second.body.len(), 2);

    for (source, message) in [
        (
            "def f(k: int64):\n    while k > 0:\n        requires k > 0\n        pass\n",
            "`requires` clauses belong at the top of a function body",
        ),
        (
            "def f(k: int64):\n    pass\n    decreases k\n",
            "`decreases` clauses must come first in a function or loop body",
        ),
        (
            "def f(k: int64):\n    while k > 0:\n        pass\n        invariant k > 0\n",
            "`invariant` clauses must come first in a loop body, before any other statement",
        ),
    ] {
        let error = crate::parser::parse(source).expect_err(source);
        assert_eq!(error.code, "AU2048", "{source}");
        assert!(
            error.message.contains(message),
            "{source}: {}",
            error.message
        );
    }
}

#[test]
fn class_invariants_become_a_hidden_checking_method() {
    let module = crate::parser::parse(concat!(
        "public class C:\n",
        "    n: int64\n",
        "    invariant self.n >= 0\n",
        "    invariant: int64 = 0\n",
        "    invariant (self.n <\n",
        "        10)\n",
        "\n",
        "    def get(self) -> int64:\n",
        "        return self.n\n",
        "\n",
        "class Plain:\n",
        "    n: int64\n",
    ))
    .expect("class invariants parse");
    let Item::Class(class) = &module.items[0] else {
        panic!("first item is a class");
    };
    assert_eq!(class.fields.len(), 2, "`invariant: int64` stays a field");
    let check = class
        .methods
        .iter()
        .find(|method| method.name == crate::ast::CLASS_INVARIANT_METHOD)
        .expect("the hidden invariant method");
    assert!(check.public, "public with its class");
    assert_eq!(check.receiver, Some(ReceiverKind::Borrow));
    let texts = check
        .contracts
        .iter()
        .map(|clause| (clause.kind, clause.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        texts,
        vec![
            (ContractKind::Invariant, "self.n >= 0"),
            (ContractKind::Invariant, "(self.n < 10)"),
        ]
    );
    let Item::Class(plain) = &module.items[1] else {
        panic!("second item is a class");
    };
    assert!(plain.methods.is_empty());

    for (source, message) in [
        (
            "class C:\n    n: int64\n    ensures self.n > 0\n",
            "a class body states only `invariant` clauses; `ensures` belongs at the top of a method body",
        ),
        (
            "class C:\n    n: int64\n    decreases self.n\n",
            "`decreases` belongs at the top of a function or `while` loop body",
        ),
        (
            "class C:\n    n: int64\n\n    def __invariant__(self):\n        pass\n",
            "`__invariant__` is reserved",
        ),
    ] {
        let error = crate::parser::parse(source).expect_err(source);
        assert_eq!(error.code, "AU2048", "{source}");
        assert!(error.message.contains(message), "{source}: {}", error.message);
    }
}

#[test]
fn quantifiers_old_values_and_spec_functions_parse() {
    let module = crate::parser::parse(concat!(
        "public spec def sorted_pairs(xs: list[int64]) -> bool:\n",
        "    return forall((i, x) in enumerate(xs), exists(y in xs, y >= x) and i >= 0)\n",
        "\n",
        "def f(xs: mut list[int64], spec: int64) -> int64:\n",
        "    ensures len(xs) == len(old(xs)) and old(xs[0]) >= 0\n",
        "    ensures forall(x in xs, x > 0, extra=1) or forall(xs, true) or forall(x not in xs, true)\n",
        "    return spec\n",
    ))
    .expect("V1c forms parse");
    let Item::Function(spec_fn) = &module.items[0] else {
        panic!("a spec function");
    };
    assert!(spec_fn.spec && spec_fn.public);
    let Stmt::Return(ReturnStmt {
        value: Some(value), ..
    }) = &spec_fn.body[0]
    else {
        panic!("a return");
    };
    let ExprKind::Call { callee, args } = &value.kind else {
        panic!("`forall` became a call to `all`");
    };
    assert!(matches!(&callee.kind, ExprKind::Name(name) if name == "all"));
    let ExprKind::Comprehension { clauses, output } = &args[0].value.kind else {
        panic!("over a list comprehension");
    };
    assert!(matches!(
        &clauses[0].target,
        BindingTarget::Tuple { elements, .. } if elements.len() == 2
    ));
    let ComprehensionOutput::List(condition) = output else {
        panic!("a list comprehension");
    };
    let ExprKind::Binary { left, .. } = &condition.kind else {
        panic!("the condition keeps its shape");
    };
    assert!(
        matches!(&left.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(name) if name == "any"))
    );

    let Item::Function(function) = &module.items[1] else {
        panic!("a function");
    };
    assert!(!function.spec, "`spec` as a parameter name is ordinary");
    let olds = &function.contracts[0].olds;
    assert_eq!(olds.len(), 2);
    assert!(olds[0].name.starts_with("old value "));
    assert!(matches!(&olds[1].expr.kind, ExprKind::Index { .. }));
    assert_eq!(
        function.contracts[0].text,
        "len(xs) == len(old(xs)) and old(xs[0]) >= 0"
    );
    // Quantifiers of other shapes stay calls for the checker to reject.
    let rendered = format!("{:?}", function.contracts[1].condition);
    assert_eq!(rendered.matches("\"forall\"").count(), 3, "{rendered}");

    let module = crate::parser::parse(
        "class C:\n    n: int64\n\n    public spec def p(self) -> bool:\n        return forall(i in range(self.n), i >= 0)\n",
    )
    .expect("spec methods parse");
    let Item::Class(class) = &module.items[0] else {
        panic!("a class");
    };
    assert!(class.methods[0].spec && class.methods[0].public);
    let error =
        crate::parser::parse("class C:\n    n: int64\n\n    lemma def p(self):\n        pass\n")
            .expect_err("lemma methods are rejected");
    assert_eq!(error.code, "AU2048");
}

#[test]
fn trait_object_types_name_one_trait_after_dyn() {
    let Item::Function(function) = parse_item_from(
        "def run(tool: dyn Tool, readers: list[dyn io.Reader[int64]]) -> dyn Tool | None:\n    pass\n",
    )
    .expect("trait object types parse") else {
        panic!("expected a function");
    };
    let (tool, tool_args) = function.params[0]
        .ty
        .as_trait_object()
        .and_then(TypeRef::named_parts)
        .expect("`dyn Tool` is a trait object type");
    assert_eq!(tool, "Tool");
    assert!(tool_args.is_empty());
    let (list, elements) = function.params[1].ty.named_parts().expect("a list type");
    assert_eq!(list, "list");
    let (reader, reader_args) = elements[0]
        .as_trait_object()
        .and_then(TypeRef::named_parts)
        .expect("a qualified generic trait");
    assert_eq!(reader, "io.Reader");
    assert_eq!(reader_args.len(), 1);
    let TypeRefKind::Union(members) = &function.return_type.kind else {
        panic!("expected a union result");
    };
    assert!(members
        .iter()
        .any(|member| member.as_trait_object().is_some()));

    // An annotated binding starts with a type, and the type may start with
    // `dyn`.
    let Stmt::Assign(assign) =
        parse_stmt_from("first: dyn Tool = make()\n").expect("an annotated binding")
    else {
        panic!("expected a binding");
    };
    assert!(assign
        .annotation
        .as_ref()
        .is_some_and(|annotation| annotation.as_trait_object().is_some()));

    // Outside that position `dyn` is an ordinary name.
    assert!(parse_stmt_from("dyn = 3\n").is_ok());
    let plain = parse_item_from("def run(tool: dyn) -> None:\n    pass\n").expect("a plain name");
    let Item::Function(plain) = plain else {
        panic!("expected a function");
    };
    assert!(plain.params[0].ty.as_trait_object().is_none());
    assert_eq!(
        plain.params[0].ty.named_parts().map(|(name, _)| name),
        Some("dyn")
    );
}

#[test]
fn a_cast_names_a_trait_object_type_after_as() {
    fn bound_value(source: &str) -> Expr {
        match parse_stmt_from(source).expect("a binding") {
            Stmt::Assign(assign) => assign.value,
            other => panic!("expected a binding, found {other:?}"),
        }
    }

    let cast = bound_value("tool = Echo() as dyn Tool\n");
    let ExprKind::Cast { ty, .. } = &cast.kind else {
        panic!("expected a cast, found {cast:?}");
    };
    assert!(ty.as_trait_object().is_some());

    // The cast binds like a numeric cast, so a call on the converted value
    // parenthesizes it.
    let call = bound_value("count = (echo as dyn Tool).run()\n");
    assert!(matches!(call.kind, ExprKind::Call { .. }));

    let generic = bound_value("reader = source as dyn Reader[int64]\n");
    let ExprKind::Cast { ty, .. } = &generic.kind else {
        panic!("expected a cast, found {generic:?}");
    };
    let (_, args) = ty
        .as_trait_object()
        .and_then(|bound| bound.named_parts())
        .expect("a named trait");
    assert_eq!(args.len(), 1);

    // `with ... as dyn:` still binds a plain name called `dyn`.
    assert!(parse_stmt_from("with open_group() as dyn:\n    pass\n").is_ok());
}

#[test]
fn trait_object_types_reject_brackets_and_indirect() {
    let brackets = parse_item_from("def run(tool: dyn[Tool]) -> None:\n    pass\n")
        .expect_err("`dyn[Tool]` is not a type");
    assert!(
        brackets
            .message
            .contains("a trait object type is written `dyn Trait`, without brackets"),
        "{brackets:?}"
    );
    let indirect = parse_item_from("class Node:\n    next: indirect dyn Tool\n")
        .expect_err("a trait object is already behind a handle");
    assert!(
        indirect
            .message
            .contains("`indirect` is not valid on a trait object type"),
        "{indirect:?}"
    );
}

#[test]
fn extern_functions_take_a_symbol_clause_after_the_result() {
    let module = parse(concat!(
        "extern \"C\" def c_abs(x: int32) -> int32 symbol \"abs\"\n",
        "extern \"C\" def getpid() -> int32\n",
        "extern \"C\" def checked(x: int32) -> int32 symbol \"abs\":\n",
        "    requires x > -100\n",
        "def main():\n",
        "    symbol = 1\n",
        "    print(symbol)\n",
    ))
    .expect("a symbol clause should parse, and `symbol` stays an ordinary name");

    let externs: Vec<&ExternFunctionDecl> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ExternFunction(decl) => Some(decl),
            _ => None,
        })
        .collect();
    assert_eq!(externs.len(), 3);
    assert_eq!(externs[0].symbol.as_deref(), Some("abs"));
    assert_eq!(externs[0].link_name(), "abs");
    assert_eq!(externs[1].symbol, None);
    assert_eq!(externs[1].link_name(), "getpid");
    assert_eq!(externs[2].link_name(), "abs");

    let shape = shape_of(externs[1]);
    assert!(
        shape.get("symbol").is_none(),
        "a declaration without the clause serializes as before: {shape}"
    );
    assert_eq!(shape_of(externs[0])["symbol"], "abs");
}

#[test]
fn extern_functions_read_cstr_as_str_and_mark_where_it_was() {
    let module = parse(concat!(
        "extern \"C\" def open(path: cstr, mode: cstr | None, flags: int32) -> cstr\n",
        "extern \"C\" def find(name: str) -> None | cstr\n",
        "extern \"C\" def getpid() -> int32\n",
    ))
    .expect("cstr is a type an extern declaration can name");
    let externs: Vec<&ExternFunctionDecl> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ExternFunction(decl) => Some(decl),
            _ => None,
        })
        .collect();

    let named = |ty: &TypeRef| match &ty.kind {
        TypeRefKind::Named { name, .. } => name.clone(),
        TypeRefKind::Union(members) => members
            .iter()
            .map(|member| match &member.kind {
                TypeRefKind::Named { name, .. } => name.clone(),
                other => panic!("expected a named member, found {other:?}"),
            })
            .collect::<Vec<_>>()
            .join("|"),
        other => panic!("expected a named type, found {other:?}"),
    };
    let open = externs[0];
    assert_eq!(open.c_string_params, [true, true, false]);
    assert!(open.c_string_result);
    assert_eq!(named(&open.params[0].ty), "str");
    assert_eq!(named(&open.params[1].ty), "str|None");
    assert_eq!(named(&open.return_type), "str");
    assert!(open.c_string_param(1) && !open.c_string_param(2) && !open.c_string_param(3));

    let find = externs[1];
    assert_eq!(find.c_string_params, [false]);
    assert!(find.c_string_result);
    assert_eq!(named(&find.return_type), "None|str");

    let shape = shape_of(open);
    assert_eq!(
        shape["c_string_params"],
        serde_json::json!([true, true, false])
    );
    assert_eq!(shape["c_string_result"], true);
    let plain = shape_of(externs[2]);
    assert!(
        plain.get("c_string_params").is_none() && plain.get("c_string_result").is_none(),
        "a declaration without cstr serializes as before: {plain}"
    );
    assert!(shape_of(find).get("c_string_params").is_none());
}

#[test]
fn extern_functions_read_ptr_as_list_and_mark_where_it_was() {
    let module = parse(concat!(
        "extern \"C\" def dot(a: ptr[float64], out: mut ptr[float64], n: int64) -> float64\n",
        "extern \"C\" def sum(bytes: list[uint8]) -> uint64\n",
    ))
    .expect("ptr[T] is a type an extern parameter can name");
    let externs: Vec<&ExternFunctionDecl> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ExternFunction(decl) => Some(decl),
            _ => None,
        })
        .collect();
    let dot = externs[0];
    assert_eq!(dot.pointer_params, [true, true, false]);
    assert!(dot.pointer_param(1) && !dot.pointer_param(2) && !dot.pointer_param(3));
    for param in &dot.params[..2] {
        match &param.ty.kind {
            TypeRefKind::Named { name, args } => {
                assert_eq!(name, "list");
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected a named type, found {other:?}"),
        }
    }
    assert_eq!(dot.params[1].mode, ParamMode::BorrowMut);
    let shape = shape_of(dot);
    assert_eq!(
        shape["pointer_params"],
        serde_json::json!([true, true, false])
    );
    assert!(
        shape_of(externs[1]).get("pointer_params").is_none(),
        "a declaration without ptr serializes as before"
    );
}

#[test]
fn extern_symbol_clauses_reject_missing_and_malformed_names() {
    let missing = parse("extern \"C\" def f() -> int32 symbol abs\n")
        .expect_err("the symbol name must be a string");
    assert_eq!(
        missing.message,
        "expected the C symbol name as a string after `symbol`, such as `symbol \"sqlite3_close\"`"
    );

    for name in ["", "two words", "tab\\tbed", "caf\u{e9}"] {
        let source = format!("extern \"C\" def f() -> int32 symbol \"{name}\"\n");
        let error = parse(&source).expect_err("the symbol name must be printable ASCII");
        assert_eq!(
            error.message,
            "a C symbol name is one or more printable ASCII characters with no spaces",
            "{name:?}"
        );
    }
}

#[test]
fn public_copy_class_is_a_class_and_public_constants_still_parse() {
    let module = parse("public copy class Point:\n    x: int64\n\npublic copy = 3\n")
        .expect("a public copy class should parse");
    assert!(matches!(
        module.items.as_slice(),
        [Item::Class(class_decl)] if class_decl.public && class_decl.copy && class_decl.name == "Point"
    ));
    assert!(matches!(
        module.constants.as_slice(),
        [constant] if constant.public && constant.name == "copy"
    ));
}

#[test]
fn extern_c_classes_are_copy_classes_of_fields_only() {
    let module = parse(concat!(
        "extern \"C\" class Point:\n    x: float64\n    y: float64\n\n",
        "public extern \"C\" class Span:\n    \"\"\"A pair of points.\"\"\"\n    lo: Point\n    hi: Point\n\n",
        "class Plain:\n    x: int32\n",
    ))
    .expect("an extern C class is a class");
    let classes: Vec<&ClassDecl> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Class(decl) => Some(decl),
            _ => None,
        })
        .collect();
    assert!(classes[0].c_layout && classes[0].copy && !classes[0].public);
    assert!(classes[1].c_layout && classes[1].copy && classes[1].public);
    assert_eq!(classes[1].fields.len(), 2);
    assert!(!classes[2].c_layout && !classes[2].copy);
    assert!(module.items[0].declares_ffi() && !module.items[2].declares_ffi());

    let shape = |class: &ClassDecl| serde_json::to_value(class).expect("a class serializes");
    assert_eq!(shape(classes[0])["c_layout"], serde_json::json!(true));
    assert!(
        shape(classes[2]).get("c_layout").is_none(),
        "an ordinary class serializes as before"
    );

    for (source, message) in [
        (
            "extern \"C\" class Box[T]:\n    value: T\n",
            "`extern \"C\"` class `Box` cannot have type parameters",
        ),
        (
            "extern \"C\" class Point:\n    x: int32\n    def get(self) -> int32:\n        return self.x\n",
            "`extern \"C\"` class `Point` declares only fields",
        ),
        (
            "extern \"C\" class Point:\n    x: int32 = 1\n",
            "field `x` of `extern \"C\"` class `Point` cannot have a default value",
        ),
    ] {
        let error = parse(source).expect_err("the class is not a C struct");
        assert!(error.message.contains(message), "{}", error.message);
    }
}

#[test]
fn an_extern_c_class_spells_a_c_array_field_as_array_of_a_length() {
    let module = parse(concat!(
        "extern \"C\" class Material:\n",
        "    shader: uint64\n",
        "    params: array[float32, 4]\n",
        "    grid: array[array[int16, 3], 2]\n",
        "    corners: array[geometry.Point, 2]\n\n",
        "extern \"C\" class Plain:\n    x: int32\n",
    ))
    .expect("an array field is a field");
    let classes: Vec<&ClassDecl> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Class(decl) => Some(decl),
            _ => None,
        })
        .collect();
    let material = classes[0];
    // The class holds lists, so it is not Copy.
    assert!(material.c_layout && !material.copy);
    assert!(classes[1].copy && classes[1].c_arrays.is_empty());
    assert_eq!(material.c_arrays["params"], [4]);
    assert_eq!(material.c_arrays["grid"], [2, 3]);
    assert_eq!(material.c_arrays["corners"], [2]);
    assert!(!material.c_arrays.contains_key("shader"));
    let spelled = |index: usize| {
        let TypeRefKind::Named { name, args } = &material.fields[index].ty.kind else {
            panic!("a field has a named type");
        };
        (name.clone(), args.len())
    };
    assert_eq!(spelled(1), ("list".to_string(), 1));
    assert_eq!(spelled(2), ("list".to_string(), 1));
    let shape = |class: &ClassDecl| serde_json::to_value(class).expect("a class serializes");
    assert_eq!(
        shape(material)["c_arrays"]["grid"],
        serde_json::json!([2, 3])
    );
    assert!(
        shape(classes[1]).get("c_arrays").is_none(),
        "a class with no array field serializes as before"
    );

    for (source, message) in [
        (
            "def first(values: array[int32, 4]) -> int32:\n    return values[0]\n",
            "`array[T, N]` is the type of a field of an `extern \"C\"` class",
        ),
        (
            "class Plain:\n    values: array[int32, 4]\n",
            "`array[T, N]` is the type of a field of an `extern \"C\"` class",
        ),
        (
            "extern \"C\" class Empty:\n    values: array[int32, 0]\n",
            "where `N` is a whole number from 1 to",
        ),
        (
            "extern \"C\" class Huge:\n    values: array[int32, 99999999]\n",
            "where `N` is a whole number from 1 to",
        ),
        (
            "extern \"C\" class Bare:\n    values: array[int32]\n",
            "a C array field is written `array[T, N]`",
        ),
        (
            "extern \"C\" class Two:\n    values: array[int32, int32]\n",
            "a C array field is written `array[T, N]`",
        ),
        (
            "extern \"C\" class Open:\n    values: array[int32, 4, 5]\n",
            "expected",
        ),
    ] {
        let error = parse(source).expect_err("the array type is misplaced or malformed");
        assert!(error.message.contains(message), "{}", error.message);
    }
    // An extern function after the class is parsed as before.
    parse("extern \"C\" class A:\n    v: array[int8, 2]\nextern \"C\" def f(a: A, p: ptr[A]) -> None\n")
        .expect("a class with an array field crosses");
}

#[test]
fn an_extern_c_union_is_a_class_of_bytes_with_a_property_for_each_member() {
    let module = parse(concat!(
        "public extern \"C\" union Event:\n",
        "    \"\"\"One event.\"\"\"\n\n",
        "    kind: uint32\n",
        "    \"\"\"What happened.\"\"\"\n",
        "    key: Key\n",
        "    text: array[uint8, 8]\n\n",
        "extern \"C\" class Key:\n    code: int32\n",
    ))
    .expect("a union is a declaration");
    let class = |name: &str| {
        module
            .items
            .iter()
            .find_map(|item| match item {
                Item::Class(decl) if decl.name == name => Some(decl),
                _ => None,
            })
            .unwrap_or_else(|| panic!("the module declares `{name}`"))
    };
    let event = class("Event");
    assert!(event.public && event.c_layout && !event.copy);
    assert_eq!(event.c_union.as_deref(), Some("__Event_members"));
    assert_eq!(
        event.doc.as_ref().map(|doc| doc.text.as_str()),
        Some("One event.")
    );
    assert_eq!(event.fields.len(), 1);
    assert_eq!(event.fields[0].name, "bytes");
    assert!(event.fields[0].public && event.fields[0].default.is_some());
    let methods: Vec<_> = event
        .methods
        .iter()
        .map(|method| {
            (
                method.name.as_str(),
                method.property.is_some(),
                method.public,
            )
        })
        .collect();
    assert_eq!(
        methods,
        [
            ("kind", true, true),
            ("from_kind", false, true),
            ("__write_kind", false, true),
            ("key", true, true),
            ("from_key", false, true),
            ("__write_key", false, true),
            ("text", true, true),
            ("from_text", false, true),
            ("__write_text", false, true),
        ]
    );
    assert_eq!(
        event.methods[0].doc.as_ref().map(|doc| doc.text.as_str()),
        Some("What happened.")
    );
    let named = |ty: &TypeRef| match &ty.kind {
        TypeRefKind::Named { name, .. } => name.clone(),
        _ => panic!("a member has a named type"),
    };
    assert_eq!(named(&event.methods[0].return_type), "uint32");
    assert_eq!(named(&event.methods[3].return_type), "Key");
    assert_eq!(named(&event.methods[4].params[0].ty), "Key");
    assert_eq!(named(&event.methods[6].return_type), "list");

    // The members are the fields of a class of their own.
    let members = class("__Event_members");
    assert!(members.c_layout && members.c_union.is_none());
    assert_eq!(members.c_arrays["text"], [8]);
    assert_eq!(
        crate::ast::c_union_of_members_class(&members.name),
        Some("Event")
    );
    assert_eq!(crate::ast::c_union_of_members_class("Event"), None);
    // A scalar or an array crosses as the one field of a class. A class
    // crosses as itself.
    assert!(class("__Event_box_kind").copy);
    assert_eq!(class("__Event_box_text").c_arrays["value"], [8]);
    assert!(!class("__Event_box_text").copy);
    let externs: Vec<_> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ExternFunction(decl) => Some(decl),
            _ => None,
        })
        .collect();
    assert_eq!(externs.len(), 6);
    assert!(externs
        .iter()
        .all(|decl| decl.link_name() == crate::ffi::REINTERPRET_SYMBOL));
    let function = |name: &str| {
        externs
            .iter()
            .find(|decl| decl.name == name)
            .unwrap_or_else(|| panic!("the module declares `{name}`"))
    };
    assert_eq!(named(&function("__Event_get_key").return_type), "Key");
    assert_eq!(named(&function("__Event_set_key").params[0].ty), "Key");
    assert_eq!(
        named(&function("__Event_get_kind").return_type),
        "__Event_box_kind"
    );
    assert_eq!(
        named(&function("__Event_set_text").params[0].ty),
        "__Event_box_text"
    );
    // Every generated declaration has a place of its own on the line of
    // the `union` word.
    assert_eq!(function("__Event_get_kind").span.line, 1);
    assert!(function("__Event_get_kind").span.column >= crate::diag::GENERATED_COLUMN_STRIDE);

    // `union` stays a name everywhere else.
    parse("def union(a: int32) -> int32:\n    return a\n\nunion_size = union(1)\n")
        .expect("`union` is not a keyword");

    for (source, message) in [
        (
            "extern \"C\" union U:\n    bytes: uint32\n",
            "cannot have a member named `bytes`",
        ),
        (
            "extern \"C\" union U:\n    pass\n",
            "`extern \"C\"` union `U` needs at least one member",
        ),
        (
            "extern \"C\" union U[T]:\n    a: T\n",
            "`extern \"C\"` union `U` cannot have type parameters",
        ),
        (
            "extern \"C\" union U:\n    a: int32 = 1\n",
            "of `extern \"C\"` union `U` cannot have a default value",
        ),
        (
            "extern \"C\" union U:\n    a: int32\n    def f(self) -> int32:\n        return 1\n",
            "`extern \"C\"` union `U` declares only fields",
        ),
        ("extern \"C\" union:\n    a: int32\n", "expected"),
    ] {
        let error = parse(source).expect_err("the union is malformed");
        assert!(error.message.contains(message), "{}", error.message);
    }
}

#[test]
fn an_opaque_class_names_its_drop_function() {
    let module = parse(concat!(
        "extern \"C\" opaque class Database drop sqlite3_close\n",
        "extern \"C\" opaque class Plain\n",
    ))
    .expect("a drop clause should parse");
    let drops: Vec<Option<&str>> = module
        .items
        .iter()
        .map(|item| match item {
            Item::ExternOpaqueClass(decl) => decl.drop.as_ref().map(|(name, _)| name.as_str()),
            other => panic!("expected an opaque class, found {other:?}"),
        })
        .collect();
    assert_eq!(drops, [Some("sqlite3_close"), None]);
    let shape = |item: &Item| serde_json::to_value(item).expect("an item serializes");
    assert!(shape(&module.items[0])
        .to_string()
        .contains("sqlite3_close"));
    assert!(
        !shape(&module.items[1]).to_string().contains("drop"),
        "a class with no drop clause serializes as before"
    );

    let error = parse("extern \"C\" opaque class Database drop\n")
        .expect_err("a drop clause needs a function name");
    assert_eq!(error.code, "AU1101");
    assert!(error
        .help
        .iter()
        .any(|help| help.contains("drop sqlite3_close")));
}

#[test]
fn export_c_marks_an_ordinary_function_and_is_a_word_only_before_an_abi() {
    let module = crate::parse_source(concat!(
        "export \"C\" def kernel_main(magic: uint32, info: mut uint64) -> None:\n    pass\n",
        "public export \"C\" def tick() -> int64:\n    return 1\n",
        "def plain(export: int64) -> int64:\n    return export\n",
    ))
    .expect("an exported function parses");
    let functions: Vec<&FunctionDecl> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(decl) => Some(decl),
            _ => None,
        })
        .collect();
    assert_eq!(functions[0].export.as_deref(), Some("C"));
    assert_eq!(functions[0].name, "kernel_main");
    assert!(!functions[0].public && !functions[0].body.is_empty());
    assert!(functions[1].public && functions[1].export.is_some());
    assert!(functions[2].export.is_none());
    // An exported function is no foreign declaration: it needs no FFI
    // permission.
    assert!(module.items.iter().all(|item| !item.declares_ffi()));
    let shape = |function: &FunctionDecl| serde_json::to_value(function).expect("it serializes");
    assert_eq!(shape(functions[0])["export"], serde_json::json!("C"));
    assert!(shape(functions[2]).get("export").is_none());

    for (source, expected) in [
        (
            "export \"Rust\" def f() -> None:\n    pass\n",
            "`export` supports only the `\"C\"` ABI",
        ),
        (
            "export \"C\" class Point:\n    x: int32\n",
            "expected `def` after `export \"C\"`",
        ),
    ] {
        let error = crate::parse_source(source).expect_err("the declaration is malformed");
        assert!(error.message.contains(expected), "{source}: {error:?}");
    }
}

#[test]
fn local_function_signatures_and_statement_bodies_are_preserved() {
    let Item::Function(outer) = parse_item_from(
        "def outer() -> None:\n    def update[mut total](value: own str, *, delta: int64) -> int64:\n        total += delta\n        return total\n",
    ).expect("local function with a capture and two statements") else { panic!("function") };
    let [Stmt::Assign(binding)] = outer.body.as_slice() else {
        panic!("local declaration")
    };
    assert!(!binding.mutable);
    let ExprKind::Lambda {
        captures: Some(captures),
        params,
        body: crate::ast::ClosureBody::Function {
            name, statements, ..
        },
        ..
    } = &binding.value.kind
    else {
        panic!("closure body")
    };
    assert_eq!(name, "update");
    assert_eq!(captures[0].name, "total");
    assert_eq!(captures[0].mode, ParamMode::BorrowMut);
    assert_eq!(params[0].mode, ParamMode::Own);
    assert!(params[1].keyword_only);
    assert!(matches!(
        statements.as_slice(),
        [Stmt::Assign(_), Stmt::Return(_)]
    ));
    let TypeRefKind::Function {
        params,
        view_return,
        ..
    } = &binding.annotation.as_ref().unwrap().kind
    else {
        panic!("written function signature")
    };
    assert_eq!(params[0].name.as_deref(), Some("value"));
    assert_eq!(params[0].mode, ParamMode::Own);
    assert!(params[1].keyword_only);
    assert!(view_return.is_none());
}

#[test]
fn local_function_signatures_require_a_result_and_exclude_defaults_and_views() {
    for (header, message) in [
        ("def inner(x: int64):", "needs a written return type"),
        ("def inner(x: int64 = 1) -> int64:", "cannot have defaults"),
        (
            "def inner(x: int64) -> view int64 from x:",
            "cannot return a view",
        ),
    ] {
        let source = format!("def outer() -> None:\n    {header}\n        return x\n");
        let error = parse_item_from(&source).expect_err(&source);
        assert_eq!(error.code, "AU1101");
        assert!(error.message.contains(message), "{error:?}");
    }
}

#[test]
fn byte_strings_parse_to_a_byte_list_expression() {
    let ascii = parse_stmt_from("data = b\"hi\"\n").expect("an ASCII byte string parses");
    let Stmt::Assign(assign) = ascii else {
        panic!("expected an assignment");
    };
    // ASCII bytes are the UTF-8 bytes of the same text.
    let ExprKind::Call { callee, args } = &assign.value.kind else {
        panic!("expected a call, found {:?}", assign.value.kind);
    };
    assert!(args.is_empty());
    let ExprKind::Member { object, field } = &callee.kind else {
        panic!("expected a member");
    };
    assert_eq!(field, "to_bytes");
    assert!(matches!(&object.kind, ExprKind::String(text) if text == "hi"));

    let binary = parse_stmt_from("data = b\"\\xff\\x00a\"\n").expect("escaped bytes parse");
    let Stmt::Assign(assign) = binary else {
        panic!("expected an assignment");
    };
    let ExprKind::List(elements) = &assign.value.kind else {
        panic!("expected a list, found {:?}", assign.value.kind);
    };
    let bytes = elements
        .iter()
        .map(|element| match &element.kind {
            ExprKind::Cast { expr, .. } => match expr.kind {
                ExprKind::Int(byte) => byte,
                _ => panic!("expected an integer"),
            },
            other => panic!("expected a cast, found {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(bytes, [255, 0, 97]);

    // A byte string starts an expression statement and an argument.
    parse_stmt_from("b\"x\"\n").expect("a byte string is an expression");
    parse_stmt_from("send(b\"\", b'\\n')\n").expect("byte strings are arguments");
}

#[test]
fn parses_extern_layout_controls_and_diagnoses_invalid_sizes() {
    let source = include_str!("../tests/fixtures/parse-pass/extern_layout_controls.au");
    crate::parse_source(source).unwrap();
    for source in [
        source.replace("align(16)", "align(3)"),
        source.replace("bits(3)", "bits(17)"),
        source.replace("uint16", "float32"),
        source.replace("packed", "packed packed"),
        source.replace("align(16)", "align(8) align(16)"),
        source.replace("align(16)", "align(n)"),
        source.replace("align(16)", "align(18446744073709551616)"),
        source.replace("packed align(16) class", "union"),
        include_str!("../tests/fixtures/parse-fail/c_bit_field_width.au").to_owned(),
    ] {
        assert_eq!(crate::parse_source(&source).unwrap_err().code, "AU2085");
    }
}

#[test]
fn member_assignment_records_the_written_field_position() {
    for (source, expected) in [
        ("counter.count = 2\n", Some(Span::new(1, 9))),
        ("table[\"é\"].count += 2\n", Some(Span::new(1, 13))),
        ("table[\n    \"é\"\n].count += 2\n", Some(Span::new(3, 3))),
        ("table[\"é\"] = other\n", None),
        ("counter = other\n", None),
    ] {
        let Stmt::Assign(assignment) = parse_stmt_from(source).expect("valid assignment") else {
            panic!("expected an assignment");
        };
        assert_eq!(assignment.member_span, expected, "{source}");
    }
}

#[test]
fn typed_lambdas_write_parameter_types_and_an_optional_result() {
    let lambda = parse_expression(
        "lambda [own scale] (value: int64, *, out: mut list[int64]) -> int64: value * scale",
    )
    .expect("a typed lambda should parse");
    let ExprKind::Lambda {
        captures: Some(captures),
        params,
        return_type: Some(return_type),
        body: crate::ast::ClosureBody::Expression(_),
    } = lambda.kind
    else {
        panic!("expected a typed expression lambda");
    };
    assert_eq!(captures.len(), 1);
    assert_eq!(params.len(), 2);
    assert!(params.iter().all(|param| param.ty.is_some()));
    assert!(params[1].keyword_only);
    assert_eq!(params[1].mode, ParamMode::BorrowMut);
    assert!(return_type
        .named_parts()
        .is_some_and(|(name, _)| name == "int64"));

    let untyped_result = parse_expression("lambda (): 1").expect("an empty typed list parses");
    assert!(matches!(
        untyped_result.kind,
        ExprKind::Lambda { return_type: None, ref params, .. } if params.is_empty()
    ));

    let module = crate::parse_source(
        "def main():\n    f = lambda (value: int64) -> int64:\n        doubled = value * 2\n        return doubled\n    print(f(2))\n",
    )
    .expect("a lambda with an indented body should parse");
    let crate::ast::Item::Function(main) = &module.items[0] else {
        panic!("expected main");
    };
    let crate::ast::Stmt::Assign(assign) = &main.body[0] else {
        panic!("expected the lambda binding");
    };
    assert!(matches!(
        &assign.value.kind,
        ExprKind::Lambda { body: crate::ast::ClosureBody::Function { statements, .. }, .. }
            if statements.len() == 2
    ));
    assert_eq!(main.body.len(), 2);

    let missing =
        crate::parse_source("def main():\n    f = lambda (value: int64) -> int64:\n    print(1)\n")
            .expect_err("an indented body is required after a line-ending colon");
    assert!(missing.message.contains("indented lambda body"));
    let eof = parse_expression("lambda value:").expect_err("a body is required");
    assert!(eof.message.contains("lambda body"));
}

#[test]
fn blocking_is_contextual_after_an_extern_result_or_symbol() {
    let module = parse(concat!(
        "extern \"C\" def wait() -> None blocking\n",
        "extern \"C\" def checked(x: int32) -> int32 symbol \"abs\" blocking:\n",
        "    requires x > -100\n",
        "extern \"C\" def blocking() -> None\n",
    ))
    .expect("blocking declarations should parse");
    let declarations = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ExternFunction(decl) => Some(shape_of(decl)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(declarations[0]["blocking"], true);
    assert_eq!(declarations[1]["blocking"], true);
    assert_eq!(declarations[1]["symbol"], "abs");
    assert!(declarations[2].get("blocking").is_none());
}

#[test]
fn recovering_parser_reports_ten_independent_errors() {
    let source = include_str!("../tests/fixtures/diagnostics/ten-syntax-errors.au");
    let (module, errors) = crate::parse_recovering(source, 50);
    let lines: Vec<_> = errors.iter().map(|e| e.span.unwrap().line).collect();
    assert_eq!(lines, [2, 4, 5, 6, 7, 9, 12, 13, 14, 15], "{errors:#?}");
    assert_eq!(module.unwrap().items.len(), 2);
    assert_eq!(crate::parse_recovering(source, 3).1, errors[..3]);
}

#[test]
fn recovering_parser_keeps_valid_suites_and_ignores_broken_headers() {
    let source =
        "def broken(x:):\n    x =\ndef other():\n    if true:\n        print(2)\n    value =\n";
    let (module, errors) = crate::parse_recovering(&source.replace('\n', "\r\n"), 50);
    assert_eq!(errors.len(), 2, "{errors:#?}");
    assert_eq!(errors[0], parse(source).unwrap_err());
    assert_eq!(module.unwrap().items.len(), 1);
}

#[test]
fn recovering_lexer_preserves_delimiter_diagnostics_without_hiding_next_suite() {
    for failure in ["x = (1]", "x = (", "x = \"oops", "x = $"] {
        let source = format!("def bad():\n    {failure}\ndef good():\n    pass\n");
        let (module, errors) = crate::parse_recovering(&source, 50);
        assert_eq!(errors, [parse(&source).unwrap_err()], "{source}");
        assert_eq!(module.unwrap().items.len(), 2);
    }
    let source = "def main():\n    print(\n        2\n    )\n";
    let (module, errors) = crate::parse_recovering(source, 50);
    assert!(errors.is_empty());
    assert_eq!(
        shape_of(&module.unwrap()),
        shape_of(&parse(source).unwrap())
    );
}

#[test]
fn parser_identifies_bindings_invalidated_by_bad_syntax() {
    let source = "def main():\n    mut name: int =\n    other = ]\n    print(@)\n";
    let (_, errors) = crate::parse_recovering(source, 50);
    assert_eq!(
        failed_bindings(source, &errors),
        [
            (Span::new(2, 9), "name".into()),
            (Span::new(3, 5), "other".into())
        ]
    );
}

#[test]
fn recovery_skips_continuations_and_branches_of_a_bad_statement() {
    let source = concat!(
        "def main():\n",
        "    print(\n",
        "        $\n",
        "    )\n",
        "    if true\n",
        "        pass\n",
        "    else:\n",
        "        pass\n",
        "    value =\n",
    );
    let (_, errors) = crate::parse_recovering(source, 50);
    let lines: Vec<_> = errors.iter().map(|e| e.span.unwrap().line).collect();
    assert_eq!(lines, [3, 5, 9], "{errors:#?}");
}

#[test]
fn recovery_respects_indentation_and_the_lexical_limit() {
    let source = "def main():\n    pass\n  pass\n    value =\n#\t\n$\n";
    let (_, errors) = crate::parse_recovering(source, 50);
    let lines: Vec<_> = errors.iter().map(|e| e.span.unwrap().line).collect();
    assert_eq!(lines, [3, 4, 5, 6], "{errors:#?}");
    assert_eq!(crate::parse_recovering(source, 2).1, errors[..2]);
    assert_eq!(crate::parse_recovering(source, 0).1, errors[..1]);
}
