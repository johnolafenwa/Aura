use super::*;

fn host(name: &str, args: Vec<Value>) -> Result<Value> {
    crate::runtime_value::host_builtins::host_builtin_function(name).expect("a tz host builtin")(
        args, None,
    )
}

fn int(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn as_int(value: &Value) -> i64 {
    match value {
        Value::Int(v) => v.as_i128().unwrap() as i64,
        other => panic!("expected int, got {other:?}"),
    }
}

fn as_bool(value: &Value) -> bool {
    match value {
        Value::Bool(v) => *v,
        other => panic!("expected bool, got {other:?}"),
    }
}

fn as_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.to_string(),
        other => panic!("expected str, got {other:?}"),
    }
}

fn as_tuple(value: Value) -> Vec<Value> {
    match value {
        Value::Tuple(tuple) => tuple.elements,
        other => panic!("expected tuple, got {other:?}"),
    }
}

fn lookup(name: &str) -> i64 {
    as_int(&host("tz::__aura_lookup", vec![Value::string(name)]).expect("lookup returns"))
}

#[allow(clippy::too_many_arguments)]
fn resolve(
    zone_id: i64,
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanos: i64,
    mode: i64,
) -> (i64, i64, i64, i64, bool, String) {
    let items = as_tuple(
        host(
            "tz::__aura_resolve",
            vec![
                int(zone_id),
                int(year),
                int(month),
                int(day),
                int(hour),
                int(minute),
                int(second),
                int(nanos),
                int(mode),
            ],
        )
        .expect("resolve returns"),
    );
    (
        as_int(&items[0]),
        as_int(&items[1]),
        as_int(&items[2]),
        as_int(&items[3]),
        as_bool(&items[4]),
        as_str(&items[5]),
    )
}

fn parse(zone_id: i64, text: &str, pattern: &str, mode: i64) -> (i64, i64, i64, i64, bool, String) {
    let items = as_tuple(
        host(
            "tz::__aura_parse",
            vec![
                int(zone_id),
                Value::string(text),
                Value::string(pattern),
                int(mode),
            ],
        )
        .expect("parse returns"),
    );
    (
        as_int(&items[0]),
        as_int(&items[1]),
        as_int(&items[2]),
        as_int(&items[3]),
        as_bool(&items[4]),
        as_str(&items[5]),
    )
}

fn format_zone(zone_id: i64, seconds: i64, nanos: i64, pattern: &str) -> (bool, String) {
    let items = as_tuple(
        host(
            "tz::__aura_format",
            vec![
                int(zone_id),
                int(seconds),
                int(nanos),
                Value::string(pattern),
            ],
        )
        .expect("format returns"),
    );
    (as_bool(&items[0]), as_str(&items[1]))
}

#[test]
fn iana_lookup_local_utc_and_available() {
    assert_eq!(lookup("UTC"), 0);
    assert_eq!(
        as_str(&host("tz::__aura_name", vec![int(0)]).expect("name")),
        "UTC"
    );

    let london = lookup("Europe/London");
    assert!(london > 0);
    assert_eq!(lookup("Europe/London"), london);
    assert_eq!(
        as_str(&host("tz::__aura_name", vec![int(london)]).expect("name")),
        "Europe/London"
    );

    let ny = lookup("America/New_York");
    assert!(ny > 0 && ny != london);
    let tokyo = lookup("Asia/Tokyo");
    assert!(tokyo > 0 && tokyo != ny);

    assert_eq!(lookup("Mars/Olympus"), -1);
    assert_eq!(lookup(""), -1);

    let local_id = as_int(&host("tz::__aura_local", vec![int(0)]).expect("local returns"));
    assert!(local_id >= 0);
    let local_name = as_str(&host("tz::__aura_name", vec![int(local_id)]).expect("local name"));
    assert!(!local_name.is_empty());

    let avail = host("tz::__aura_available", vec![int(0)]).expect("available returns");
    let Value::Vec(list) = avail else {
        panic!("expected list[str]");
    };
    let names: Vec<String> = list.elements.iter().map(|v| as_str(&v)).collect();
    assert!(names.len() > 300);
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(names.binary_search(&"Europe/London".to_string()).is_ok());
    assert!(names.binary_search(&"America/New_York".to_string()).is_ok());
    assert!(names.binary_search(&"Asia/Tokyo".to_string()).is_ok());
}

