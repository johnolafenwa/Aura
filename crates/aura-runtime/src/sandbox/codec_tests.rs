use std::collections::BTreeMap;

use super::*;

fn named(name: &str) -> Type {
    Type::named(name)
}

fn applied(name: &str, args: Vec<Type>) -> Type {
    Type::Named(name.to_string(), args)
}

/// The types of a small program: `Point`, `Pair[T]`, and `Shape`.
fn types() -> CallTypes {
    CallTypes {
        params: Vec::new(),
        result: Type::Unit,
        classes: BTreeMap::from([
            (
                "shapes.Point".to_string(),
                ClassShape {
                    type_params: Vec::new(),
                    fields: vec![
                        ("x".to_string(), named("int32")),
                        ("y".to_string(), named("float32")),
                    ],
                },
            ),
            (
                "Mark".to_string(),
                ClassShape {
                    type_params: Vec::new(),
                    fields: vec![("nothing".to_string(), Type::Unit)],
                },
            ),
            (
                "Pair".to_string(),
                ClassShape {
                    type_params: vec!["T".to_string()],
                    fields: vec![
                        ("left".to_string(), Type::TypeParam("T".to_string())),
                        (
                            "rest".to_string(),
                            applied("list", vec![Type::TypeParam("T".to_string())]),
                        ),
                    ],
                },
            ),
        ]),
        enums: BTreeMap::from([(
            "Shape".to_string(),
            EnumShape {
                type_params: Vec::new(),
                variants: vec![
                    ("Empty".to_string(), Vec::new()),
                    ("Dot".to_string(), vec![named("shapes.Point"), named("str")]),
                ],
            },
        )]),
    }
}

fn int(value: i128, kind: IntegerKind) -> Value {
    Value::Int(IntegerValue::from_typed_signed(value, kind).unwrap())
}

fn list(element: Type, items: Vec<Value>) -> Value {
    Value::Vec(VecValue::new(element, ListElements::from(items)))
}

fn point() -> Value {
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from("shapes.Point"),
        fields: InstanceFields::Map(BTreeMap::from([
            ("x".to_string(), int(-7, IntegerKind::Int32)),
            ("y".to_string(), Value::Float(1.5)),
        ])),
    })
}

fn crosses(value: Value, ty: Type) -> Value {
    let bytes = types().encode(&value, &ty).unwrap();
    let read = types().decode(&bytes, &ty).unwrap();
    assert_eq!(read.render(), value.render(), "{ty}");
    assert_eq!(types().encode(&read, &ty).unwrap(), bytes, "{ty}");
    for cut in 0..bytes.len() {
        assert!(
            types().decode(&bytes[..cut], &ty).is_err(),
            "{ty} cut at {cut}"
        );
    }
    let mut longer = bytes;
    longer.push(0);
    assert!(types().decode(&longer, &ty).is_err());
    read
}

#[test]
fn scalars_cross() {
    crosses(int(-3, IntegerKind::Int8), named("int8"));
    crosses(int(i64::MIN.into(), IntegerKind::Int64), named("int64"));
    crosses(int(i128::MIN, IntegerKind::Int128), named("int128"));
    crosses(
        Value::Int(IntegerValue::from_typed_unsigned(u128::MAX, IntegerKind::Uint128).unwrap()),
        named("uint128"),
    );
    crosses(Value::Float(0.1), named("float64"));
    crosses(Value::Float(0.5), named("float32"));
    crosses(Value::Bool(true), named("bool"));
    crosses(Value::string("héllo"), named("str"));
    crosses(Value::Duration(-5), named("Duration"));
    assert!(matches!(types().decode(&[], &Type::Unit), Ok(Value::Unit)));
}

