//! The loopback rental service with direct record lookups and scan-based reports.
mod desk;
const INDEXED: bool = false;
type Fields<'a> = std::collections::HashMap<&'a str, &'a str>;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tokio::spawn(desk::run())
        .await
        .expect("the program stopped")
}