#[test]
fn resolve_system_zone_handles_named_and_unnamed_zones() {
    let utc_id = resolve_system_zone(jiff::tz::TimeZone::UTC).expect("UTC is named");
    assert_eq!(utc_id, 0);

    let named = jiff::tz::db().get("Asia/Tokyo").expect("Asia/Tokyo exists");
    let tokyo_id = resolve_system_zone(named).expect("named zone resolves");
    assert_eq!(tokyo_id, lookup("Asia/Tokyo"));

    // A fixed-offset TimeZone has no IANA name.
    let fixed = jiff::tz::TimeZone::fixed(jiff::tz::offset(2));
    let _ = resolve_system_zone(fixed);
}

#[test]
fn offset_info_abbreviations_dst_and_iso_strings_across_zones() {
    let london = lookup("Europe/London");
    let ny = lookup("America/New_York");
    let tokyo = lookup("Asia/Tokyo");

    // 2026-01-15T12:00:00Z (winter)
    let winter = 1_768_478_400;
    // 2026-07-01T11:00:00Z (summer)
    let summer = 1_782_903_600;

    let info_london_w = as_tuple(
        host(
            "tz::__aura_offset_info",
            vec![int(london), int(winter), int(0)],
        )
        .unwrap(),
    );
    assert_eq!(as_int(&info_london_w[0]), 0);
    assert!(!as_bool(&info_london_w[1]));
    assert_eq!(as_str(&info_london_w[2]), "GMT");

    let info_london_s = as_tuple(
        host(
            "tz::__aura_offset_info",
            vec![int(london), int(summer), int(0)],
        )
        .unwrap(),
    );
    assert_eq!(as_int(&info_london_s[0]), 3_600);
    assert!(as_bool(&info_london_s[1]));
    assert_eq!(as_str(&info_london_s[2]), "BST");

    let info_ny_w =
        as_tuple(host("tz::__aura_offset_info", vec![int(ny), int(winter), int(0)]).unwrap());
    assert_eq!(as_int(&info_ny_w[0]), -18_000);
    assert!(!as_bool(&info_ny_w[1]));
    assert_eq!(as_str(&info_ny_w[2]), "EST");

    let info_ny_s =
        as_tuple(host("tz::__aura_offset_info", vec![int(ny), int(summer), int(0)]).unwrap());
    assert_eq!(as_int(&info_ny_s[0]), -14_400);
    assert!(as_bool(&info_ny_s[1]));
    assert_eq!(as_str(&info_ny_s[2]), "EDT");

    let info_tokyo_s = as_tuple(
        host(
            "tz::__aura_offset_info",
            vec![int(tokyo), int(summer), int(0)],
        )
        .unwrap(),
    );
    assert_eq!(as_int(&info_tokyo_s[0]), 32_400);
    assert!(!as_bool(&info_tokyo_s[1]));
    assert_eq!(as_str(&info_tokyo_s[2]), "JST");

    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(london), int(summer), int(0)]
            )
            .unwrap()
        ),
        "2026-07-01T12:00:00+01:00[Europe/London]"
    );
    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(london), int(winter), int(250_000_000)]
            )
            .unwrap()
        ),
        "2026-01-15T12:00:00.250+00:00[Europe/London]"
    );
    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(ny), int(summer), int(1_000)]
            )
            .unwrap()
        ),
        "2026-07-01T07:00:00.000001-04:00[America/New_York]"
    );
    assert_eq!(
        as_str(&host("tz::__aura_iso_string", vec![int(0), int(summer), int(1)]).unwrap()),
        "2026-07-01T11:00:00.000000001+00:00[UTC]"
    );
    // Boundary years 1 and 9999 do not fail or panic.
    let min_iso = as_str(
        &host(
            "tz::__aura_iso_string",
            vec![int(0), int(MIN_UNIX_SECONDS), int(0)],
        )
        .unwrap(),
    );
    assert_eq!(min_iso, "0001-01-01T00:00:00+00:00[UTC]");
    let max_iso = as_str(
        &host(
            "tz::__aura_iso_string",
            vec![int(0), int(MAX_UNIX_SECONDS), int(0)],
        )
        .unwrap(),
    );
    assert_eq!(max_iso, "9999-12-31T23:59:59+00:00[UTC]");
    // Historical sub-minute LMT offset in Europe/London (1840-01-01T00:00:00Z).
    let lmt_iso = as_str(
        &host(
            "tz::__aura_iso_string",
            vec![int(london), int(-4_102_444_800), int(0)],
        )
        .unwrap(),
    );
    assert!(lmt_iso.ends_with("[Europe/London]"));
}

