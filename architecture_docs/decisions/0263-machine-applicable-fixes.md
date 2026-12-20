# ADR 0263. Machine-Applicable Fixes

The compiler decides which edits a tool may apply. A diagnostic carries
the source range and replacement. Clients never parse the message to find
an edit. The checker keeps the relevant facts until it can compare them
with the written source. This avoids editing a generated expression or
choosing between equally close names.

Use half-open byte columns in the compiler, as for diagnostic spans.
Keep the file's line endings. Apply one set of edits to the original text,
coalesce identical edits and skip conflicting ranges. Check the result
again. A second run may find more work because a repair can expose another
error.

Do not invent argument values or return expressions. For a missing match
arm, insert an explicit `pass` only where the function returns `None`.
Review the diff for intent, especially a new no-op arm or a renamed call.
