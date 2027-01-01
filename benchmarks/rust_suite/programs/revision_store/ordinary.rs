// Clone full snapshots for commits and checkouts. The pack contains all
// revisions and all mutable state, including unreferenced objects.
type Tree = std::collections::BTreeMap<String, usize>;
mod changes;
mod driver;
mod history;
mod pack;
mod patterns;
mod store;
use pack as codec;
use pack::objects as write_history;

fn read_history(reader: &mut pack::Reader) -> store::Answer<store::Repo> {
    reader.objects(false)
}

fn main() {
    driver::main()
}
