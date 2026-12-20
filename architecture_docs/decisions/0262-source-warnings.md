# 0262. Source Warnings

## Decision

Share warnings between compiler and editor. Use the existing diagnostic
severity and edit format. Keep AU5001 for an unread binding, AU2200 for
an unused import and AU2201 for the first unreachable statement in a
suite. A site can opt out of one warning with a trailing comment such as
`# allow(AU5001)`. Apply suppression before promotion.

A package opts into denial with `deny_warnings = true` under `[build]`.
The command line can opt into denial for a single invocation. Promotion
changes the severity and preserves the code and edits. Verification keeps
its contract-specific `@allow` syntax and its existing spec lint levels.

## Rationale

A warning gives advice about a valid program. A discarded statement during
error recovery can hide a use, so only checked modules get unused-name
warnings. Omit imported dependencies outside the package so callers can
enforce a policy without editing a dependency. A plain unused assignment
can use `_` while preserving evaluation. Removing an import can change
module initialization, so the compiler offers no automatic deletion.
