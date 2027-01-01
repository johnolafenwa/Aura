//! Single-threaded settlement simulator. Reuse road searches, maintain
//! sliding cargo optima and combine all fields of a tile in one reduction.
const EXPERT: bool = true;
mod town;
fn main() -> std::io::Result<()> {
    town::run()
}
