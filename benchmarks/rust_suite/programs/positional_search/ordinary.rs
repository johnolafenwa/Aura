// Materialize each subtree's matching IDs, preserving all evidence.
mod analysis;
mod archive;
mod client_checks;
mod driver;
mod query;

use archive::*;
use query::*;
mod evidence;
use evidence::evaluate;

type Cache = ();
fn invalidate(_: &mut Cache) {}
fn scores(db: &Archive, query: &Query) -> Hits {
    evaluate(db, query)
}
fn main() {
    driver::main()
}
