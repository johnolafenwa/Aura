# ADR-0261: Recover During Semantic Checking

Status: Proposed.

## Context

One invalid statement can hide errors in other functions and imports. Treating
a failed assignment as absent reports an unknown name at every later use.

## Decision

The diagnostic loader checks the entry source, its imports and the Aura files
under the package source root. It orders reports by path, line and column
before applying the error limit. The single-error library calls keep their
existing behavior.

The checker rolls back local bindings after a failed statement and gives any
new binding an error type. The next statement can depend on that binding
without producing another diagnostic. A failed return still ends its block.
A failed declaration leaves the inventory before the next check. A failed
function body keeps its signature available to callers.

Only diagnostics leave this loader. Verification, lowering and execution
require a program that passes ordinary checking.

## Consequences

Fixing an error can expose another inside the same expression, declaration or
block header. Independent statements, methods, functions and modules can
report together. Recovery pays for snapshots only when checking a module
that needs diagnostics.
