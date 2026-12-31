fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;

    for i in 0..n {
        x = x * 48271 % 2147483647;
        use std::ffi::{c_char, CString};
        extern "C" {
            fn fnmatch(pattern: *const c_char, path: *const c_char, flags: i32) -> i32;
        }
        let suffix = if x % 3 != 0 { "db" } else { "tmp" };
        let path = CString::new(format!("node{}/part-{i}.{suffix}", x % 87)).unwrap();
        // Both strings are NUL terminated and live through this call.
        if unsafe { fnmatch(c"node[1-5]*/part-*.db".as_ptr(), path.as_ptr(), 0) } == 0 {
            total += i + 1;
        }
    }
    println!("backup_filter records={n} selected={total}");
}
