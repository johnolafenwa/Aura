# Crypto Module

Use `crypto` to authenticate messages, sign data, derive keys and hash
passwords. Inputs and outputs are raw byte lists, `list[uint8]`. Use
[bytes](/manual/bytes) for hexadecimal, base64 and text conversion.

**Never repeat a nonce with the same key.** This example uses a fresh key
for one message. For a long-lived key, allocate a unique nonce for each
message, even across restarts and concurrent senders.

<<< ../../examples/crypto/message.au{aura}

## Authenticated Encryption

Pass the key, nonce, data and associated data in that order. Both ciphers
require a 32-byte key and a 12-byte nonce. Associated data is authenticated
and stays public. Pass `b""` if you have none.

| Function | Data in | Successful result |
| --- | --- | --- |
| `aes256_gcm_encrypt(key, nonce, data, aad)` | Plaintext | AES-256-GCM ciphertext with a 16-byte tag appended |
| `aes256_gcm_decrypt(key, nonce, data, aad)` | Ciphertext with tag | Plaintext |
| `chacha20_poly1305_encrypt(key, nonce, data, aad)` | Plaintext | ChaCha20-Poly1305 ciphertext with a 16-byte tag appended |
| `chacha20_poly1305_decrypt(key, nonce, data, aad)` | Ciphertext with tag | Plaintext |

All four return `Result[list[uint8], crypto.Error]`. Send the nonce
alongside the ciphertext. The recipient must supply the same associated
data. Decryption checks the tag before returning any plaintext.

## Ed25519 Signatures

Keep the signing seed secret and distribute only the public key. Verify
against a public key you trust.

| Function | Result |
| --- | --- |
| `ed25519_generate()` | A fresh 32-byte secret seed |
| `ed25519_public_key(seed)` | A 32-byte public key in `Result[list[uint8], crypto.Error]` |
| `ed25519_sign(seed, message)` | A detached 64-byte signature in `Result[list[uint8], crypto.Error]` |
| `ed25519_verify(key, message, signature)` | `Result[bool, crypto.Error]` with the verification outcome |

A signature of the right length that fails verification gives `Ok(false)`.

## Errors

| `crypto.Error` | Cause and action |
| --- | --- |
| `KeyLength` | Supply a 32-byte cipher key, seed or public key. |
| `NonceLength` | Supply a 12-byte nonce. |
| `SignatureLength` | Supply the complete 64-byte signature. |
| `Authentication` | The tag is absent or invalid. Reject the message. |

## Digests And Authentication Codes

Hash a message with `crypto.sha3_256(message)`. To authenticate a message
with a shared secret, use a keyed hash message authentication code such as
`crypto.hmac_sha3_256(key, message)`. Compare authentication codes with
`crypto.constant_time_eq(left, right)`. Its running time may reveal lengths.

| Digest function | HMAC function | Bytes |
| --- | --- | ---: |
| `sha224` | `hmac_sha224` | 28 |
| `sha256` | `hmac_sha256` | 32 |
| `sha384` | `hmac_sha384` | 48 |
| `sha512` | `hmac_sha512` | 64 |
| `sha3_256` | `hmac_sha3_256` | 32 |
| `sha3_512` | `hmac_sha3_512` | 64 |
| `blake3` | None | 32 |

## Random Bytes And Key Derivation

`crypto.secure_bytes(n)` reads exactly `n` bytes from the operating system.
The count is an `int64` from 0 through 2147483647. A resource or entropy
failure traps with `AU4005`. Check the requested size and operating system
random source before retrying.

Use `crypto.hkdf_sha256(input, salt, info, length)` to derive a key from
high-entropy input. Use a distinct `info` string of bytes for each purpose.
The requested `length` is an `int64` from 1 through 8160.

## Passwords

Use Argon2id with a fresh random salt for each password. Keep the salt,
algorithm, parameters and derived bytes together. To verify a password,
derive the bytes again and compare them with `crypto.constant_time_eq`.

```aura
import crypto

def store(password: list[uint8]) -> (list[uint8], list[uint8]):
    salt = crypto.secure_bytes(16)
    derived = crypto.argon2id(password, salt)
    return (salt, derived)
```

Both functions require at least 16 salt bytes and return 32 raw bytes.

| Function | Parameters |
| --- | --- |
| `argon2id(password, salt)` | Version 19, 19 MiB of memory, two passes and one lane |
| `pbkdf2_sha256(password, salt, iterations=600000)` | PBKDF2-HMAC-SHA256 for interoperability. The `int64` iteration count ranges from 1 through 10000000. Use the default or higher for new records. |

A count, length or salt outside these ranges violates a library contract.
Validate external parameters before the call to avoid an `AU4009` trap.

## Limits

The module offers no RSA, X.509, TLS configuration, secure key storage or
guaranteed memory erasure. Each function takes a complete message.

Design record: [ADR-0198](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0198-crypto.md).
