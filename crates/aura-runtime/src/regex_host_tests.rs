use super::*;

fn number(pattern: &str) -> i64 {
    pattern_number(pattern).expect("a valid pattern")
}

/// Calls a search builtin for `pattern` over the rest of `args`.
fn call(name: &str, args: &[&str]) -> Result<Value> {
    let mut values = vec![Value::Int(IntegerValue::from_i64(number(args[0])))];
    values.extend(args[1..].iter().map(|text| Value::string(*text)));
    host_builtins::host_builtin_function(name).expect("a regex builtin")(values, None)
}

fn host(name: &str, args: Vec<Value>) -> Result<Value> {
    host_builtins::host_builtin_function(name).expect("a regex builtin")(args, None)
}

/// The number and message `regex::__aura_compile` returns for `pattern`.
fn compile_result(pattern: &str) -> (Value, String) {
    let Value::Tuple(result) =
        host("regex::__aura_compile", vec![Value::string(pattern)]).expect("compile returns")
    else {
        panic!("expected a tuple");
    };
    (result.elements[0].clone(), text(&result.elements[1]))
}

fn text(value: &Value) -> String {
    host_string_ref_arg(std::slice::from_ref(value), 0, "test")
        .expect("a str value")
        .to_string()
}

fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::Vec(list) => list.elements.iter().map(|item| text(&item)).collect(),
        other => panic!("expected a list, found {other:?}"),
    }
}

fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::Vec(list) => list.elements.iter().map(|item| item.into_owned()).collect(),
        other => panic!("expected a list, found {other:?}"),
    }
}

fn int_values(values: &[i64]) -> Vec<Value> {
    values
        .iter()
        .map(|value| Value::Int(IntegerValue::from_i64(*value)))
        .collect()
}

fn payload(value: Value) -> Option<Value> {
    match value {
        Value::Union(union) => match union.payload.into_value() {
            Value::Unit => None,
            payload => Some(payload),
        },
        other => panic!("expected a union, found {other:?}"),
    }
}

#[test]
fn compile_numbers_a_pattern_once_and_explains_a_bad_one() {
    let (first, message) = compile_result("a+b");
    assert_eq!(message, "");
    assert_eq!(first, Value::Int(IntegerValue::from_i64(number("a+b"))));
    assert_eq!(compile_result("a+b").0, first);
    assert_eq!(
        text(&host("regex::__aura_pattern", vec![first]).expect("a known number")),
        "a+b"
    );

    let minus_one = Value::Int(IntegerValue::from_i64(-1));
    let (failed, message) = compile_result("(open");
    assert_eq!(failed, minus_one);
    assert!(message.contains("unclosed group"), "{message}");
    // Backreferences and look-around are not part of the syntax.
    assert_eq!(compile_result(r"(a)\1").0, minus_one);
    let (_, huge) = compile_result(r"\w{5000}{5000}");
    assert!(huge.contains("size limit"), "{huge}");
}

#[test]
fn searches_report_matches_and_scalar_offsets() {
    let pattern = r"\d+";
    let subject = "é1 éé22 333";
    assert_eq!(
        call("regex::__aura_is_match", &[pattern, subject]).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        call("regex::__aura_is_match", &[pattern, "none"]).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        call("regex::__aura_count", &[pattern, subject]).unwrap(),
        Value::Int(IntegerValue::from_i64(3))
    );
    assert_eq!(
        texts(&call("regex::__aura_find_all", &[pattern, subject]).unwrap()),
        ["1", "22", "333"]
    );

    let found = payload(call("regex::__aura_find", &[pattern, "éé22"]).unwrap()).expect("a match");
    let Value::Tuple(found) = found else {
        panic!("expected a tuple");
    };
    assert_eq!(text(&found.elements[0]), "22");
    assert_eq!(found.elements[1], Value::Int(IntegerValue::from_i64(2)));
    assert_eq!(found.elements[2], Value::Int(IntegerValue::from_i64(4)));
    assert!(payload(call("regex::__aura_find", &[pattern, "none"]).unwrap()).is_none());

    let all = call("regex::__aura_matches", &[pattern, subject]).unwrap();
    assert_eq!(items(&all), int_values(&[1, 2, 5, 7, 8, 11]));
    // An all-ASCII text takes the byte offsets as they are.
    let ascii = call("regex::__aura_matches", &[pattern, "a12b3"]).unwrap();
    assert_eq!(items(&ascii), int_values(&[1, 3, 4, 5]));
}

