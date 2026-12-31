//! The loopback rental service with direct record lookups and scan-based reports.
mod desk;
const INDEXED: bool = false;
type Fields<'a> = std::collections::HashMap<&'a str, &'a str>;

fn main() -> std::io::Result<()> {
    desk::run()
}
