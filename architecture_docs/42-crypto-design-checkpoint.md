# Checkpoint 42: Cryptography

## Interface

`crypto` takes byte lists. SHA-2, SHA-3, BLAKE3 and HMAC functions
return raw bytes. Each digest or MAC has a fixed length contract.
`secure_bytes(n)` reads operating system entropy. `constant_time_eq`
compares equal-length byte strings in constant time.

AES-256-GCM and ChaCha20-Poly1305 take a 32-byte key, a 12-byte
nonce, data and associated data. Encryption appends a 16-byte tag.
Decryption releases plaintext only on successful authentication.

`ed25519_generate()` returns a fresh 32-byte secret seed.
`ed25519_public_key` derives its public key. `ed25519_sign` produces
64-byte signatures and `ed25519_verify` checks them.

HKDF-SHA256 accepts input key material, salt, context and output length.
Argon2id uses version 19, 19 MiB, two passes and one lane. PBKDF2-SHA256
defaults to 600000 iterations. Both password functions accept a salt of
at least 16 bytes and return 32 bytes.

## Errors

Public wrappers return `crypto.Error` for invalid key, nonce and signature
lengths or failed authentication. Internal host contracts check lengths
after the wrappers validate inputs. An invalid signature of the right
size returns false. Derivation contracts bound output lengths and
iteration counts. Resource and entropy failures use AU4005.

## Scope

Use RustCrypto for SHA, HMAC and key derivation, ring for authenticated
encryption and Ed25519, the BLAKE3 crate and the runtime entropy source.
The standalone runtime keeps algorithm adapters and interpreter lookup
in the private `aura-crypto` crate so unused constants can be discarded.
The compiler enables `interpreter-lto` when embedding the runtime.
SHA-3 and Argon2id have public Aura wrappers with size contracts.
Their internal names keep the public names out of the native host table.
Keep the byte module unchanged. Omit RSA, X.509, TLS configuration,
streaming, key storage and automatic nonce management.

## Tests

Check published vectors, typed errors, modified ciphertext and associated
data, signature rejection, and proof of output sizes. Run the example
on the interpreter and the native backend.