#[test]
fn captures_mark_groups_that_took_no_part() {
    let pattern = r"(?P<key>[a-z]+)=(\d+)(;)?";
    // Each group's text, then a mark for each group: `y` when it took part.
    let found = call("regex::__aura_captures", &[pattern, "x bb=22 y"]).unwrap();
    assert_eq!(texts(&found), ["bb=22", "bb", "22", "", "y", "y", "y", ""]);
    let none = call("regex::__aura_captures", &[pattern, "none"]).unwrap();
    assert!(texts(&none).is_empty());
    let index = |name: &str| call("regex::__aura_group_index", &[pattern, name]).unwrap();
    assert_eq!(index("key"), Value::Int(IntegerValue::from_i64(1)));
    assert_eq!(index("nope"), Value::Int(IntegerValue::from_i64(-1)));
}

#[test]
fn split_replace_and_escape_follow_the_pattern() {
    assert_eq!(
        texts(&call("regex::__aura_split", &[r",\s*", "a, b,c"]).unwrap()),
        ["a", "b", "c"]
    );
    assert_eq!(
        text(
            &call(
                "regex::__aura_replace",
                &[r"(\w+)@(\w+)", "a@b c@d", "$2 at ${1}"]
            )
            .unwrap()
        ),
        "b at a c@d"
    );
    assert_eq!(
        text(
            &call(
                "regex::__aura_replace_all",
                &[r"(\w+)@(\w+)", "a@b c@d", "$2$$"]
            )
            .unwrap()
        ),
        "b$ d$"
    );
    assert_eq!(
        text(&host("regex::__aura_escape", vec![Value::string("a.b*c")]).unwrap()),
        r"a\.b\*c"
    );
}

#[test]
fn calls_reject_unknown_numbers_arity_and_oversized_results() {
    let int = |value: i64| Value::Int(IntegerValue::from_i64(value));
    for unknown in [-1, i64::MAX] {
        let error = host(
            "regex::__aura_is_match",
            vec![int(unknown), Value::string("text")],
        )
        .expect_err("no pattern has this number");
        assert_eq!(error.code.as_str(), ("AU4001"));
        assert!(error.message.contains("no compiled pattern"), "{error:?}");
        assert!(host("regex::__aura_pattern", vec![int(unknown)]).is_err());
    }
    let not_a_number = host(
        "regex::__aura_count",
        vec![Value::string("a"), Value::string("a")],
    )
    .expect_err("a text is not a pattern number");
    assert!(not_a_number.message.contains("pattern number"));
    assert!(host("regex::__aura_count", vec![int(number("a"))]).is_err());
    assert!(call("regex::__aura_replace", &["a", "b"]).is_err());
    assert!(host("regex::__aura_compile", Vec::new()).is_err());
    assert!(host("regex::__aura_pattern", Vec::new()).is_err());
    assert!(host("regex::__aura_escape", Vec::new()).is_err());
    let a = number("a");
    assert!(evaluate_regex_builtin("regex::__aura_replace", a, "a", RegexArgument::None).is_err());
    assert!(evaluate_regex_builtin("regex::__aura_nope", a, "a", RegexArgument::None).is_err());
    assert!(host_builtins::host_builtin_function("regex::__aura_nope").is_none());

    let big = "a".repeat(1 << 20);
    let replacement = "b".repeat(MAX_STRING_BYTES / (1 << 20) + 1);
    let error = evaluate_regex_builtin(
        "regex::__aura_replace_all",
        a,
        &big,
        RegexArgument::Text(&replacement),
    )
    .expect_err("the result is over the string limit");
    assert_eq!(error.code.as_str(), ("AU4005"));
}

