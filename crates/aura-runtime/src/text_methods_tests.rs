use super::{
    change_case_checked, chars, chr, evaluate_bytes_search, evaluate_text_method,
    is_bytes_search_builtin, join_checked, literal_replace_table, ord, replace_checked,
    replace_from_table, replace_view, MAX_STRING_BYTES,
};
use crate::runtime_value::Value;

#[test]
fn unknown_methods_fail_and_empty_text_repeats_to_empty() {
    let error = evaluate_text_method("shout", "x", None, 0).expect_err("no such method");
    assert!(error.message.contains("unknown text method `str.shout`"));
    let repeated = evaluate_text_method("repeat", "", None, 3).expect("repeat succeeds");
    assert_eq!(repeated, Value::string(""));
}

#[test]
fn byte_searches_answer_like_their_str_forms() {
    assert!(is_bytes_search_builtin("bytes::find"));
    assert!(!is_bytes_search_builtin("bytes::len"));
    assert_eq!(
        evaluate_bytes_search("bytes::starts_with", b"abc", b"ab"),
        Value::Bool(true)
    );
    assert_eq!(
        evaluate_bytes_search("bytes::ends_with", b"abc", b"ab"),
        Value::Bool(false)
    );
}

#[test]
fn characters_convert_between_strings_and_scalar_values() {
    let listed = evaluate_text_method("chars", "aé😀", None, 0).expect("chars succeeds");
    let Value::Vec(listed) = listed else {
        panic!("chars returns a list");
    };
    assert_eq!(
        listed.elements,
        vec![Value::string("a"), Value::string("é"), Value::string("😀")]
    );
    assert_eq!(ord("A").expect("one character"), 65);
    assert_eq!(ord("😀").expect("one character"), 128_512);
    for text in ["", "ab"] {
        let error = ord(text).expect_err("not one character");
        assert_eq!(error.code, "AU4003");
    }
    assert_eq!(chr(233).expect("a scalar value"), Value::string("é"));
    for code in [-1, 0xD800, 0xDFFF, 0x11_0000, i64::MAX] {
        let error = chr(code).expect_err("not a scalar value");
        assert!(error.message.contains(&code.to_string()));
    }
}

#[test]
fn indexed_characters_use_inline_text_storage() {
    for (source, ascii, index, expected) in [("abc", true, -1, "c"), ("a😀z", false, 1, "😀")] {
        let Value::String(character) = super::char_at(source, ascii, index).unwrap() else {
            panic!("indexing a string yields a string");
        };
        assert_eq!(character.as_str(), expected);
        assert_eq!(character.capacity(), crate::text::INLINE_CAPACITY);
    }
}

#[test]
fn char_at_counts_characters_from_either_end() {
    for (text, ascii) in [("héllo", false), ("hello", true), ("hello", false)] {
        let first = super::char_at(text, ascii, 0).expect("index 0");
        assert_eq!(first, Value::string("h"));
        let last = super::char_at(text, ascii, -1).expect("index -1");
        assert_eq!(last, Value::string("o"));
        let second = super::char_at(text, ascii, -4).expect("index -4");
        assert_eq!(
            second,
            Value::string(text.chars().nth(1).unwrap().to_string())
        );
        for index in [5, -6, i64::MAX, i64::MIN] {
            let error = super::char_at(text, ascii, index).expect_err("out of range");
            assert_eq!(error.code, "AU4003");
            assert_eq!(
                error.message,
                format!("str index {index} is out of range for a string of 5 characters")
            );
        }
    }
    assert_eq!(
        evaluate_text_method("char_at", "日本語", None, 1).expect("char_at succeeds"),
        Value::string("本")
    );
    let empty = super::char_at("", true, 0).expect_err("empty text has no character");
    assert!(empty.message.contains("a string of 0 characters"));
}

