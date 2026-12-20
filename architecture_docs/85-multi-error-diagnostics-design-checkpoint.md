# Multi-Error Diagnostics

Base commit f931c6fd7db444ad5b09c62fc466c4499b2ffe69.

Collect source diagnostics before verification and lowering. Synchronize at
indentation boundaries, retain failed bindings as poisoned and skip dependent
checks. Keep the single-error library entry points for existing callers.
Order reports by file and source position. Bound errors at 50 by default.

Share warning severity, suppression and suggested edits between the command
line and the editor. Denial changes the exit status and severity. Apply only
unambiguous edits against the checked source and check the result again.
Overlapping edits and guesses about missing values require human judgment.
Runtime traps and failed proofs retain their own reporting paths because
execution and verification require a valid program.