#[test]
fn the_thread_cache_starts_again_when_it_is_full_and_recompiles_from_the_text() {
    let numbers: Vec<i64> = (0..=REGEX_CACHE_PATTERNS)
        .map(|index| number(&format!("a{{{}}}", index + 1)))
        .collect();
    let (all, recent) = COMPILED.with(|cache| {
        let cache = cache.borrow();
        (cache.all.len(), cache.recent.len())
    });
    assert!(all <= REGEX_CACHE_PATTERNS, "{all}");
    assert_eq!(recent, RECENT_PATTERNS);
    // A pattern that left the recent list comes back from the full cache.
    COMPILED.with(|cache| cache.borrow_mut().recent.clear());
    assert!(compiled(*numbers.last().expect("a number")).is_ok());
    // A pattern the thread dropped is compiled again from its text.
    COMPILED.with(|cache| *cache.borrow_mut() = Compiled::default());
    assert!(compiled(numbers[0]).expect("recompiles").is_match("a"));
    // Another thread compiles its own program for the same number.
    let first = numbers[0];
    let matched = std::thread::spawn(move || compiled(first).expect("compiles").is_match("a"))
        .join()
        .expect("the thread ends");
    assert!(matched);
}

#[test]
fn replacement_expands_group_references_as_the_regex_crate_does() {
    let pattern = r"(?P<word>\w+)@(\w+)";
    let regex = Regex::new(pattern).unwrap();
    let a = number(pattern);
    let text = "a@b, c@d and e@f@g";
    for replacement in [
        "",
        "x",
        "$1",
        "$2-$1",
        "${2}x",
        "$2x",
        "$word",
        "${word}!",
        "$$",
        "$$1",
        "$",
        "a$",
        "${",
        "${1",
        "$9",
        "${9}",
        "$nope",
        "${+1}",
        "$-",
        "${}",
        "$1$1$1",
        "\u{e9}$1\u{e9}",
    ] {
        for all in [false, true] {
            let name = if all {
                "regex::__aura_replace_all"
            } else {
                "regex::__aura_replace"
            };
            let expected = if all {
                regex.replace_all(text, replacement)
            } else {
                regex.replace(text, replacement)
            };
            let found =
                evaluate_regex_builtin(name, a, text, RegexArgument::Text(replacement)).unwrap();
            assert_eq!(
                text_of(&found),
                expected.as_ref(),
                "{replacement:?} all={all}"
            );
        }
    }
    let empty = number("x*");
    let found = evaluate_regex_builtin(
        "regex::__aura_replace_all",
        empty,
        "abc",
        RegexArgument::Text("-"),
    )
    .unwrap();
    assert_eq!(
        text_of(&found),
        Regex::new("x*").unwrap().replace_all("abc", "-").as_ref()
    );
}

fn text_of(value: &Value) -> String {
    text(value)
}

#[test]
fn a_large_replacement_over_many_matches_stops_at_the_limit() {
    // 100000 matches of a 50000-byte replacement would be 5 GB.
    let a = number("a");
    let source = "a".repeat(100_000);
    let replacement = "b".repeat(50_000);
    let error = evaluate_regex_builtin(
        "regex::__aura_replace_all",
        a,
        &source,
        RegexArgument::Text(&replacement),
    )
    .expect_err("over the string limit");
    assert_eq!(error.code.as_str(), "AU4005");
    // Group references count toward the limit too.
    let group = number("(a)");
    let replacement = "$1".repeat(40_000);
    let error = evaluate_regex_builtin(
        "regex::__aura_replace_all",
        group,
        &source,
        RegexArgument::Text(&replacement),
    )
    .expect_err("over the string limit");
    assert_eq!(error.code.as_str(), "AU4005");
}