#[test]
fn spring_forward_gap_disambiguation_london_and_new_york() {
    let london = lookup("Europe/London");
    let ny = lookup("America/New_York");

    // Europe/London 2026-03-29 01:30 (gap 01:00..02:00)
    let strict = resolve(london, 2026, 3, 29, 1, 30, 0, 0, MODE_STRICT);
    assert_eq!(strict.0, STATUS_SKIPPED);
    assert!(strict.5.contains("does not exist in Europe/London"));

    let earlier = resolve(london, 2026, 3, 29, 1, 30, 0, 0, MODE_EARLIER);
    assert_eq!(earlier.0, STATUS_OK);
    assert_eq!(earlier.3, 0);
    assert!(!earlier.4);
    assert_eq!(earlier.5, "GMT");
    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(london), int(earlier.1), int(0)]
            )
            .unwrap()
        ),
        "2026-03-29T00:30:00+00:00[Europe/London]"
    );

    let later = resolve(london, 2026, 3, 29, 1, 30, 0, 0, MODE_LATER);
    assert_eq!(later.0, STATUS_OK);
    assert_eq!(later.3, 3_600);
    assert!(later.4);
    assert_eq!(later.5, "BST");
    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(london), int(later.1), int(0)]
            )
            .unwrap()
        ),
        "2026-03-29T02:30:00+01:00[Europe/London]"
    );

    let compat = resolve(london, 2026, 3, 29, 1, 30, 0, 0, MODE_COMPATIBLE);
    assert_eq!(compat, later);

    // America/New_York 2026-03-08 02:30 (gap 02:00..03:00)
    let ny_strict = resolve(ny, 2026, 3, 8, 2, 30, 0, 0, MODE_STRICT);
    assert_eq!(ny_strict.0, STATUS_SKIPPED);
    assert!(ny_strict.5.contains("America/New_York"));

    let ny_earlier = resolve(ny, 2026, 3, 8, 2, 30, 0, 0, MODE_EARLIER);
    assert_eq!(ny_earlier.0, STATUS_OK);
    assert_eq!(ny_earlier.3, -18_000);
    assert!(!ny_earlier.4);
    assert_eq!(ny_earlier.5, "EST");
    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(ny), int(ny_earlier.1), int(0)]
            )
            .unwrap()
        ),
        "2026-03-08T01:30:00-05:00[America/New_York]"
    );

    let ny_later = resolve(ny, 2026, 3, 8, 2, 30, 0, 0, MODE_LATER);
    assert_eq!(ny_later.0, STATUS_OK);
    assert_eq!(ny_later.3, -14_400);
    assert!(ny_later.4);
    assert_eq!(ny_later.5, "EDT");
    assert_eq!(
        as_str(
            &host(
                "tz::__aura_iso_string",
                vec![int(ny), int(ny_later.1), int(0)]
            )
            .unwrap()
        ),
        "2026-03-08T03:30:00-04:00[America/New_York]"
    );

    let ny_compat = resolve(ny, 2026, 3, 8, 2, 30, 0, 0, MODE_COMPATIBLE);
    assert_eq!(ny_compat, ny_later);
}

