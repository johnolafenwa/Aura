use super::Text;

#[test]
fn a_short_inline_word_has_zero_padding_even_after_reuse() {
    let mut text = Text::from("previous bytes");
    for name in ["", "h", "aa", "Π", "g\0", "hi\0\0", "🍀✓", "12345678"] {
        text.clear();
        text.push_str(name);
        for copy in [&text, &text.clone()] {
            let super::Repr::Inline { bytes, .. } = &copy.0 else {
                panic!("expected inline text");
            };
            let mut word = [0; 8];
            word[..name.len()].copy_from_slice(name.as_bytes());
            assert_eq!(super::first_word(bytes), u64::from_le_bytes(word));
            let key = copy.inline_short_bytes().unwrap().packed();
            assert_eq!(
                key,
                super::ShortBytes::of(name.as_bytes()).unwrap().packed()
            );
        }
    }
}

#[test]
fn the_flag_follows_every_change() {
    let mut text = Text::from("abc");
    assert!(text.is_ascii());
    assert_eq!(text.char_len(), 3);
    text.push('é');
    assert!(!text.is_ascii());
    assert_eq!(text.char_len(), 4);
    assert_eq!(text.slice(0..2), Text::from("ab"));
    assert!(text.slice(0..2).is_ascii());
    text.clear();
    assert!(text.is_ascii());
    text.push_str("ü");
    assert!(!text.is_ascii());
    let mut joined = Text::new();
    joined.push_text(&Text::from("x"));
    assert!(joined.is_ascii());
    joined.push_text(&Text::from("ß"));
    assert!(!joined.is_ascii());
    assert_eq!(String::from(joined.clone()), "xß");
    assert_eq!(format!("{joined:?} {joined}"), "\"xß\" xß");
    assert_eq!(['a', 'b'].into_iter().collect::<Text>(), "ab");
    assert_eq!(Text::from('z'), Text::from(&"z".to_string()));
}

#[test]
fn a_short_text_stays_inline_until_it_outgrows_the_value() {
    assert_eq!(std::mem::size_of::<Text>(), 32);
    let mut text = Text::from("x".repeat(super::INLINE_CAPACITY).as_str());
    assert_eq!(text.capacity(), super::INLINE_CAPACITY);
    text.reserve(0);
    assert_eq!(text.capacity(), super::INLINE_CAPACITY);
    text.push('y');
    assert!(text.capacity() > super::INLINE_CAPACITY);
    assert_eq!(text.len(), super::INLINE_CAPACITY + 1);
    assert!(text.ends_with("xy"));
    // A copy of a short heap text, or a short part of one, is inline again.
    let long = Text::from("abcdefghij".repeat(4));
    let part = long.slice(2..5);
    assert_eq!(
        (part.as_str(), part.capacity()),
        ("cde", super::INLINE_CAPACITY)
    );
    let short = Text::from(String::from("hi"));
    assert_eq!(short.clone().capacity(), super::INLINE_CAPACITY);
    assert_eq!(short.clone().into_string(), "hi");
    let mut grown = Text::new();
    grown
        .try_reserve(100)
        .expect("a small reservation succeeds");
    assert!(grown.capacity() >= 100);
    grown.push_str("é");
    assert!(!grown.is_ascii());
    grown.clear();
    assert!(grown.is_ascii() && grown.is_empty());
    let mut inline = Text::from("ab");
    inline.clear();
    assert_eq!((inline.as_str(), inline.is_ascii()), ("", true));
    assert_eq!(Text::from('é').char_len(), 1);
    assert_eq!(Text::default(), "");
}

#[test]
fn an_append_within_capacity_needs_the_room_already_there() {
    let mut inline = Text::from("ab");
    assert!(inline.push_within_capacity("cd", true));
    assert_eq!(inline, "abcd");
    let filler = "x".repeat(super::INLINE_CAPACITY);
    assert!(!inline.push_within_capacity(&filler, true));
    assert_eq!(
        (inline.as_str(), inline.capacity()),
        ("abcd", super::INLINE_CAPACITY)
    );

    let mut heap = Text::new();
    heap.try_reserve(40).expect("a small reservation succeeds");
    let room = heap.capacity();
    assert!(heap.push_within_capacity("é", false));
    assert!(!heap.is_ascii());
    let rest = "y".repeat(room - heap.len());
    assert!(heap.push_within_capacity(&rest, true));
    assert!(!heap.push_within_capacity("z", true));
    assert_eq!((heap.len(), heap.capacity()), (room, room));
    // Growing appends where the room ran out.
    heap.try_push_with("z", true)
        .expect("a small append succeeds");
    assert!(heap.capacity() > room && heap.ends_with("yz"));
}

