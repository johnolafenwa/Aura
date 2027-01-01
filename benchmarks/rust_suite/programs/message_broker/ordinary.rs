//! Task broker with an ordered message list and replayable command journal.
const EXPERT: bool = false;
mod broker;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    // The broker shares events with `Rc`, so its task stays on this thread.
    tokio::task::LocalSet::new().run_until(broker::run()).await
}
