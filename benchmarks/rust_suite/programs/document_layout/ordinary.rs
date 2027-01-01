//! A two-stage compositor over parsed blocks and an ordered display list.
mod layout;

const FAST: bool = false;

fn checksum(display: &layout::Display<'_>) -> u64 {
    display
        .render()
        .bytes()
        .fold(0u64, |h, b| (h * 131 + b as u64) % 1_000_000_007)
}

fn main() -> std::io::Result<()> {
    layout::main()
}