#[test]
fn collections_and_nominal_values_cross() {
    let int64 = named("int64");
    let numbers = (1..4)
        .map(|n| int(n, IntegerKind::Int64))
        .collect::<Vec<_>>();
    crosses(
        list(int64.clone(), numbers.clone()),
        applied("list", vec![int64.clone()]),
    );
    let bytes = Value::Vec(VecValue::new(
        named("uint8"),
        ListElements::from_uint8(vec![1, 2, 255]),
    ));
    crosses(bytes, applied("list", vec![named("uint8")]));

    let mut elements = SetElements::new();
    numbers.iter().for_each(|n| elements.push_new(n.clone()));
    crosses(
        Value::Set(SetValue {
            element_type: int64.clone().into(),
            elements,
        }),
        applied("set", vec![int64.clone()]),
    );
    let mut entries = DictEntries::new();
    entries.push_new((Value::string("a"), point()));
    entries.push_new((Value::string("b"), point()));
    crosses(
        Value::Map(MapValue {
            key_type: named("str").into(),
            value_type: named("shapes.Point").into(),
            entries,
        }),
        applied("dict", vec![named("str"), named("shapes.Point")]),
    );

    let pair = Value::Instance(InstanceValue {
        class_name: RuntimeName::from("Pair"),
        fields: InstanceFields::Map(BTreeMap::from([
            ("left".to_string(), point()),
            (
                "rest".to_string(),
                list(named("shapes.Point"), vec![point(), point()]),
            ),
        ])),
    });
    crosses(pair, applied("Pair", vec![named("shapes.Point")]));

    let dot = Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from("Shape"),
        variant_name: RuntimeName::from("Dot"),
        payloads: vec![point(), Value::string("here")].into(),
    });
    crosses(
        Value::Tuple(TupleValue {
            element_types: vec![named("Shape"), named("bool")],
            elements: vec![dot, Value::Bool(false)],
        }),
        Type::Tuple(vec![named("Shape"), named("bool")]),
    );
    let array = ArrayValue::new(
        vec![2, 2].into_boxed_slice(),
        ArrayStorage::Float32(vec![1.0, 2.0, 3.0, 4.0].into()),
    )
    .unwrap();
    crosses(
        Value::Array(array),
        applied("Array", vec![named("float32")]),
    );
}

#[test]
fn a_union_crosses_with_its_member() {
    let ty = aura_core::types::optional_type(named("str"));
    let Type::Union(union) = &ty else {
        panic!("a union");
    };
    let index = union
        .members
        .iter()
        .position(|member| *member == named("str"))
        .unwrap();
    let held = crosses(
        shared_union_value(Arc::new(ty.clone()), index, Value::string("x")),
        ty.clone(),
    );
    assert!(matches!(held, Value::Union(held) if held.member_index == index));
    let mut bytes = Vec::new();
    write_len(&mut bytes, 2);
    assert!(types().decode(&bytes, &ty).is_err());
}

#[test]
fn a_value_of_another_type_is_refused() {
    let types = types();
    assert!(types.encode(&Value::Bool(true), &named("int64")).is_err());
    assert!(types.encode(&Value::Bool(true), &named("Unknown")).is_err());
    assert!(types.encode(&point(), &named("Shape")).is_err());
    assert!(types
        .encode(&Value::Unit, &Type::TypeParam("T".into()))
        .is_err());
    assert!(types.decode(&[0], &Type::TypeParam("T".into())).is_err());
    let text = applied("list", vec![]);
    assert!(types.encode(&list(named("str"), vec![]), &text).is_err());
}