#[test]
fn fall_back_fold_disambiguation_london_and_new_york() {
    let london = lookup("Europe/London");
    let ny = lookup("America/New_York");

    // Europe/London 2026-10-25 01:30 (fold 01:00..02:00)
    let strict = resolve(london, 2026, 10, 25, 1, 30, 0, 0, MODE_STRICT);
    assert_eq!(strict.0, STATUS_AMBIGUOUS);
    assert!(strict.5.contains("occurs twice in Europe/London"));

    let earlier = resolve(london, 2026, 10, 25, 1, 30, 0, 0, MODE_EARLIER);
    assert_eq!(earlier.0, STATUS_OK);
    assert_eq!(earlier.3, 3_600);
    assert!(earlier.4);
    assert_eq!(earlier.5, "BST");

    let later = resolve(london, 2026, 10, 25, 1, 30, 0, 0, MODE_LATER);
    assert_eq!(later.0, STATUS_OK);
    assert_eq!(later.3, 0);
    assert!(!later.4);
    assert_eq!(later.5, "GMT");
    assert_eq!(later.1 - earlier.1, 3_600);

    let compat = resolve(london, 2026, 10, 25, 1, 30, 0, 0, MODE_COMPATIBLE);
    assert_eq!(compat, earlier);

    // America/New_York 2026-11-01 01:30 (fold 01:00..02:00)
    let ny_strict = resolve(ny, 2026, 11, 1, 1, 30, 0, 0, MODE_STRICT);
    assert_eq!(ny_strict.0, STATUS_AMBIGUOUS);
    assert!(ny_strict.5.contains("occurs twice in America/New_York"));

    let ny_earlier = resolve(ny, 2026, 11, 1, 1, 30, 0, 0, MODE_EARLIER);
    assert_eq!(ny_earlier.0, STATUS_OK);
    assert_eq!(ny_earlier.3, -14_400);
    assert!(ny_earlier.4);
    assert_eq!(ny_earlier.5, "EDT");

    let ny_later = resolve(ny, 2026, 11, 1, 1, 30, 0, 0, MODE_LATER);
    assert_eq!(ny_later.0, STATUS_OK);
    assert_eq!(ny_later.3, -18_000);
    assert!(!ny_later.4);
    assert_eq!(ny_later.5, "EST");
    assert_eq!(ny_later.1 - ny_earlier.1, 3_600);

    let ny_compat = resolve(ny, 2026, 11, 1, 1, 30, 0, 0, MODE_COMPATIBLE);
    assert_eq!(ny_compat, ny_earlier);
}

