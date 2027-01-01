//! In-memory checkpoints, stack-based command and pattern parsing, and
//! partial ordering for short fetches. Uses the same loopback protocol.
const EXPERT: bool = true;
mod broker;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    // The broker shares events with `Rc`, so its task stays on this thread.
    tokio::task::LocalSet::new().run_until(broker::run()).await
}
