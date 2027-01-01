//! Sequential campaigns over a row-major town.
const EXPERT: bool = false;
mod town;
fn main() -> std::io::Result<()> {
    town::run()
}
