use super::*;

fn invalid<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Invalid(message)) => message,
        other => panic!("expected an invalid limit, found {other:?}"),
    }
}

#[test]
fn memory_sizes_read_decimal_and_binary_units() {
    assert_eq!(parse_memory("256MB"), Ok(256_000_000));
    assert_eq!(parse_memory(" 256 MiB "), Ok(256 << 20));
    assert_eq!(parse_memory("2GB"), Ok(2_000_000_000));
    assert_eq!(parse_memory("1GiB"), Ok(1 << 30));
    assert_eq!(parse_memory("1048576"), Ok(1 << 20));
    assert_eq!(parse_memory("1048576B"), Ok(1 << 20));
    assert_eq!(parse_memory("5000KB"), Ok(5_000_000));
    assert_eq!(parse_memory("2048KiB"), Ok(2 << 20));
    for text in [
        "",
        "MB",
        "12 parsecs",
        "-5MB",
        "1.5GB",
        "99999999999999GB",
        "9223372036855GB",
    ] {
        assert!(
            invalid(parse_memory(text)).contains("is not a memory size"),
            "{text}"
        );
    }
    assert!(invalid(parse_memory("12KB")).contains("too little memory"));
}

#[test]
fn time_limits_are_more_than_zero() {
    assert_eq!(check_time("cpu", 5), Ok(5));
    assert_eq!(check_time("cpu", i128::MAX), Ok(i64::MAX as u64));
    assert!(invalid(check_time("wall", 0)).contains("`wall`"));
    assert!(invalid(check_time("wall", -1)).contains("more than zero"));
}

#[test]
fn a_path_must_exist() {
    assert!(resolve_path("read", ".").is_ok());
    let message = invalid(resolve_path("write", "/no/such/place"));
    assert!(message.contains("`/no/such/place` in `write`"), "{message}");
}

#[test]
fn a_net_rule_covers_the_name_the_program_writes() {
    let rule = NetRule::parse("API.example.com:443").unwrap();
    assert!(rule.allows("api.example.com:443"));
    assert!(rule.allows("api.EXAMPLE.com.:443"));
    assert!(!rule.allows("api.example.com:80"));
    assert!(!rule.allows("example.com:443"));
    assert!(!rule.allows("93.184.216.34:443"));
    assert!(!rule.allows("api.example.com"));
    assert!(!rule.allows("api.example.com:https"));

    let any_host = NetRule::parse("*:53").unwrap();
    assert!(any_host.allows("1.1.1.1:53") && !any_host.allows("1.1.1.1:54"));
    let any_port = NetRule::parse("localhost:*").unwrap();
    assert!(any_port.allows("localhost:9000") && !any_port.allows("elsewhere:9000"));
    assert!(NetRule::parse("*").unwrap().allows("anywhere:1"));

    let v6 = NetRule::parse("[::1]:80").unwrap();
    assert!(v6.allows("[0:0:0:0:0:0:0:1]:80"));
    assert!(!v6.allows("::1:80"));
}

#[test]
fn a_net_rule_that_would_match_nothing_is_refused() {
    for entry in [
        "",
        "example.com",
        "example.com:",
        ":80",
        "*.example.com:443",
        "a:b:c",
        "[::1:80",
        "x:99999",
    ] {
        assert!(
            invalid(NetRule::parse(entry)).contains("in `net`"),
            "{entry}"
        );
    }
}

#[test]
fn a_time_is_a_whole_number_and_a_unit() {
    assert_eq!(parse_time("wall", "1500ms"), Ok(1_500_000_000));
    assert_eq!(parse_time("wall", " 2s "), Ok(2_000_000_000));
    assert_eq!(parse_time("wall", "3m"), Ok(180_000_000_000));
    assert_eq!(parse_time("wall", "1h"), Ok(3_600_000_000_000));
    for text in [
        "",
        "5",
        "s",
        "1.5s",
        "-1s",
        "3 s",
        "4d",
        "99999999999999999999s",
    ] {
        assert!(
            invalid(parse_time("wall", text)).contains("is not a time"),
            "{text}"
        );
    }
    assert!(invalid(parse_time("wall", "0s")).contains("more than zero"));
}

#[test]
fn a_memory_size_past_every_address_is_refused() {
    assert!(invalid(parse_memory("9223372036854775808")).contains("is not a memory size"));
    assert!(invalid(parse_memory("99999999999GB")).contains("is not a memory size"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_path_that_is_not_utf_8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let directory = std::env::temp_dir().join(format!("aura-limits-{}", std::process::id()));
    let target = directory.join(std::ffi::OsStr::from_bytes(b"bad-\xff"));
    std::fs::create_dir_all(&target).unwrap();
    let link = directory.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let found = resolve_path("read", link.to_str().unwrap());
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(invalid(found).contains("not UTF-8"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_failed_step_names_what_the_process_cannot_do() {
    assert_eq!(attempt("start", Ok(1)), Ok(1));
    assert_eq!(
        attempt::<()>("start", Err(std::io::Error::other("no memory"))),
        Err(Failure::Failed(
            "the sandbox process cannot start: no memory".to_string()
        ))
    );
}