#[test]
fn join_replace_and_case_changes_stop_at_the_string_limit() {
    use crate::runtime_value::MAX_STRING_BYTES;
    assert_eq!(join_checked(&["a", "b", "c"], ", ").unwrap(), "a, b, c");
    assert_eq!(join_checked::<&str>(&[], ", ").unwrap(), "");
    // 1000 parts joined by a 70000-byte separator is about 70 MB.
    let separator = "s".repeat(70_000);
    let parts = vec!["x"; 1000];
    assert_eq!(join_checked(&parts, &separator).unwrap_err().code, "AU4005");

    for (text, from, to) in [
        ("a.b.c", ".", "--"),
        ("abc", "", "-"),
        ("aaaa", "aa", "b"),
        ("été", "t", "TT"),
        ("none", "x", "y"),
        ("", "", "z"),
    ] {
        assert_eq!(
            replace_checked(text, from, to).unwrap(),
            text.replace(from, to)
        );
    }
    let wide = "a".repeat(100_000);
    let long = "b".repeat(1_000);
    assert_eq!(
        replace_checked(&wide, "a", &long).unwrap_err().code,
        "AU4005"
    );
    assert_eq!(
        replace_checked(&wide, "", &long).unwrap_err().code,
        "AU4005"
    );
    // The fast bound is not a trap: few real matches still fit.
    let sparse = format!("{}x", "a".repeat(MAX_STRING_BYTES / 2));
    assert_eq!(
        replace_checked(&sparse, "x", "yz").unwrap().len(),
        sparse.len() + 1
    );

    assert_eq!(change_case_checked("Straße", true).unwrap(), "STRASSE");
    assert_eq!(change_case_checked("ΣΑΣ", false).unwrap(), "σας");
    assert_eq!(change_case_checked("MiXed", false).unwrap(), "mixed");
    assert_eq!(change_case_checked("MiXed", true).unwrap(), "MIXED");
    // Each `ß` grows from two bytes to two, `ŉ` from two to three.
    let growing = "ŉ".repeat(MAX_STRING_BYTES / 2);
    assert_eq!(
        change_case_checked(&growing, true).unwrap_err().code,
        "AU4005"
    );
}

#[test]
fn chars_lists_each_scalar() {
    let Value::Vec(list) = chars("aé").unwrap() else {
        panic!("a list");
    };
    assert_eq!(list.elements.len(), 2);
}

#[test]
fn split_once_finds_one_byte_and_longer_separators_alike() {
    let split = |text: &str, separator: &str| match super::split_once(text, separator, false) {
        Ok(Value::Union(union)) => match union.payload.into_value() {
            Value::Unit => None,
            pair => Some(pair.render()),
        },
        other => panic!("expected `(str, str) | None`, found {other:?}"),
    };
    // One ASCII byte, at each end, in the middle, absent, and next to text
    // of more than one byte a character.
    assert_eq!(split("a=b=c", "="), Some("(a, b=c)".to_string()));
    assert_eq!(split("=b", "="), Some("(, b)".to_string()));
    assert_eq!(split("a=", "="), Some("(a, )".to_string()));
    assert_eq!(split("abc", "="), None);
    assert_eq!(split("", "="), None);
    assert_eq!(split("日=本=語", "="), Some("(日, 本=語)".to_string()));
    // A separator of several bytes, or of one character that is not ASCII.
    assert_eq!(split("a::b::c", "::"), Some("(a, b::c)".to_string()));
    assert_eq!(split("日本語", "本"), Some("(日, 語)".to_string()));
    assert_eq!(split("日本語", "é"), None);
    assert!(super::split_once("a", "", false).is_err());
}

#[test]
fn literal_replace_chains_compose_only_whole_bytes_and_keep_the_string_limit() {
    for steps in [
        [("x", "yy"), ("y", "é"), ("x", "unused")],
        [("&", "&amp;"), ("<", "&lt;"), ("x", "&")],
        [("x", "xx"), ("x", "λx"), ("x", "123")],
        [("\0", "!"), ("y", "🦀"), ("x", "?")],
    ] {
        let table = literal_replace_table(&steps).unwrap();
        for mut n in 0..6usize.pow(4) {
            let text: String = (0..4)
                .map(|_| {
                    let c = ['<', 'x', 'y', '&', '\0', 'λ'][n % 6];
                    n /= 6;
                    c
                })
                .collect();
            let expected = steps
                .iter()
                .fold(text.clone(), |s, (from, to)| s.replace(from, to));
            let actual = replace_from_table(&text.clone().into(), &table).unwrap();
            assert_eq!(actual.as_str(), expected, "{steps:?} on {text:?}");
        }
    }
    for from in ["", "ab", "λ"] {
        assert!(literal_replace_table(&[(from, "b"), ("b", "x")]).is_none());
    }
    assert!(literal_replace_table(&[("a", "b"), ("b", "")]).is_none());
    assert!(literal_replace_table(&[("a", "aa"); 9]).is_none());
    let table = literal_replace_table(&[("a", "aa"); 7]).unwrap();
    let text = "a".repeat(MAX_STRING_BYTES / 128 + 1).into();
    assert_eq!(
        replace_from_table(&text, &table).unwrap_err().code,
        "AU4005"
    );
}

