# Editor Proof Status

The language server and VS Code reuse the saved verification report.
CodeLens shows each function's status. The active file's share appears
in the status bar. Quick fixes offer a precondition, trust with an editable
reason, and the explanation of a check. The explanation uses the report's
stable id, path and fix so that opening it costs no solver run.

The first regression test failed because the proof actions were absent.
The new module reached 100% line, branch and function coverage. The
extension built and the protocol regression saw one verification across
the lens, summary and action requests. It saw no lenses after an edit.

Review suggested preconditions before keeping them. A number, boolean or
finite decimal reported for a named parameter can be used directly.
Other values leave a selected placeholder. No verifier API change is needed.

The saved `step` explanation matched `aura verify --explain AV47822d74045b`
byte for byte. The VS Code suite passed 90 tests. The debugger session
requires `lldb-dap` and was skipped on this host.