#[test]
fn resolve_validates_calendar_fields_and_bounds() {
    let utc = 0;
    assert_eq!(
        resolve(utc, 0, 1, 1, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 10_000, 1, 1, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 13, 1, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 2, 29, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2024, 2, 29, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_OK
    );
    assert_eq!(
        resolve(utc, 2026, 4, 31, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 1, 1, 24, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 1, 1, 0, 60, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 1, 1, 0, 0, 60, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 1, 1, 0, 0, 0, 1_000_000_000, MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        resolve(utc, 2026, 1, 1, 0, 0, 0, -1, MODE_STRICT).0,
        STATUS_INVALID
    );
    // Year 0001-01-01 00:00:00 in Asia/Tokyo (+09:00) resolves before 0001-01-01T00:00:00Z.
    let tokyo = lookup("Asia/Tokyo");
    assert_eq!(
        resolve(tokyo, 1, 1, 1, 0, 0, 0, 0, MODE_STRICT).0,
        STATUS_INVALID
    );
}

#[test]
fn format_supports_all_time_directives_plus_zone_abbreviation() {
    let london = lookup("Europe/London");
    let summer = 1_782_903_600; // 2026-07-01T12:00:00+01:00 (Wednesday, day 182)
    let (ok, text) = format_zone(
        london,
        summer,
        123_456_000,
        "%Y-%y-%m-%b-%B-%d-%e-%j %a %A %H:%I:%M:%S.%f %p %z %:z %Z %%",
    );
    assert!(ok, "format failed: {text}");
    assert_eq!(
        text,
        "2026-26-07-Jul-July-01- 1-182 Wed Wednesday 12:12:00:00.123456 PM +0100 +01:00 BST %"
    );

    // AM formatting check
    let ny = lookup("America/New_York");
    let (ok_ny, text_ny) = format_zone(ny, summer, 0, "%I:%M %p %Z %z %:z");
    assert!(ok_ny);
    assert_eq!(text_ny, "07:00 AM EDT -0400 -04:00");

    // Errors in pattern
    assert!(!format_zone(london, summer, 0, "%").0);
    assert!(!format_zone(london, summer, 0, "%:x").0);
    assert!(!format_zone(london, summer, 0, "%Q").0);

    // Builtin output allowance limit check
    let limited = crate::builtin_limit::with_allowance(4, || {
        let (ok_lim, msg) = format_zone(london, summer, 0, "%Y-%m-%d %H:%M:%S %Z");
        assert!(!ok_lim);
        assert!(msg.contains("allowance"));
        Ok(())
    });
    assert!(limited.is_err());
}

#[test]
fn parse_supports_directives_zone_abbreviations_offsets_and_disambiguation() {
    let london = lookup("Europe/London");
    let ny = lookup("America/New_York");

    // Basic local parse with %Z
    let ok = parse(
        london,
        "2026-07-01 12:00:00 BST",
        "%Y-%m-%d %H:%M:%S %Z",
        MODE_STRICT,
    );
    assert_eq!(ok.0, STATUS_OK);
    assert_eq!(ok.3, 3_600);
    assert_eq!(ok.5, "BST");

    // Mismatched %Z fails with STATUS_INVALID
    let bad_abbr = parse(
        london,
        "2026-07-01 12:00:00 GMT",
        "%Y-%m-%d %H:%M:%S %Z",
        MODE_STRICT,
    );
    assert_eq!(bad_abbr.0, STATUS_INVALID);
    assert!(bad_abbr.5.contains("does not match"));

    // All directives: %y, %b, %B, %e, %a, %A, %I, %p, %f, %%
    let p1 = parse(
        ny,
        "Wed 1 Jul 26 07:30:15.25 AM %%",
        "%a %e %b %y %I:%M:%S.%f %p %%%%",
        MODE_STRICT,
    );
    assert_eq!(p1.0, STATUS_OK);
    assert_eq!(p1.2, 250_000_000);
    assert_eq!(p1.5, "EDT");

    let p2 = parse(
        ny,
        "Sunday 15 January 99 08:05 PM",
        "%A %d %B %y %I:%M %p",
        MODE_STRICT,
    );
    assert_eq!(p2.0, STATUS_OK);
    assert_eq!(p2.5, "EST");

    // Explicit %z and %:z disambiguate a fall-back instant directly
    let z1 = parse(
        london,
        "2026-10-25 01:30:00 +0100 BST",
        "%Y-%m-%d %H:%M:%S %z %Z",
        MODE_STRICT,
    );
    assert_eq!(z1.0, STATUS_OK);
    assert_eq!(z1.3, 3_600);

    let z2 = parse(
        london,
        "2026-10-25 01:30:00 +00:00 GMT",
        "%Y-%m-%d %H:%M:%S %:z %Z",
        MODE_STRICT,
    );
    assert_eq!(z2.0, STATUS_OK);
    assert_eq!(z2.3, 0);
    assert_eq!(z2.1 - z1.1, 3_600);

    // Explicit %z with Z and mismatched %Z
    let z_bad = parse(
        london,
        "2026-07-01 11:00:00Z GMT",
        "%Y-%m-%d %H:%M:%S%z %Z",
        MODE_STRICT,
    );
    assert_eq!(z_bad.0, STATUS_INVALID);

    // DST gap & fold via parse
    assert_eq!(
        parse(ny, "2026-03-08 02:30:00", "%Y-%m-%d %H:%M:%S", MODE_STRICT).0,
        STATUS_SKIPPED
    );
    assert_eq!(
        parse(
            ny,
            "2026-03-08 02:30:00",
            "%Y-%m-%d %H:%M:%S",
            MODE_COMPATIBLE
        )
        .5,
        "EDT"
    );
    assert_eq!(
        parse(ny, "2026-11-01 01:30:00", "%Y-%m-%d %H:%M:%S", MODE_STRICT).0,
        STATUS_AMBIGUOUS
    );
    assert_eq!(
        parse(ny, "2026-11-01 01:30:00", "%Y-%m-%d %H:%M:%S", MODE_LATER).5,
        "EST"
    );

    // Invalid parse inputs
    assert_eq!(
        parse(london, "2026-07-01", "%Y-%m-%d extra", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01 trailing", "%Y-%m-%d", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "07-01", "%m-%d", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01", "%Y-%m-%d%", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01", "%Y-%m-%d%:x", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01", "%Y-%j", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01", "%Y-%Q", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026 13 PM", "%Y %I %p", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01 +25:00", "%Y-%m-%d %z", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01 ??", "%Y-%m-%d %z", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-07-01 !!!", "%Y-%m-%d %Z", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "2026-Foo-01", "%Y-%b-%d", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(london, "abcd-07-01", "%Y-%m-%d", MODE_STRICT).0,
        STATUS_INVALID
    );
    assert_eq!(
        parse(
            0,
            "0001-01-01 00:00:00 +05:00",
            "%Y-%m-%d %H:%M:%S %:z",
            MODE_STRICT
        )
        .0,
        STATUS_INVALID
    );
}

#[test]
fn host_dispatch_arity_and_argument_errors() {
    assert!(tz_host_function("tz::__aura_unknown").is_none());
    assert!(host("tz::__aura_lookup", vec![]).is_err());
    assert!(host("tz::__aura_lookup", vec![int(1)]).is_err());
    assert!(host("tz::__aura_local", vec![]).is_err());
    assert!(host("tz::__aura_local", vec![Value::Bool(true)]).is_err());
    assert!(host("tz::__aura_available", vec![]).is_err());
    assert!(host("tz::__aura_available", vec![Value::Bool(true)]).is_err());
    assert!(host("tz::__aura_name", vec![int(-1)]).is_err());
    assert!(host("tz::__aura_name", vec![int(999_999)]).is_err());
    assert!(host("tz::__aura_name", vec![Value::Bool(true)]).is_err());
    assert!(host("tz::__aura_offset_info", vec![int(0)]).is_err());
    assert!(host("tz::__aura_iso_string", vec![int(0)]).is_err());
    assert!(host("tz::__aura_format", vec![int(0)]).is_err());
    assert!(host("tz::__aura_resolve", vec![int(0)]).is_err());
    assert!(host(
        "tz::__aura_resolve",
        vec![
            int(0),
            int(2026),
            int(1),
            int(1),
            int(0),
            int(0),
            int(0),
            int(0),
            int(99)
        ]
    )
    .is_err());
    assert!(host("tz::__aura_parse", vec![int(0)]).is_err());
    assert!(host(
        "tz::__aura_parse",
        vec![int(0), Value::string("2026"), Value::string("%Y"), int(99)]
    )
    .is_err());
}