#[test]
fn the_pattern_table_is_bounded() {
    let mut table = PatternTable::default();
    assert_eq!(table.number("a", 2, 4), Ok(0));
    assert_eq!(table.number("a", 2, 4), Ok(0));
    assert_eq!(table.number("bc", 2, 4), Ok(1));
    assert!(table.number("d", 2, 4).unwrap_err().contains("more than 2"));
    let mut table = PatternTable::default();
    assert_eq!(table.number("abc", 8, 4), Ok(0));
    assert!(table.number("de", 8, 4).is_err());
    assert_eq!(table.number("d", 8, 4), Ok(1));
}

#[test]
fn escape_refuses_a_result_over_the_string_limit() {
    let dots = ".".repeat(MAX_STRING_BYTES / 2 + 1);
    let error =
        host("regex::__aura_escape", vec![Value::string(dots)]).expect_err("over the string limit");
    assert_eq!(error.code.as_str(), "AU4005");
}

#[test]
fn projected_matches_reject_invalid_scalar_offsets_before_iteration() {
    for (start, end) in [(-1, 2), (2, 1), (0, 4)] {
        let error = super::check_match_offsets(start, end, 3).unwrap_err();
        assert_eq!(error.code, "AU4009");
    }
    super::check_match_offsets(3, 3, 3).unwrap();
    let positions = call("regex::__aura_matches", &["", "é🚀"]).unwrap();
    assert_eq!(items(&positions), int_values(&[0, 0, 1, 1, 2, 2]));
}

#[test]
fn ascii_character_runs_agree_with_regex_on_every_short_input() {
    for pattern in [
        r"\d+",
        r"[\p{L}_]{2,4}",
        r"\s",
        r"(?i:[a-z]+)",
        r"\W{2,}",
        r"[,;]\s*",
        r"(?P<left>x+)([x1]?)",
        r"[a-z][0-9]{0,2}",
        r"(?-u:[x0]+)",
        r".+",
        r"(?s:.)",
        r"([a-z]){2}",
        r"[é-ê]+",
    ] {
        let program = compiled(number(pattern)).unwrap();
        let regex = Regex::new(pattern).unwrap();
        for code in 0..4096 {
            let mut input = String::new();
            let mut n = code;
            for _ in 0..5 {
                input.push([',', '1', 'x', 'A', ' ', '\n', ';', '\0'][n & 7]);
                n >>= 3;
            }
            let expected: Vec<_> = regex.find_iter(&input).map(|m| m.range()).collect();
            let runs = program.runs(&input).unwrap_or_else(|| panic!("{pattern}"));
            assert_eq!(runs.collect::<Vec<_>>(), expected, "{pattern} on {input:?}");
        }
        let ascii: String = (0u8..=127).map(char::from).collect();
        let expected: Vec<_> = regex.find_iter(&ascii).map(|m| m.range()).collect();
        assert_eq!(program.runs(&ascii).unwrap().collect::<Vec<_>>(), expected);
        assert_eq!(program.count_in(&ascii), expected.len());
        assert!(program.runs("xñx").is_none());
        assert_eq!(program.count_in("xñx"), regex.find_iter("xñx").count());
    }
}

#[test]
fn ascii_character_runs_decline_empty_lazy_anchored_and_multi_byte_repeats() {
    for pattern in [
        r"a*",
        r"a+?",
        r"^a",
        r"\b\w+",
        r"(xy)+",
        r"ab+",
        r"\p{L}*\d+",
        r".\s*?",
        r"a|bc",
    ] {
        let program = compiled(number(pattern)).unwrap();
        assert!(program.runs("ab xyy").is_none(), "{pattern}");
    }
    for (pattern, input) in [
        (r"\d+", "123:٤١:"),
        (r"\w+", "abc☃d"),
        (r"[,;]\s*", ";  xy,  ;"),
        (r"\S+", ""),
        (r"a*", "aba"),
        (r"[^x]+", "x\nxx;"),
        (r"\d{2,3}", "1 123456 1"),
        (r"[a-z][0-9]?", "aba01"),
    ] {
        let re = Regex::new(pattern).unwrap();
        let split = call("regex::__aura_split", &[pattern, input]).unwrap();
        assert_eq!(texts(&split), re.split(input).collect::<Vec<_>>());
        let matches = call("regex::__aura_matches", &[pattern, input]).unwrap();
        let spans: Vec<_> = re
            .find_iter(input)
            .flat_map(|m| [m.start(), m.end()])
            .map(|i| Value::Int(IntegerValue::from_i64(input[..i].chars().count() as i64)))
            .collect();
        assert_eq!(items(&matches), spans);
    }
}

