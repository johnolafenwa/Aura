use super::*;

#[test]
fn a_function_is_found_by_its_distance_and_its_code() {
    let thunk = native_target as fn(i64, &[u8]) -> Option<i64> as usize as i64;
    let (offset, code) = native_entry(thunk);
    assert_eq!(native_target(offset, &code), Some(thunk));
    let mut other = code;
    other[0] ^= 1;
    assert_eq!(native_target(offset, &other), None);
}

#[test]
fn an_ordinary_process_is_not_a_sandbox() {
    assert!(current().is_none());
    assert!(take_channel().is_none());
    let refused = connect("127.0.0.1:1", None, &|_| Ok(())).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
}
