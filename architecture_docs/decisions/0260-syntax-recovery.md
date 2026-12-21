# ADR-0260: Recover at Statement Boundaries

## Context

An unexpected token can leave the parser in the middle of a nested suite.
Parsing each later physical line as a separate program loses its indentation
and reports errors for valid continuations.

## Decision

Keep strict parsing for consumers that require a complete module. A separate
diagnostic entry point retains valid declarations and statements. It skips a
failed statement together with its indented suite. The enclosing block keeps
its dedent. A broken delimiter keeps its original primary and related spans.

Recovery preserves line numbers. It does not insert a guessed expression or
authorize lowering a partial module. The caller supplies the error limit.