#[test]
#[allow(clippy::cmp_owned)]
fn a_text_converts_compares_and_formats_as_its_bytes() {
    use std::collections::HashSet;
    let owned = String::from("path/name");
    let text = Text::from(&owned);
    assert!(text == owned && text == "path/name" && text == *"path/name");
    let path: &std::path::Path = text.as_ref();
    assert_eq!(path, std::path::Path::new("path/name"));
    let os: &std::ffi::OsStr = text.as_ref();
    assert_eq!(os, "path/name");
    let bytes: &[u8] = text.as_ref();
    assert_eq!(bytes, b"path/name");
    assert_eq!(AsRef::<str>::as_ref(&text), "path/name");
    let borrowed: &str = std::borrow::Borrow::borrow(&text);
    assert_eq!(borrowed, "path/name");
    assert_eq!(format!("{text:?} {text}"), "\"path/name\" path/name");
    assert!(Text::from("a") < Text::from("b"));
    assert_eq!(
        Text::from("b").partial_cmp(&Text::from("a")),
        Some(std::cmp::Ordering::Greater)
    );
    let set: HashSet<Text> = ["x", "x", "y"].into_iter().map(Text::from).collect();
    assert!(set.contains("x") && set.len() == 2);
    let collected: Text = "héllo".chars().collect();
    assert_eq!((collected.char_len(), collected.is_ascii()), (5, false));
    assert_eq!(String::from(Text::from("é")), "é");
    let mut pushed = Text::from("a");
    pushed.push('é');
    pushed.push_text(&Text::from("b"));
    pushed.reserve(64);
    assert_eq!(pushed.as_str(), "aéb");
    assert!(!pushed.is_ascii() && pushed.capacity() >= 64);
}

#[test]
fn joined_and_case_mapped_texts_keep_their_flag_and_stay_inline_when_short() {
    let short = Text::concat(&Text::from("ab"), &Text::from("cd"));
    assert_eq!(
        (short.as_str(), short.is_ascii(), short.capacity()),
        ("abcd", true, super::INLINE_CAPACITY)
    );
    let long = Text::concat(&Text::from("x".repeat(20)), &Text::from("é".repeat(10)));
    assert_eq!(long.len(), 40);
    assert!(!long.is_ascii());
    assert_eq!(long.char_len(), 30);
    let upper = Text::from("MiXeD").map_ascii(u8::to_ascii_lowercase);
    assert_eq!(upper.as_deref(), Some("mixed"));
    let wide = Text::from("a".repeat(40)).map_ascii(u8::to_ascii_uppercase);
    assert_eq!(wide.map(Text::into_string), Some("A".repeat(40)));
    assert!(Text::from("é").map_ascii(u8::to_ascii_uppercase).is_none());
}

#[test]
fn a_text_made_from_a_slice_knows_its_flag_wherever_a_wide_byte_lies() {
    // Every length the value holds in itself, with the one wide scalar at
    // every place it can take: the flag is found in the copy, a word at a
    // time, and the last word overlaps the one before it.
    for len in 0..=super::INLINE_CAPACITY + 3 {
        let plain = "a".repeat(len);
        let text = Text::from(plain.as_str());
        assert_eq!((text.as_str(), text.is_ascii()), (plain.as_str(), true));
        for at in 0..len.saturating_sub(1) {
            let mut wide = "a".repeat(at);
            wide.push('é');
            wide.push_str(&"a".repeat(len - at - 2));
            assert_eq!(wide.len(), len);
            let text = Text::from(wide.as_str());
            assert_eq!((text.as_str(), text.is_ascii()), (wide.as_str(), false));
        }
    }
    // A zero byte is ASCII and is not taken for the unused storage.
    let zero = Text::from("\0\0");
    assert_eq!((zero.len(), zero.is_ascii()), (2, true));
}

#[test]
fn a_text_made_from_bytes_is_checked_once_and_refuses_what_is_not_utf8() {
    for len in [0, 1, 7, 8, 9, 28, 29, 30, 64] {
        let plain = "b".repeat(len);
        let text = Text::from_utf8(plain.as_bytes()).expect("ASCII is UTF-8");
        assert_eq!((text.as_str(), text.is_ascii()), (plain.as_str(), true));
        if len >= 2 {
            let mut wide = "b".repeat(len - 2);
            wide.push('é');
            let text = Text::from_utf8(wide.as_bytes()).expect("the scalar is whole");
            assert_eq!((text.as_str(), text.is_ascii()), (wide.as_str(), false));
            // Half a scalar is no text, short or long.
            assert!(Text::from_utf8(&wide.as_bytes()[..len - 1]).is_none());
        }
    }
    assert!(Text::from_utf8(&[0xff]).is_none());
}

#[test]
fn texts_of_every_short_length_are_copied_whole() {
    let source: String = (0..80_u8).map(|byte| char::from(b'!' + byte)).collect();
    for len in 0..=source.len() {
        let part = &source[..len];
        // Into a zeroed array past the part's end, as the inline copies are.
        let mut copy = [0_u8; 81];
        // SAFETY: the array has room for the part.
        unsafe { super::copy_bytes(part.as_bytes(), copy.as_mut_ptr().add(1)) };
        assert_eq!(&copy[1..=len], part.as_bytes(), "{len}");
        assert!(copy[0] == 0 && copy[len + 1..].iter().all(|byte| *byte == 0));
        assert_eq!(Text::from(part), part);
        assert_eq!(Text::from_utf8(part.as_bytes()).unwrap(), part);
        for start in [0, 1, 7, 16, 28, 29, 40] {
            let mut text = Text::from(&source[..start.min(source.len())]);
            text.push_str(part);
            assert_eq!(String::from(text), format!("{}{part}", &source[..start]));
        }
    }
}