#[test]
fn regex_split_lengths_count_scalars_including_empty_pieces() {
    for (pattern, input) in [
        (r"[a-z]+", "a1abc45d"),
        (r"[,;]\s*", "猫☀, a; 🍀"),
        (r"[,:]+", "a,::,b"),
        (r",", ",é,,猫,"),
        (r",", "🚀π"),
        (r"\d+", ""),
        (r"", "a🍀"),
        (r"a*", "abaa"),
    ] {
        let split = call("regex::__aura_split", &[pattern, input]).unwrap();
        let expected = texts(&split)
            .iter()
            .map(|part| Value::Int(IntegerValue::from_i64(part.chars().count() as i64)))
            .collect::<Vec<_>>();
        let lengths = call("regex::__aura_split_lengths", &[pattern, input]).unwrap();
        assert!(!expected.is_empty());
        assert_eq!(items(&lengths), expected, "{pattern:?} on {input:?}");
    }
}

#[test]
fn captures_of_separated_runs_agree_with_regex() {
    for pattern in [
        r"(?P<key>[a-z]+)=(\d+)",
        r"([a-z]+)@([a-z]+)\.example",
        r"(?P<word>\w+)@(\w+)",
        r"(x+)=(a+)",
        r"([ab]+)::([xy]+)::([01]+)!",
        r"([ab]{2,})=\d+:(\w+)",
        r"(?i:(\p{L}+))=(\d+)",
        r"(?-u:([ab]+)=([0-9]+))",
    ] {
        let program = compiled(number(pattern)).unwrap();
        let regex = Regex::new(pattern).unwrap();
        let check = |text: &str| {
            let mut ranges = program
                .capture_runs(text)
                .unwrap_or_else(|| panic!("{pattern}"));
            for groups in regex.captures_iter(text) {
                let found = ranges
                    .next()
                    .unwrap_or_else(|| panic!("{pattern} on {text:?}"));
                assert_eq!(found.range(), groups.get(0).unwrap().range());
                assert_eq!(found.len(), groups.len());
                for i in 0..=groups.len() {
                    assert_eq!(
                        found.get(i),
                        groups.get(i).map(|m| m.as_str()),
                        "{pattern} on {text:?}"
                    );
                }
            }
            assert!(ranges.next().is_none(), "{pattern} on {text:?}");
        };
        for text in [
            "",
            "@",
            "ab=12:xy a=4 ab=42:y2 ab=1234:0",
            "a@b@c d@e",
            "a@b@c.examplef@g.example x@aa.bad",
            "ab::y::10!bbb::xy::0!",
            "B=1 a=2 b=33",
            "x=axa=axxx=aa",
            "x=11:a xxx=11:zz",
        ] {
            check(text);
        }
        for mut n in 0..4096 {
            let text: String = (0..6)
                .map(|_| {
                    let c = ['x', 'a', '=', '1'][n & 3];
                    n >>= 2;
                    c
                })
                .collect();
            check(&text);
        }
        assert!(program.capture_runs("abc=１２").is_none());
    }
}

#[test]
fn capture_runs_fall_back_on_ambiguous_boundaries_empty_and_nested_groups() {
    for pattern in [
        r"(a*)=(a+)",
        r"(a+?)=(x+)",
        r"(a+)=(x*)",
        r"^(a+)=(x+)",
        r"([a=]+)=(x+)",
        r"(a+)=([a=]+)!",
        r"(a+)=(x+)x",
        r"((a)+)=(x+)",
        r"(a)+(x+)",
        r"(a){2,}=(x+)",
        r"(a{1,3})=(b+)",
        r"([a-z]+)=(\w+)\b",
        r"(a+)(x+)",
        r"(a+)=(b+)|(x+)=(x+)",
        r"(a+)=(b+)(?:=x)?",
        r"(a+)=(x+)=(a+)=(x+)=(a+)=(x+)=(a+)=(x+)=(a+)",
    ] {
        let program = compiled(number(pattern)).unwrap();
        assert!(program.capture_runs("aaa=xaa").is_none(), "{pattern}");
    }
}