#[test]
fn hostile_bytes_are_refused() {
    let refused = |bytes: &[u8], ty: Type| {
        assert!(types().decode(bytes, &ty).is_err(), "{ty}");
    };
    refused(&[2], named("bool"));
    refused(&[1, 0, 0, 0, 0, 0, 0, 0, 0xff], named("str"));
    // Lengths far past the bytes, one element type taking no bytes at all.
    let huge = u64::MAX.to_le_bytes();
    refused(&huge, named("str"));
    refused(&huge, applied("list", vec![named("int64")]));
    refused(&huge, applied("list", vec![Type::Unit]));
    refused(&huge, applied("set", vec![named("int64")]));
    refused(&huge, applied("dict", vec![named("str"), named("str")]));
    refused(&huge, named("Shape"));
    refused(&huge, applied("Array", vec![named("int64")]));
    // A few bytes for millions of objects.
    let count = (1u64 << 20) - 1;
    let many = [3, count, count, count].map(u64::to_le_bytes).concat();
    let marks = applied("list", vec![applied("list", vec![named("Mark")])]);
    let error = types().decode(&many, &marks).unwrap_err();
    assert!(error.contains("of memory"), "{error}");
    let array = |rank: u64, shape: &[u64], data: &[u8]| {
        let mut bytes = rank.to_le_bytes().to_vec();
        shape
            .iter()
            .for_each(|size| bytes.extend(size.to_le_bytes()));
        bytes.extend(data);
        bytes
    };
    refused(
        &array(2, &[u64::MAX, 2], &[0; 16]),
        applied("Array", vec![named("int64")]),
    );
    refused(&array(1, &[1], &[7]), applied("Array", vec![named("bool")]));
    refused(&array(1, &[1], &[7]), applied("Array", vec![named("str")]));
    // The same key twice would break the dictionary.
    let twice = [&2u64.to_le_bytes()[..], &[1, 1]].concat();
    refused(&twice, applied("set", vec![named("bool")]));
    let twice = [&2u64.to_le_bytes()[..], &[1, 0, 1, 0]].concat();
    refused(&twice, applied("dict", vec![named("bool"), named("bool")]));
}

#[test]
fn deep_values_stop_at_the_limit() {
    let mut types = types();
    types.enums.insert(
        "Chain".to_string(),
        EnumShape {
            type_params: Vec::new(),
            variants: vec![
                ("End".to_string(), Vec::new()),
                ("Next".to_string(), vec![named("Chain")]),
            ],
        },
    );
    let chain = |links: usize| {
        let mut bytes = 1u64.to_le_bytes().repeat(links);
        bytes.extend(0u64.to_le_bytes());
        bytes
    };
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let value = types.decode(&chain(150), &named("Chain")).unwrap();
            assert_eq!(types.encode(&value, &named("Chain")).unwrap(), chain(150));
            let error = types.decode(&chain(500), &named("Chain")).unwrap_err();
            assert!(error.contains("levels deep"), "{error}");
        })
        .unwrap()
        .join()
        .unwrap();
}

