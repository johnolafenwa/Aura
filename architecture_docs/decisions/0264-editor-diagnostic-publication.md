# ADR-0264: Publish Diagnostics by Source File

Status: Accepted.

## Context

A single analysis can report errors and warnings in several source files.
The Language Server Protocol replaces a file's entire diagnostic list on
each publication. Publishing only a changed entry can erase unrelated errors
or leave old ones in an imported file.

## Decision

Group the compiler's reports by source URI. Use the analyzed text of that
file to convert byte columns to UTF-16 positions. An open buffer supplies
its own list. For a closed dependency, combine reports from its open
importers and remove duplicates. Publish an empty list when the last report
disappears.

Each quick fix uses the edits attached to one diagnostic. Convert each
endpoint on its own line. Mark the fix preferred when every edit is
machine-applicable. A compiler edit for an unused binding takes precedence
over the editor's underscore prefix.

## Consequences

The server keeps the last diagnostic lists for each open root. Closing or
rechecking a root can clear diagnostics in several files. A warning alone
does not indicate an incomplete dependency list.