#[test]
fn literal_replace_chains_check_the_limit_even_without_a_match() {
    let table = literal_replace_table(&[("a", "a"), ("b", "x")]).unwrap();
    let text = "z".repeat(MAX_STRING_BYTES + 1);
    let reason = super::replaced_len_checked(&text, "a", "a")
        .unwrap_err()
        .code;
    let got = replace_from_table(&text.into(), &table)
        .err()
        .map(|e| e.code);
    assert_eq!(got, Some(reason));
}

#[test]
fn literal_replace_chains_keep_short_outputs_inline() {
    let table = literal_replace_table(&[("x", "é"), ("!", "🌷")]).unwrap();
    for prefix in ["", "a", "漢", "hello"] {
        for n in 0..=34 {
            let input = format!("{prefix}x{}!", "a".repeat(n));
            let expected = input.replace('x', "é").replace('!', "🌷");
            let result = replace_from_table(&input.as_str().into(), &table).unwrap();
            assert_eq!(result.as_str(), expected);
            assert!(!result.is_ascii());
            if expected.len() <= crate::text::INLINE_CAPACITY {
                assert_eq!(result.capacity(), crate::text::INLINE_CAPACITY);
            }
        }
    }
}

#[test]
fn line_and_whitespace_lists_keep_texts_in_order() {
    for (value, expected) in [
        (super::lines("a\r\n\nβ\0\n"), vec!["a", "", "β\0"]),
        (
            super::split_whitespace("\t🌿\u{2002}a\0b  "),
            vec!["🌿", "a\0b"],
        ),
        (super::lines(""), vec![]),
    ] {
        let Value::Vec(list) = value else { panic!() };
        assert_eq!(list.elements.form(), crate::list_elements::ListForm::Texts);
        assert_eq!(
            list.elements.to_vec(),
            expected.into_iter().map(Value::string).collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_table_can_return_an_unchanged_borrowed_view() {
    let table = literal_replace_table(&[("a", "ab"), ("b", "🍎")]).unwrap();
    let input = "   no edits ✨   ".trim();
    assert_eq!(replace_view(input, &table).unwrap(), None);
    let changed = replace_view("  aβ  ".trim(), &table).unwrap().unwrap();
    assert_eq!(changed.as_str(), "a🍎β");
}

#[test]
fn checked_replacements_write_into_the_reserved_join_without_growing_it() {
    use crate::text::Text;
    for changes in [
        [("x", "xy"), ("y", "yes")],
        [("<", "&lt;"), ("&", "🐞")],
        [("x", "xx"), ("x", "yx")],
    ] {
        let table = literal_replace_table(&changes).unwrap();
        for prefix in ["", "head", "ç", "a long prefix that lives on the heap"] {
            for input in ["", "xy", "hello", "x&y<", "🌷x<&", &"x<y🌷&".repeat(300)] {
                let expected = changes
                    .iter()
                    .fold(input.to_owned(), |x, &(from, to)| x.replace(from, to));
                let plan = super::checked_replacement(input, &table).unwrap();
                assert_eq!(plan.len(), expected.len());
                let mut result = Text::from(prefix);
                result.try_reserve(plan.len()).unwrap();
                let ptr = result.as_bytes().as_ptr();
                let capacity = result.capacity();
                plan.write_to(&mut result);
                assert_eq!(result.as_str(), format!("{prefix}{expected}"));
                assert_eq!(result.as_bytes().as_ptr(), ptr);
                assert_eq!(result.capacity(), capacity);
                assert_eq!(result.is_ascii(), result.as_str().is_ascii());
            }
        }
    }
    let table = literal_replace_table(&[("a", "aa"); 7]).unwrap();
    let over = "a".repeat(MAX_STRING_BYTES / 128 + 1);
    assert_eq!(
        super::checked_replacement(&over, &table)
            .err()
            .unwrap()
            .code,
        "AU4005"
    );
}