/// The caller can use whatever it was sent on the small stack of a task.
#[test]
fn the_deepest_values_fit_a_task() {
    let mut types = types();
    let link = applied("list", vec![named("Node")]);
    types.classes.insert(
        "Node".to_string(),
        ClassShape {
            type_params: Vec::new(),
            fields: vec![("next".to_string(), link)],
        },
    );
    let links = MAX_DEPTH / 2 - 1;
    let mut bytes = 1u64.to_le_bytes().repeat(links);
    bytes.extend(0u64.to_le_bytes());
    let decoded = types.decode(&bytes, &named("Node")).unwrap();
    let work = move || {
        let copy = decoded.clone();
        assert!(copy == decoded);
        assert!(!copy.render().is_empty());
        crate::collection_index::hash_value(&copy);
        drop(copy);
        drop(decoded);
    };
    std::thread::Builder::new()
        .stack_size(768 << 10)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn keys_that_hash_alike_are_bounded() {
    let refused = |count: usize, key: &[u8], ty: Type| {
        let mut bytes = (count as u64).to_le_bytes().to_vec();
        for index in 0..count {
            bytes.extend_from_slice(key);
            bytes.extend((index as u64).to_le_bytes());
        }
        let begun = std::time::Instant::now();
        let error = types().decode(&bytes, &ty).unwrap_err();
        assert!(error.contains("alike"), "{error}");
        assert!(begun.elapsed() < std::time::Duration::from_secs(20));
    };
    // A `NaN` equals no other. The first bytes of a list make its hash.
    let nans = f64::NAN.to_le_bytes().repeat(10_000);
    let bytes = [&10_000u64.to_le_bytes()[..], &nans].concat();
    let error = types()
        .decode(&bytes, &applied("set", vec![named("float64")]))
        .unwrap_err();
    assert!(error.contains("alike"), "{error}");
    let prefix = [&72u64.to_le_bytes()[..], &[0; 64]].concat();
    let bytes = applied("list", vec![named("uint8")]);
    refused(6_000, &prefix, applied("set", vec![bytes.clone()]));
    refused(6_000, &prefix, applied("dict", vec![bytes, Type::Unit]));
}

#[test]
fn arrays_of_each_element_type_cross() {
    let arrays = [
        ("int32", ArrayStorage::Int32(vec![-1, 7].into())),
        ("int64", ArrayStorage::Int64(vec![i64::MIN, 7].into())),
        ("float32", ArrayStorage::Float32(vec![1.5, -0.0].into())),
        ("float64", ArrayStorage::Float64(vec![0.1, 2.0].into())),
        ("bool", ArrayStorage::Bool(vec![true, false].into())),
    ];
    for (name, storage) in arrays {
        let array = ArrayValue::new(vec![1, 2].into_boxed_slice(), storage).unwrap();
        crosses(Value::Array(array), applied("Array", vec![named(name)]));
    }
}

#[test]
fn an_array_that_does_not_match_its_type_is_refused() {
    let one = |value: u8| {
        let mut bytes = 1u64.to_le_bytes().to_vec();
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.push(value);
        bytes
    };
    let read = |bytes: &[u8], ty: Type| types().decode(bytes, &applied("Array", vec![ty]));
    assert!(read(&one(1), named("bool")).is_ok());
    for (bytes, ty) in [
        (one(2), named("bool")),
        (one(1), named("str")),
        (one(1), Type::Unit),
        (one(1), named("int64")),
    ] {
        assert!(read(&bytes, ty.clone()).is_err(), "{ty}");
    }
}

/// A value whose class or enum is not as its type says.
#[test]
fn a_value_that_does_not_match_its_type_is_refused() {
    let types = types();
    let instance = |name: &str| {
        Value::Instance(InstanceValue {
            class_name: RuntimeName::from(name),
            fields: InstanceFields::Map(BTreeMap::new()),
        })
    };
    let variant = |name: &str| {
        Value::EnumVariant(EnumVariantValue {
            enum_name: RuntimeName::from("Shape"),
            variant_name: RuntimeName::from(name),
            payloads: Vec::new().into(),
        })
    };
    for (value, ty) in [
        (instance("shapes.Point"), "shapes.Point"),
        (instance("Nothing"), "Nothing"),
        (variant("Empty"), "Nothing"),
        (variant("Star"), "Shape"),
        (variant("Dot"), "Shape"),
        (Value::Bool(true), "int64"),
        (Value::Bool(true), "str"),
    ] {
        assert!(types.encode(&value, &named(ty)).is_err(), "{ty}");
    }
    assert!(types.decode(&[0; 8], &named("Nothing")).is_err());
    assert!(types.decode(&9u64.to_le_bytes(), &named("Shape")).is_err());
}

#[test]
fn a_union_that_does_not_hold_the_member_is_refused() {
    let union = |members| Type::normalize_union(members, "test", &BTreeMap::new()).unwrap();
    let wide = union(vec![named("int64"), named("str"), named("bool")]);
    let Type::Union(all) = &wide else {
        panic!("three members make a union");
    };
    let narrow = union(all.members[..2].to_vec());
    let held = shared_union_value(Arc::new(wide.clone()), 2, Value::Bool(true));
    assert!(types().encode(&held, &narrow).is_err());
}
