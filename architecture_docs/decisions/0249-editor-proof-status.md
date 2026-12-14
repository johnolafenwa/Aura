# ADR-0249 Editor Proof Status

Status: Accepted

The editor shows the verifier's function statuses and the share of functions
proved in the active file. The same report supplies explanations and suggested
edits. No editor gesture starts another proof beyond opening or saving a file.

Never infer a function status from an individual check. An implicit overflow
can fail in a runtime-checked function. Offer a precondition only as an
editable suggestion and leave a placeholder for inputs that cannot be
expressed as parameters. Selecting trust requires the programmer to explain
the boundary.