#[test]
fn separated_runs_keep_the_same_capture_values_replacements_and_limits() {
    let pattern = r"(?P<first>[a-z]+)@([a-z]+)\.example";
    let regex = Regex::new(pattern).unwrap();
    let id = number(pattern);
    let program = compiled(id).unwrap();
    let text = "ab@c.example z@k@w.examplea@b.example";
    let groups =
        evaluate_regex_builtin("regex::__aura_captures", id, text, RegexArgument::None).unwrap();
    let expected: Vec<_> = ["ab@c.example", "ab", "c", "y", "y", "y"]
        .into_iter()
        .map(Value::string)
        .collect();
    assert_eq!(items(&groups), expected);
    for text in [text, "abc", "x@b.exampleéa@y.example"] {
        for replacement in [
            "$0/$1/$2",
            "${first} $$ $2x $first",
            "$2/$1",
            "${+1}$",
            "",
            "$99$",
            "λ",
        ] {
            assert_eq!(
                bounded_replace(&program, text, replacement, true).unwrap(),
                regex.replace_all(text, replacement)
            );
            assert_eq!(
                bounded_replace(&program, text, replacement, false).unwrap(),
                regex.replace(text, replacement)
            );
        }
    }
    crate::builtin_limit::with_allowance(256, || {
        assert!(program.capture_runs(text).is_none());
        Ok(())
    })
    .unwrap();
    assert!(program.capture_runs(text).is_some());
}

#[test]
fn replacement_lengths_match_expansion_and_enforce_the_byte_limit() {
    for (pattern, text) in [
        (
            r"(?P<a>[a-z]+)@([a-z]+)\.example",
            "甲 a@b.example c@de.example π",
        ),
        (r"(?P<a>\w+)(?:/(\w+))?", "猫/☀ x/🍀 é𐐀 z/β"),
        (r"x*", "a🙂xe\u{301}"),
        ("", ""),
        ("absent", "🙂🚩"),
    ] {
        let id = number(pattern);
        let regex = Regex::new(pattern).unwrap();
        for replacement in ["", "$0", "${a}$$$2!", "$2/$1", "$", "$nope", "𝄞${0}é"] {
            for all in [false, true] {
                let expected = if all {
                    regex.replace_all(text, replacement)
                } else {
                    regex.replace(text, replacement)
                };
                assert_eq!(
                    regex_replacement_length(id, text, replacement, all).unwrap(),
                    expected.chars().count() as i64,
                    "{pattern:?} {text:?} {replacement:?} {all}"
                );
            }
        }
    }

    let block = "🚩".repeat(1024);
    let exact = "x".repeat(MAX_STRING_BYTES / block.len());
    let pattern = number("x");
    assert_eq!(
        regex_replacement_length(pattern, &exact, &block, true).unwrap(),
        (MAX_STRING_BYTES / 4) as i64
    );
    let error = regex_replacement_length(pattern, &(exact + "a"), &block, true).unwrap_err();
    assert_eq!(error, replacement_too_long());
    assert!(regex_replacement_length(-1, "bad", "", false).is_err());
}

#[test]
fn regex_text_lists_keep_their_payloads_without_value_tags() {
    for operation in [
        "regex::__aura_find_all",
        "regex::__aura_split",
        "regex::__aura_captures",
    ] {
        for text in ["foo:a", "", "🚩a🍀ab"] {
            let Value::Vec(list) = call(operation, &["(a)(b)?", text]).unwrap() else {
                panic!("expected a string list");
            };
            assert!(matches!(list.elements, ListElements::Texts(_)));
        }
    }
}
