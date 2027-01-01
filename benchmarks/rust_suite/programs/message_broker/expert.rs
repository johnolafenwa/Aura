//! In-memory checkpoints, stack-based command and pattern parsing, and
//! partial ordering for short fetches. Uses the same loopback protocol.
const EXPERT: bool = true;
mod broker;

fn main() -> std::io::Result<()> {
    broker::run()
}
