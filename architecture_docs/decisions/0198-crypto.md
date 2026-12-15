# ADR-0198: Cryptography On Byte Lists

## Decision

Use separate host entries for each primitive. Native linking can discard
unused algorithms. Keep keys, tags and signatures in their standard raw
byte encodings. Use authenticated encryption with a combined ciphertext
and tag so callers cannot omit authentication.

Public Aura functions check key and nonce lengths before calling the
contracted host entries. This keeps length errors recoverable and lets
the verifier prove the host requirements.

## Consequences

Applications own nonce uniqueness, salt generation, password parameter
storage and secret handling. Byte lists do not guarantee secure erasure.
The [design checkpoint](../42-crypto-design-checkpoint.md) lists the
primitives and defaults.