#[test]
fn a_short_text_matches_the_word_of_exactly_its_own_bytes() {
    let source = "abcdefghijk";
    // Texts left with stale bytes past their end, and short texts kept on
    // the heap, compare by their bytes alone.
    let mut stale = Text::from("abcdefgh");
    stale.clear();
    stale.push_str("ab");
    let mut heap = Text::from("");
    heap.reserve(40);
    heap.push_str("ab");
    assert!(heap.capacity() > super::INLINE_CAPACITY);
    for len in 0..=source.len() {
        let key = Text::from(&source[..len]);
        let short = key.short_bytes();
        assert_eq!(short.is_some(), len <= 8, "{len}");
        let Some(short) = short else {
            continue;
        };
        for other_len in 0..=source.len() {
            let other = Text::from(&source[..other_len]);
            assert_eq!(
                other.has_short_bytes(short),
                other_len == len,
                "{len} {other_len}"
            );
            let mut changed = String::from(&source[..other_len]);
            if other_len > 0 {
                changed.replace_range(other_len - 1.., "z");
                assert!(!Text::from(changed.as_str()).has_short_bytes(short));
            }
        }
        assert_eq!(stale.has_short_bytes(short), len == 2, "{len}");
        assert_eq!(heap.has_short_bytes(short), len == 2, "{len}");
        assert_eq!(stale.short_bytes() == Some(short), len == 2);
        assert_eq!(heap.short_bytes() == Some(short), len == 2);
    }
}

#[test]
fn inline_short_words_leave_texts_on_the_heap_to_the_caller() {
    let mut heap = Text::from("");
    heap.reserve(40);
    heap.push_str("ab");
    let mut stale = Text::from("abcdefgh");
    stale.clear();
    stale.push_str("ab");
    let key = Text::from("ab");
    let short = key.inline_short_bytes().expect("an inline short text");
    assert_eq!(key.short_bytes(), Some(short));
    assert_eq!(stale.inline_short_bytes(), Some(short));
    assert_eq!(heap.inline_short_bytes(), None);
    assert_eq!(Text::from("abcdefghi").inline_short_bytes(), None);
    assert_eq!(stale.inline_has_short_bytes(short), Some(true));
    assert_eq!(Text::from("ac").inline_has_short_bytes(short), Some(false));
    assert_eq!(Text::from("abc").inline_has_short_bytes(short), Some(false));
    assert_eq!(heap.inline_has_short_bytes(short), None);
}

#[test]
fn short_texts_of_every_length_are_copied_whole() {
    let source = "abcdefghijklmnopqrstuvwxyz0123456789";
    for len in 0..=source.len() {
        let text = &source[..len];
        for built in [
            Text::from(text),
            Text::from_utf8(text.as_bytes()).expect("ASCII is UTF-8"),
            Text::from_str_with(text, true),
        ] {
            assert_eq!(built.as_str(), text);
            assert_eq!(built.len(), len);
            assert!(built.is_ascii());
            assert_eq!(built, Text::from(text.to_string()));
        }
    }
    // A short text with a byte past ASCII keeps its flag.
    for text in [
        "é",
        "aé",
        "abcé",
        "abcdefgé",
        "abcdefghijklmnoé",
        "abcdefghijklmnopqrstuvwxyzé",
    ] {
        let built = Text::from(text);
        assert_eq!(built.as_str(), text);
        assert!(!built.is_ascii());
        assert_eq!(Text::from_utf8(text.as_bytes()).as_ref(), Some(&built));
    }
}

#[test]
fn a_borrowed_ascii_word_changes_only_letters_in_either_direction() {
    for len in 0..=8 {
        for pos in 0..len.max(1) {
            for b in 0..=255u8 {
                let mut data = *b"zA!b_09D";
                data[pos] = b;
                let bytes = &data[..len];
                for upper in [false, true] {
                    let text = Text::short_ascii_case(bytes, upper);
                    if !bytes.is_ascii() {
                        assert!(text.is_none());
                        continue;
                    }
                    let text = text.unwrap();
                    let expected = if upper {
                        bytes.to_ascii_uppercase()
                    } else {
                        bytes.to_ascii_lowercase()
                    };
                    assert_eq!(text.as_bytes(), expected);
                    assert!(text.is_ascii());
                }
            }
        }
    }
    assert!(Text::short_ascii_case(b"ninechars", false).is_none());
    assert!(Text::short_ascii_case("ßŵİ".as_bytes(), true).is_none());
}
