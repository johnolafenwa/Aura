# ADR-0247: Ship The CI Solver In CLI Archives

Status: Accepted

Release archives include Z3 beside the CLI in `bin/solver`. The release
job uses the native wheel and SHA-256 pins from CI. A machine can prove
contracts offline after installation. The larger download buys the same
solver version across all five release platforms.

The discovery order stays as specified in ADR-0225. An explicit solver
still takes precedence.
