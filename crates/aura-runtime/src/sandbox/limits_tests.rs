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
