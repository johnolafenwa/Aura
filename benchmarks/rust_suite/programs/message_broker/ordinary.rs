//! Task broker with an ordered message list and replayable command journal.
const EXPERT: bool = false;
mod broker;

fn main() -> std::io::Result<()> {
    broker::run()
}
