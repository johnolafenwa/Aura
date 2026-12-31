# What Proofs Trust

A proof is only as good as the parts it relies on. This page lists every
part Aura's proofs trust, what a proof leaves out, and the known gaps. Use it
to decide how far to rely on a function that `aura verify` reports as
proved.

```aura
def middle(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return xs[len(xs) // 2]

def main():
    print(middle([3, 5, 8]))
```

`aura verify` proves that `xs[len(xs) // 2]` is in range for every list that
meets the `requires`. `aura build` then leaves the range check out. The
built program is right only if the verifier, the solver, the compiler and
the runtime are right too.

Aura is a technical preview. It has had no independent security audit, and
its own correctness is tested, not proved.

## What Proved Means

A check is proved when the solver or the built-in proof engine shows that no
input breaks it, given the contracts of the functions it calls. A function
is proved when that holds for each of its checks. If every trusted part
below is right, a proved check never fails.

A proof does not say:

- **That the contract is the one you meant.** A weak `ensures` is easy to
  prove. Read the contracts. [Spec lints](/manual/verification#spec-lints)
  and [spec mutation testing](/manual/spec-mutation) find some weak ones.
- **That the function returns.** `ensures` holds if the call returns. A loop
  or a recursion is proved to end only when it states a
  [`decreases` measure](/manual/contracts#loop-invariants-and-decreases).
- **That the program has enough resources.** It can run out of memory, or
  use up its call stack and stop with `AU4005`.
- **Anything about timing.** Speed, deadlocks, the order of tasks and side
  channels are outside every proof.
- **That a library call cannot stop the program.** A library function can
  fail a check its contract does not state. The bounds check of
  `Deque.at` is one example.

## What Is Trusted

An error in any of these can make a proved check wrong.

| Part | What it is trusted to do | Caught in a run? |
| --- | --- | --- |
| Front end | Parse and type-check the source, and lower it to the compiler's intermediate form. Proofs are about that form, not about the text you read. | No |
| Verifier | Turn each check of that form into a question for the solver, with the right meaning for every operation. This includes its built-in facts about `list`, `dict`, `str`, floats, `math`, `Array`, `tensor` shapes and `random.Rng`. | If the check is kept |
| Proof engine | Answer "proved" only when it is true. The [engine](/manual/verification#the-built-in-proof-engine) is part of the compiler. | If the check is kept |
| SMT solver | Answer "proved" only when it is true. Aura's releases carry Z3 5.3.3. `--solver`, `AURA_SMT_SOLVER` and `PATH` can choose another program, and Aura believes its answers. | If the check is kept |
| Proof cache | Hold only answers this user's verifier wrote. [Entries](/manual/verification#proof-cache) are signed with a secret in the cache directory, so a program that runs as you can forge one. | If the check is kept |
| Back end | Turn the intermediate form into machine code that does the same, through LLVM 22.1.2, and match each proved check to the check it removes. | No |
| Runtime | Do what its functions promise. It is written in Rust, with unsafe code, and is linked into every program. | Where a contract states the promise |
| Trusted functions | Keep their contracts. These are the [library's](#trusted-library-functions) and those you mark `@trusted`. Their bodies are not proved. | Yes, on every call |
| C functions | Keep the contract of their `extern "C"` declaration, and touch no memory they were not given. | Contracts yes, memory no |
| Toolchain | The Rust compiler that built Aura, the system linker and the C library work as documented. | No |
| Machine | The operating system and the processor work as documented. | No |

A wrong clause on a trusted function or a C function stops the program with
`AU4009` before the caller sees the result. A build keeps those checks, even
when it removes others.

`aura run`, `aura test`, `aura bench` and `aura build --keep-proved-checks`
keep every check. There, a wrong proof hides a bug until the check stops the
run. In a plain `aura build` a proved check no longer stops the program, so a
wrong proof can become an out-of-bounds read, a wrapped integer or a broken
contract. See [Trust](/manual/verification#trust) for what each build removes,
and why a proved contract can still take time.

### Dependencies

`aura build` proves the entry file and the modules of the same package. It
does not prove the packages you depend on. Your proofs assume their
contracts, and each clause stays a run-time check. Run `aura verify` in a
dependency to prove it.

The standard library is proved before a release, not on your machine. CI runs
[`aura verify --std all --strict`](/manual/library-contracts#the-library-gate)
on every pull request. A program does not check the `ensures` of a proved
library function again.

## Known Gaps

- **No proof is checked twice by default.** Z3 answers yes or no, and Aura
  does not ask it for a proof that a separate checker could read.
  `--cross-check` asks cvc5 the same questions, and `--engine check` asks
  the solver about what the built-in engine proved.
- **The compiler is not verified.** No proof says that the front end, the
  verifier, the back end or LLVM keeps the meaning of a program.
- **The language has no formal semantics.** The verifier's encoding and the
  compiler each implement the [manual](/manual/language-specification). A
  difference between them is a bug that only tests can find.
- **Assembly and raw memory have no proof.** `aura verify` refuses a program
  with inline assembly. A function that raw stores can reach is reported as
  not modeled, and it keeps its checks.
- **Freestanding builds are tested less.** They are not verified first, and
  the comparison of builds with and without checks does not cover them. They
  keep every check unless you pass `--remove-proved-checks`.
- **The proof engine's parser is not fuzzed.** The compiler's front end and
  its interpreter are.
- **Some code has no model.** The verifier reports such a check as not
  modeled and never as proved.
  [What It Does Not Model](/manual/verification#what-it-does-not-model) has
  the list.

A wrong proof is a memory-safety bug. Report one privately, as
[SECURITY.md](https://github.com/johnolafenwa/Aura/blob/main/SECURITY.md)
describes.

## How the Trusted Parts Are Tested

These tests look for errors in the trusted parts. They do not prove that
there are none.

| Test | What it compares | When it runs |
| --- | --- | --- |
| [Check removal](/manual/verification#comparing-check-removal) | Output, exit status and trap code of each program built with and without proved checks, and under the interpreter | A sample on Linux for each pull request, and the fixtures and examples on Linux, macOS and Windows each week |
| Engine against Z3 | The engine's proofs in a set of test programs, asked again of Z3 | With the compiler's tests |
| Random engine queries | 6.4 million generated queries, each proof asked again of Z3, with no wrong proof | Run by hand in December 2026 |
| Library gate | Every library function is proved or trusted | Each pull request |
| Fuzzing | The front end and the interpreter, on generated input | Each week, two minutes each |
| Sanitizers | Memory errors in the runtime, and data races in the scheduler | Each week, on Linux |

## Reduce What You Trust

- Pass `--keep-proved-checks` to keep every check in the program.
- Pass `--cross-check` to `aura verify` to ask a second solver.
- Pass `--no-cache` to solve every check again.
- Run `aura verify --report` and read the reason beside each `trusted`
  function.
- Set [`level = "strict"`](/manual/verification#verification-in-every-build)
  so a build stops on any check that is not proved.
- Run [`aura test --contracts`](/manual/verification#testing-contracts) to
  call trusted functions with generated inputs.

## Trusted Library Functions

These are all the functions of the standard library whose bodies are not
proved, with the reason written in the source. Where one states an `ensures`,
callers assume it and each call checks it. A name that starts with `__aura_` is
internal to the library.

A host function without a contract is not listed. The verifier assumes
nothing about its result.

<!-- trusted-functions:begin (python3 scripts/generate_trust_list.py) -->

### Host Functions

160 host functions in 18 modules.

::: details bytes: 9

| Function | Why it is trusted |
| --- | --- |
| `hex_encode` | each byte becomes two hex digits |
| `hex_decode` | the decoder rejects odd-length text and non-hex digits, and turns each pair of digits into one byte |
| `base64_encode` | standard padded base64 writes four characters for each started group of three bytes |
| `sha256` | SHA-256 returns a 32-byte digest |
| `sha256_string` | SHA-256 returns a 32-byte digest |
| `starts_with` | a list starts with a prefix only when the prefix is no longer than the list |
| `ends_with` | a list ends with a suffix only when the suffix is no longer than the list |
| `hmac_sha256` | HMAC-SHA-256 returns a 32-byte tag |
| `constant_time_eq` | lists of different lengths never compare equal |

:::

::: details collections: 2

| Function | Why it is trusted |
| --- | --- |
| `__aura_len` | the runtime reports the entry count of its ordered store |
| `__aura_new` | the runtime builds a deque (0), min-heap (1), max-heap (2) or map (3) store and rejects any other kind |

:::

::: details crypto: 24

| Function | Why it is trusted |
| --- | --- |
| `sha224` | the hash returns a fixed-size digest |
| `sha256` | the hash returns a fixed-size digest |
| `sha384` | the hash returns a fixed-size digest |
| `sha512` | the hash returns a fixed-size digest |
| `__aura_sha3_256` | the hash returns a fixed-size digest |
| `__aura_sha3_512` | the hash returns a fixed-size digest |
| `blake3` | the hash returns a fixed-size digest |
| `hmac_sha224` | HMAC returns the full digest of the outer hash |
| `hmac_sha256` | HMAC returns the full digest of the outer hash |
| `hmac_sha384` | HMAC returns the full digest of the outer hash |
| `hmac_sha512` | HMAC returns the full digest of the outer hash |
| `hmac_sha3_256` | HMAC returns the full digest of the outer hash |
| `hmac_sha3_512` | HMAC returns the full digest of the outer hash |
| `secure_bytes` | the runtime fills the list from the operating system |
| `hkdf_sha256` | HKDF expands up to 255 blocks of 32 bytes |
| `__aura_argon2id` | Argon2id fills a 32-byte buffer |
| `pbkdf2_sha256` | PBKDF2 derives one SHA-256 block |
| `__aura_aes256_gcm_encrypt` | the cipher uses a 256-bit key, a 96-bit nonce and a 128-bit tag |
| `__aura_aes256_gcm_decrypt` | the cipher uses a 256-bit key, a 96-bit nonce and a 128-bit tag; an opened message drops the tag |
| `__aura_chacha20_poly1305_encrypt` | the cipher uses a 256-bit key, a 96-bit nonce and a 128-bit tag |
| `__aura_chacha20_poly1305_decrypt` | the cipher uses a 256-bit key, a 96-bit nonce and a 128-bit tag; an opened message drops the tag |
| `__aura_ed25519_public_key` | Ed25519 derives a 32-byte public key from a seed |
| `__aura_ed25519_sign` | Ed25519 encodes a point and a scalar of 32 bytes each |
| `__aura_ed25519_verify` | Ed25519 checks a fixed-size public key and signature |

:::

::: details fs: 20

| Function | Why it is trusted |
| --- | --- |
| `__aura_set_permissions` | the permission adapter sends zero in the mode slot when only readonly is present; the runtime rejects a mode outside 0 to 0o7777 |
| `__aura_truncate` | the runtime rejects a negative size before touching the file, and an empty path fails to open |
| `__aura_metadata` | the size comes from a u64 checked to fit int64, and the mode is masked to 0o7777 or is -1 off Unix |
| `__aura_permissions` | the mode is masked to 0o7777 on Unix and is -1 elsewhere |
| `__aura_remove_dir` | removing an empty path fails with not found |
| `__aura_remove_dir_all` | the tree removal reads the metadata of `path` first, which fails for an empty path |
| `__aura_copy_file` | the copied byte count is a u64 checked to fit int64, and an empty source fails to open |
| `__aura_copy_dir` | the copy reads the metadata of `source` first, which fails for an empty path |
| `__aura_walk` | the runtime rejects max_depth below -1 and reads the root's metadata first; it pushes one item to each of the five lists per entry |
| `__aura_mmap_open` | mapping handles come from a counter that starts at 1, and an empty path fails to open |
| `__aura_mmap_len` | a length is a slice length, and a handle at or below 0 is never in the mapping table |
| `__aura_mmap_get` | the runtime traps on an index outside the mapping, a negative one included |
| `__aura_mmap_read_slice` | the runtime returns an error for a closed handle and for bounds outside 0 &lt;= start &lt;= end &lt;= len, and otherwise copies end - start bytes |
| `__aura_mmap_to_bytes` | a handle at or below 0 is never in the mapping table, so the copy reports a closed resource |
| `__aura_mmap_set` | the runtime returns an error for a closed handle and for an index outside the mapping |
| `__aura_mmap_write_slice` | the runtime returns an error for a closed handle and for a negative offset |
| `__aura_mmap_flush` | a handle at or below 0 is never in the mapping table, so the flush reports a closed resource |
| `__aura_watch` | the runtime rejects a capacity below 1 before watching; watcher handles come from a counter that starts at 1 |
| `__aura_watcher_next` | a handle at or below 0 is never in the watcher table, so the wait reports a closed resource |
| `__aura_watcher_try_next` | a handle at or below 0 is never in the watcher table, so the poll reports a closed resource |

:::

::: details gzip: 2

| Function | Why it is trusted |
| --- | --- |
| `compress` | the encoder rejects a level outside 0 to 9 and always writes the 10-byte header and 8-byte trailer |
| `decompress` | the decoder rejects a limit outside 0 to 2 GiB and stops with OutputTooLarge past the limit |

:::

::: details http: 5

| Function | Why it is trusted |
| --- | --- |
| `__aura_idle_connections` | the pool drops its oldest connection before exceeding 64 entries |
| `__aura_read_chunk` | the runtime refuses a byte count outside 1 to 256 MiB |
| `__aura_read_lines` | the runtime refuses a count outside 1 to 2^20 and stops at the count |
| `__aura_read_all` | the runtime refuses a limit outside 0 to 256 MiB and fails when the body is larger than the limit |
| `__aura_read_text` | the text is the body read by the whole-body read, which refuses a limit outside 0 to 256 MiB and a larger body |

:::

::: details image: 10

| Function | Why it is trusted |
| --- | --- |
| `__aura_convert` | channel conversion emits target samples for each input pixel |
| `__aura_resize` | the resizer validates the filter and emits all channels at each target pixel |
| `__aura_crop` | the crop copies complete pixels from the selected rectangle |
| `__aura_flip` | a flip permutes the input pixels without adding or removing samples |
| `__aura_info` | the header reader reports format codes 0 to 5 or minus an error code from 1 to 3; a header has at least one pixel and 1 to 4 channels |
| `__aura_decode` | the runtime traps on a limit outside 1 to 2^29 - 1; a decoded image has at least one pixel, at most the limit, 1 to 4 channels and width * height * channels samples |
| `__aura_decode_gif_frames` | the runtime traps on limits outside 1 to 2^29 - 1 pixels and 1 to 65536 frames, and pushes one delay with each frame |
| `__aura_encode` | the runtime traps on a PNG level outside 0 to 9 or a JPEG quality outside 1 to 100, refuses GIF and WebP, and each encoder starts its file with the format's signature |
| `__aura_to_array` | the runtime builds the Array as [height, width, channels], or [channels, height, width] for planes |
| `__aura_from_array` | the runtime accepts only two or three axes with 1 to 4 channels and no empty side, and writes one sample per channel of each pixel |

:::

::: details numbers: 20

| Function | Why it is trusted |
| --- | --- |
| `__aura_big_compare` | the runtime compares the two integers with num-bigint's `cmp` |
| `__aura_dec_compare` | the runtime compares the two decimals by sign, size and digits |
| `__aura_big_bits` | the runtime counts the bits of the magnitude with num-bigint's `bits` |
| `__aura_big_add_words` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`) |
| `__aura_big_binary` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`); a negative power or shift count is refused with an error before any result |
| `__aura_big_pow_mod` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`) |
| `__aura_big_unary` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`); the factorial of a negative number is refused with an error |
| `__aura_big_parse` | the runtime refuses a radix outside 2..36 with an error, returns an empty list for text that is not an integer (an empty text among it), and otherwise the wire form |
| `__aura_big_format` | the runtime refuses a radix outside 2..36 with an error; num-bigint's to_str_radix writes at least one digit |
| `__aura_big_to_float` | num-bigint's to_f64 gives the nearest float, an infinity beyond the range, never NaN |
| `__aura_big_from_float` | the runtime returns an empty list exactly for NaN and the infinities, and otherwise the wire form of the truncated value |
| `__aura_dec_binary` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`); division refuses a digit count outside 1..1000000, and a power refuses a negative exponent, with an error before any result |
| `__aura_dec_round` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`); the runtime negates `places` first, which overflows only for the least int64 |
| `__aura_dec_integer` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`) |
| `__aura_dec_normalize` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`) |
| `__aura_dec_parse` | the runtime returns an empty list for text that is not a decimal (an empty text among it), and otherwise the wire form |
| `__aura_dec_format` | the runtime refuses `places` below -2 with an error; every decimal text it writes has at least one digit |
| `__aura_dec_to_float` | the runtime parses the exact decimal text with Rust's f64 parser, which rounds to the nearest float or an infinity and never gives NaN |
| `__aura_dec_from_float` | the runtime returns an empty list exactly for NaN and the infinities, and otherwise the wire form of the exact value |
| `__aura_dec_sqrt` | every result is the runtime's wire form: four header words and at least one magnitude word, a 0 or 1 sign flag, an exponent within MAX_EXPONENT = 2^62, and a magnitude that fits int64 when word 0 is 0 (numbers_host.rs `wire`); a digit count outside 1..1000000 is refused with an error |

:::

::: details path: 1

| Function | Why it is trusted |
| --- | --- |
| `join` | joining keeps the whole child: an absolute child replaces the base, and a relative one follows it |

:::

::: details random: 2

| Function | Why it is trusted |
| --- | --- |
| `secure_int` | the runtime draws from the operating system's secure source |
| `secure_bytes` | the runtime fills a new list from the operating system's secure source |

:::

::: details regex: 6

| Function | Why it is trusted |
| --- | --- |
| `__aura_count` | the runtime counts non-overlapping matches |
| `__aura_split` | the splitter always yields the final piece, even when empty |
| `__aura_matches` | each match contributes its start and end offsets |
| `__aura_captures` | a match lists each group's text and then one marker per group, group 0 included; no match gives an empty list |
| `__aura_group_index` | the runtime returns the position of the named group or -1 |
| `__aura_escape` | escaping keeps every character and adds backslashes before metacharacters |

:::

::: details sqlite: 11

| Function | Why it is trusted |
| --- | --- |
| `__aura_version` | rusqlite reports the bundled library's version, such as `3.45.0` |
| `__aura_open` | the SQLite adapter selects read-write, read-only or in-memory mode; a new connection gets a handle counted up from 1 |
| `__aura_changes` | SQLite's change count is never negative, and the adapter supplies zero on error |
| `__aura_execute` | the adapter returns SQLite's non-negative change count after the statement runs, and zero on error |
| `__aura_execute_named` | the adapter returns SQLite's non-negative change count after the statement runs, and zero on error |
| `__aura_prepare` | a prepared statement gets a handle counted up from 1 |
| `__aura_stmt_column_count` | SQLite counts output columns and the adapter supplies zero on error |
| `__aura_stmt_parameter_count` | SQLite reports the largest parameter index or zero, including zero on error |
| `__aura_stmt_execute` | the adapter returns SQLite's non-negative change count after the statement runs, and zero on error |
| `__aura_stmt_execute_named` | the adapter returns SQLite's non-negative change count after the statement runs, and zero on error |
| `__aura_tx_begin` | a new transaction gets a handle counted up from 1 |

:::

::: details tar: 12

| Function | Why it is trusted |
| --- | --- |
| `__aura_entry_read_all` | the archive reader checks the byte limit and returns zero or an archive error code |
| `__aura_entry_read_string` | the archive reader checks the byte limit and returns zero or an archive error code |
| `__aura_open_zst` | the Zstandard reader rejects a negative limit; a new reader gets an id of at least 1 from the archive table |
| `__aura_open_zst_bytes` | the Zstandard reader rejects a negative limit; a new reader gets an id of at least 1 from the archive table |
| `__aura_create_zst` | the Zstandard encoder rejects a level outside 1 to 19; a new writer gets an id of at least 1 from the archive table |
| `__aura_open` | a new reader gets an id of at least 1 from the archive table |
| `__aura_open_bytes` | a new reader gets an id of at least 1 from the archive table |
| `__aura_create` | the gzip encoder rejects a level outside 0 to 9; a new writer gets an id of at least 1 from the archive table |
| `__aura_next_entry` | a found entry gets an id of at least 1 from the archive table |
| `__aura_entries` | the host pushes one path, one link target and two metadata words, size and flags, for each entry |
| `__aura_entry_read_chunk` | the archive reader rejects a chunk size outside 1 to 64 MiB |
| `__aura_extract_all` | the archive extractor reports five counts on success |

:::

::: details time: 11

| Function | Why it is trusted |
| --- | --- |
| `__aura_now` | the runtime reads the system clock, clamps it to the years 1970 to 9999 and splits it at the second |
| `__aura_local_offset_minutes` | the runtime rounds the zone's offset down to minutes and clamps it inside one day |
| `__aura_monotonic` | the runtime adds one hour to the time since the process first asked |
| `__aura_duration_seconds` | the runtime divides the nanoseconds by 10^9, rounding down, and clamps to a quarter of int64 |
| `__aura_duration_nanos` | the runtime takes the Euclidean remainder of the nanoseconds by 10^9 |
| `__aura_parsed_nanos` | a parse keeps only nanoseconds inside the second, and the thread starts at 0 |
| `__aura_parsed_offset` | a parse keeps only offsets inside one day, and the thread starts at 0 |
| `__aura_rfc3339` | the runtime writes four year digits, five two-digit fields and their separators, and an offset of at least `Z` |
| `__aura_format` | the runtime copies a pattern without `%` directives unchanged, and gives empty text on failure |
| `__aura_parse_rfc3339` | RFC 3339 text needs a date, a `T`, a time and an offset, at least 20 characters |
| `__aura_parse` | a pattern parses only when it reads a year with `%Y` or `%y`, which takes at least two digits of text |

:::

::: details toml: 1

| Function | Why it is trusted |
| --- | --- |
| `is_valid` | an empty TOML document parses as an empty table |

:::

::: details tz: 9

| Function | Why it is trusted |
| --- | --- |
| `__aura_lookup` | the zone store uses zero-based indices with `UTC` at 0, and returns -1 for a missing zone and for an empty name |
| `__aura_local` | the local zone is an index into the zone store or -1 on failure |
| `__aura_offset_info` | Jiff offsets range from minus 25:59:59 to plus 25:59:59 |
| `__aura_name` | a zone name is `UTC` or the canonical IANA name it was looked up by, never empty |
| `__aura_available` | the zone list is only read, so the call takes kind 0 |
| `__aura_resolve` | a resolved instant is checked against the years 1 to 9999 and keeps its nanoseconds; Jiff offsets stay inside 25:59:59; status 0 needs valid calendar fields |
| `__aura_format` | the runtime copies a pattern without `%` directives unchanged |
| `__aura_iso_string` | the runtime writes a four-digit year, five two-digit fields, a signed offset of at least six characters and the bracketed zone name |
| `__aura_parse` | a parse needs a year from `%Y` or `%y`, at least two digits of text; a parsed instant is checked against the years 1 to 9999, its fraction keeps nine digits and Jiff offsets stay inside 25:59:59 |

:::

::: details zip: 10

| Function | Why it is trusted |
| --- | --- |
| `__aura_entry_read_all` | the archive reader checks the byte limit and returns zero or an archive error code |
| `__aura_read_entry` | the archive reader checks the byte limit and returns zero or an archive error code |
| `__aura_read_entry_string` | the archive reader checks the byte limit and returns zero or an archive error code |
| `__aura_open` | a new reader gets an id of at least 1 from the archive table |
| `__aura_open_bytes` | a new reader gets an id of at least 1 from the archive table |
| `__aura_create` | a new writer gets an id of at least 1 from the archive table |
| `__aura_open_entry` | a new entry stream gets an id of at least 1 from the archive table |
| `__aura_entries` | the host pushes one name and four metadata words, size, compressed size, flags and method, for each entry |
| `__aura_entry_read_chunk` | the archive reader rejects a chunk size outside 1 to 64 MiB |
| `__aura_extract_all` | the archive extractor reports five counts on success |

:::

::: details zstd: 5

| Function | Why it is trusted |
| --- | --- |
| `compress` | a complete Zstandard frame includes a header even for empty input |
| `__aura_decompress` | the decoder rejects a limit below zero or above the 2 GiB list size limit |
| `__aura_open` | the decoder rejects a negative limit; a new stream gets an id of at least 1 from a counter that starts at 1 |
| `__aura_read_chunk` | the stream reader rejects a chunk size outside 1 to 64 MiB |
| `__aura_create` | the encoder rejects a level outside 1 to 19; a new stream gets an id of at least 1 from a counter that starts at 1 |

:::

### Library Functions Written in Aura

132 library functions in 16 modules.

::: details collections: 23

| Function | Why it is trusted |
| --- | --- |
| `Deque.pop_front` | an empty queue traps by design at `list.pop`; otherwise `refill` moves half of the back values to the front first, so the pop finds a value |
| `Deque.pop_back` | an empty queue traps by design at `list.pop`; otherwise `refill` moves half of the front values to the back first, so the pop finds a value |
| `Deque.get` | the verifier does not model the `Lookup` values built here or returned by `list.get` and the host store; a value is found only at a valid position of a non-empty queue |
| `Deque.at` | an invalid index traps by design with AU4003 through `list.pop` on an empty list; a valid one returns the element `get` found |
| `Heap.from_list` | whether the runtime has a store for the item type is not modeled; both representations start ascending, and the sift starts at an index at least zero |
| `Heap.peek` | the verifier does not model the `Lookup` that `list.get` and the host store return; a value is found only in a non-empty heap |
| `Heap.pop` | an empty heap traps by design at `swap(0, -1)`; a non-empty one swaps its first and last items, pops the last, and sifts from index 0 |
| `Node.contains` | an internal node has exactly one more child than keys and `lower_bound` returns at most the key count, so `children[position]` is in range |
| `Node.get` | an internal node has exactly one more child than keys and `lower_bound` returns at most the key count, so `children[position]` is in range |
| `Node.entry` | the verifier does not model the `Lookup` that `list.get` returns; an entry is found only at a valid index of `keys`, so `keys` is not empty |
| `Node.bound` | an internal node has exactly one more child than keys and `lower_bound` returns at most the key count, so `children[position]` is in range |
| `Node.grow_root` | `values` runs parallel to `keys`, so it has a value to pop for each key moved |
| `Node.split` | callers split only a full child (eleven keys and values, and none or twelve children), so the pops at 6 and the median pop are in range |
| `Node.insert` | an internal node has exactly one more child than keys and `lower_bound` returns at most the key count, so `children[position]` is in range; `values` runs parallel to `keys` |
| `Node.rebalance` | `index` names a child of an internal node, whose siblings hold at least five keys, so each index, pop and set is in range |
| `Node.extract_last` | it runs only on a node of a valid tree, which holds at least five keys, with `values` parallel to `keys`, so the pops find an entry |
| `Node.remove` | an internal node has exactly one more child than keys and `lower_bound` returns at most the key count, so `children[position]` is in range; `values` runs parallel to `keys` |
| `Node.collect_range` | an internal node has exactly one more child than keys and `lower_bound` returns at most the key count, so `children[position]` is in range |
| `Node.drain` | `values` runs parallel to `keys`, so each key popped has a value to pop |
| `SortedMap.len` | `count` goes up by one for each new key and down by one for each removed key |
| `SortedMap.set` | `count` counts the entries held in memory, so it stays far below the int64 limit |
| `SortedMap.remove` | `count` counts the entries held in memory and drops only when an entry is removed, so it stays at least one before the decrement |
| `only_key` | the verifier does not model a `Lookup` built from a `match` on another; the result is Found only when `pair` is |

:::

::: details csv: 5

| Function | Why it is trusted |
| --- | --- |
| `decode_field` | `str.from_bytes` reports an invalid UTF-8 index inside `field`, so each position is in range, and line and column count bytes of one input, far below 2^63 |
| `Reader.read_byte` | `fs.File.read_chunk` returns `None` at the end of the file and a non-empty chunk otherwise, so the offset is inside the chunk at the read |
| `Reader.record` | line, column and the record's byte count grow by one per byte read from one input, so they stay far below 2^63 |
| `format_record` | size counts the output bytes and stops at the 64 MiB limit, so the sums and concatenations stay far below the integer and string limits |
| `stringify` | the total counts output bytes and stops at the 64 MiB limit, so it stays far below 2^63 |

:::

::: details http: 2

| Function | Why it is trusted |
| --- | --- |
| `Response.read_event` | the runtime names an event without an `event` field `message`; `__aura_read_event` has no host contract, so compiled code can take its tuple apart in place |
| `Client.send` | the host send names `iter.Generator` in its signature, which a host contract cannot import; the runtime fails a request to an empty URL, parses a three-digit status, sends headers as name and value pairs, and reports the parsed final URL |

:::

::: details image: 4

| Function | Why it is trusted |
| --- | --- |
| `Image.filled` | the assertions validate the shape and list repetition writes one sample per channel of each pixel |
| `Image.get` | the `requires` keep the coordinates inside the image; checked index arithmetic and the list bounds check guard each sample |
| `Image.set` | the `requires` keep the coordinates inside the image; checked index arithmetic and the list bounds check guard each sample |
| `format_of` | path.extension has no contract yet; it returns the text after the last dot of the file name, so a named format needs a dot in the path |

:::

::: details iter: 3

| Function | Why it is trusted |
| --- | --- |
| `EnumerateIter.next` | the position grows by one per item yielded, so it stays far below 2^63 |
| `RangeIter.next` | the differences are taken in int128, where two int64 values cannot overflow, and the next value lies between the current one and the stop |
| `range_iter` | a zero step stops at the `assert`, as `range` does, so callers need not prove it |

:::

::: details json: 2

| Function | Why it is trusted |
| --- | --- |
| `__decode_float64` | `__fits_significand` admits only integers whose odd part fits the 53-bit significand, which convert to `float64` exactly |
| `__decode_float32` | `__fits_significand` admits only integers whose odd part fits the 24-bit significand, which convert to `float32` exactly |

:::

::: details numbers: 9

| Function | Why it is trusted |
| --- | --- |
| `BigInt.sign` | a list storage is always a host wire of at least five words whose word 1 is the sign flag (numbers_host.rs), and zero is always the scalar 0; the verifier does not follow the int64 \| list[uint64] storage union |
| `BigInt.is_even` | a list storage is always a host wire of at least five words whose word 4 is the lowest magnitude word (numbers_host.rs); the verifier does not follow the int64 \| list[uint64] storage union |
| `Decimal.power` | a small decimal's exponent is kept within 2^62 in magnitude by small_decimal, and a list storage is a host wire whose exponent the host keeps within MAX_EXPONENT = 2^62 (numbers_host.rs); the verifier does not follow the SmallDecimal \| list[uint64] storage union |
| `Decimal.sign` | a list storage is always a host wire of at least five words whose word 1 is the sign flag (numbers_host.rs); the verifier does not follow the SmallDecimal \| list[uint64] storage union |
| `abs` | math.hypot is not modeled by the verifier; an IEEE hypot is never negative |
| `arg` | math.atan2 is not modeled by the verifier; an IEEE atan2 lies in [-pi, pi] or is NaN |
| `sqrt` | the divisions by x and y are proved; the last two divide by 2 * root, where root = sqrt(max(x, y)) * sqrt(a factor of at least 1/2) is positive or NaN once the both-zero and infinite inputs have returned, which the verifier cannot show without a model of math.sqrt |
| `pow` | the zero cases return before any math; the other path passes exp the product of log(self) and exponent, whose finite imaginary part the verifier cannot show without a model of math.log and math.atan2, and exp checks it when it runs |
| `Complex.div` | float division traps on a zero divisor, and so does this: the scaled path divides by norm = x^2 + y^2 &gt;= 1 and by scale &gt; 0, which the verifier cannot show without a model of max and abs; the fallback runs only for a zero or nonfinite divisor, where it divides by a divisor part exactly as scalar / would, trapping for a zero divisor (and also for NaN + 0i, whose real/imaginary ratio divides by the zero part) |

:::

::: details prelude: 8

| Function | Why it is trusted |
| --- | --- |
| `int8.add` | self + rhs is the builtin int8 +, which traps on int8 overflow by design; the trait method adds no other failure |
| `int16.add` | self + rhs is the builtin int16 +, which traps on int16 overflow by design; the trait method adds no other failure |
| `int32.add` | self + rhs is the builtin int32 +, which traps on int32 overflow by design; the trait method adds no other failure |
| `int64.add` | self + rhs is the builtin int64 +, which traps on int64 overflow by design; the trait method adds no other failure |
| `uint8.add` | self + rhs is the builtin uint8 +, which traps on uint8 overflow by design; the trait method adds no other failure |
| `uint16.add` | self + rhs is the builtin uint16 +, which traps on uint16 overflow by design; the trait method adds no other failure |
| `uint32.add` | self + rhs is the builtin uint32 +, which traps on uint32 overflow by design; the trait method adds no other failure |
| `uint64.add` | self + rhs is the builtin uint64 +, which traps on uint64 overflow by design; the trait method adds no other failure |

:::

::: details regex: 2

| Function | Why it is trusted |
| --- | --- |
| `find` | the host converts the match's byte offsets to scalar offsets inside `text`, and a match ends at or after its start |
| `matches` | the host returns a start and an end scalar offset for each match, with 0 &lt;= start &lt;= end &lt;= len(text), so each slice is in range |

:::

::: details simd: 14

| Function | Why it is trusted |
| --- | --- |
| `F64x2.div` | each lane is the builtin float64 /, which traps on a zero divisor lane exactly like scalar /; no other failure |
| `F64x4.div` | each lane is the builtin float64 /, which traps on a zero divisor lane exactly like scalar /; no other failure |
| `F32x4.div` | each lane is the builtin float32 /, which traps on a zero divisor lane exactly like scalar /; no other failure |
| `F32x8.div` | each lane is the builtin float32 /, which traps on a zero divisor lane exactly like scalar /; no other failure |
| `sum` | each pairwise add is the builtin int64 +, which traps on overflow exactly like scalar + |
| `I64x2.add` | each lane is the builtin int64 +, which traps on int64 overflow exactly like scalar +; no other failure |
| `I64x2.sub` | each lane is the builtin int64 -, which traps on int64 overflow exactly like scalar -; no other failure |
| `I64x2.mul` | each lane is the builtin int64 *, which traps on int64 overflow exactly like scalar *; no other failure |
| `I64x2.neg` | each lane is the builtin int64 unary -, which traps only when the lane is the int64 minimum, exactly like scalar - |
| `sum` | each pairwise add is the builtin int64 +, which traps on overflow exactly like scalar + |
| `I64x4.add` | each lane is the builtin int64 +, which traps on int64 overflow exactly like scalar +; no other failure |
| `I64x4.sub` | each lane is the builtin int64 -, which traps on int64 overflow exactly like scalar -; no other failure |
| `I64x4.mul` | each lane is the builtin int64 *, which traps on int64 overflow exactly like scalar *; no other failure |
| `I64x4.neg` | each lane is the builtin int64 unary -, which traps only when the lane is the int64 minimum, exactly like scalar - |

:::

::: details sqlite: 1

| Function | Why it is trusted |
| --- | --- |
| `unpack_rows` | the host packs `row_count` rows of `len(tags) // row_count` cells, with one int, float, text or blob entry for each tag of that kind, so every index stays below its list's length |

:::

::: details sync: 1

| Function | Why it is trusted |
| --- | --- |
| `len` | the length of the locked `dict`, which is never negative |

:::

::: details tensor: 52

| Function | Why it is trusted |
| --- | --- |
| `Tensor.shape` | the host gives a tensor's shape; every tensor has at least one axis (the runtime rejects rank 0) and no negative dimension |
| `Tensor.len` | the host gives a tensor's element count, the product of its dimensions, which are never negative |
| `Tensor.device` | the host gives the kind of the device a tensor lives on: 0 (CPU), 1 (Metal) or 2 (CUDA) |
| `Tensor.index_select` | the host operation gives the tensor with the shape of `indices` in place of axis `dim` |
| `Tensor.index_add` | the host operation gives the tensor with one axis of `size` in place of the axes of `indices` |
| `Tensor.argmax` | the host operation gives the shape without axis `dim`, or `[1]` when no axis is left |
| `Tensor.argmin` | the host operation gives the shape without axis `dim`, or `[1]` when no axis is left |
| `Tensor.gradient` | the host operation gives the gradient with respect to `of`, which has the shape of `of` |
| `Tensor.to_int32` | the host operation gives every element converted, in the same shape |
| `Tensor.to_int64` | the host operation gives every element converted, in the same shape |
| `Tensor.to_float16` | the host operation gives every element converted, in the same shape |
| `Tensor.to_bfloat16` | the host operation gives every element converted, in the same shape |
| `Tensor.to_float32` | the host operation gives every element converted, in the same shape |
| `Tensor.to_float64` | the host operation gives every element converted, in the same shape |
| `compiled_plans` | the host counts the plans the CUDA device has compiled |
| `weight_names` | the host reads the file; each error it gives is a formatted message naming the file or tensor, never empty |
| `load_float32` | the host loads the tensor; each error it gives is a formatted message naming the file or tensor, never empty |
| `load_float16` | the host loads the tensor; each error it gives is a formatted message naming the file or tensor, never empty |
| `load_bfloat16` | the host loads the tensor; each error it gives is a formatted message naming the file or tensor, never empty |
| `load_int64` | the host loads the tensor; each error it gives is a formatted message naming the file or tensor, never empty |
| `PackedTensor.device` | the host gives the kind of the device a tensor lives on: 0 (CPU), 1 (Metal) or 2 (CUDA) |
| `PackedTensor.linear` | the host operation keeps every axis of `x` but the last, which becomes `outputs` |
| `PackedTensor.rows` | the host operation gives the shape of `indices` with one more axis of `inputs` |
| `PackedTensor.to_float32` | the host operation gives the `[outputs, inputs]` matrix |
| `load_packed` | the host reads the matrix and gives the three numbers that describe it, the last two at least 1; each error it gives is a formatted message naming the file or tensor, never empty |
| `gguf_ints` | the host reads the file; each error it gives is a formatted message naming the file or key, never empty |
| `gguf_floats` | the host reads the file; each error it gives is a formatted message naming the file or key, never empty |
| `gguf_strings` | the host reads the file; each error it gives is a formatted message naming the file or key, never empty |
| `Linear.__init__` | `in_features as float64` is exact only up to 2^53 (and at some larger values), which the verifier cannot bound; that conversion check stays at run time, and the division is by `sqrt(in_features) >= 1` |
| `Linear.forward` | `weight` is the `[in_features, out_features]` matrix `__init__` makes, and a parameter keeps its shape; only a `weight` field replaced by hand with a tensor of fewer axes fails the index check, which stays at run time. The result is reshaped to the shape of `x` with a new last axis |
| `Embedding.forward` | `index_select` puts the shape of `indices` in place of the first axis of the weight, which has at least one axis, and the verifier does not model `index_select` |
| `dropout` | `rand` of the shape of `x` compared with one element has the shape of `x`, as has `x / (1 - p)`, and `where` broadcasts them with one element; the verifier does not model the shapes of tensor parameters inside module `tensor` |
| `linear` | the result is reshaped to the shape of `x` with the last axis replaced by `weight.shape()[1]`, which has no `-1` since no dimension is negative; the verifier does not model the shapes of tensor parameters inside module `tensor`, so the index checks stay at run time |
| `layer_norm` | every step broadcasts `x` with tensors that keep its rank or with `weight` and `bias`, so the result has at least the axes of `x`; the host steps that widen a `float16` tensor and narrow the result keep the shape, and the verifier does not model them |
| `rms_norm` | every step broadcasts `x` with tensors that keep its rank or with `weight`, so the result has at least the axes of `x`; the host steps that widen a 16-bit float tensor and narrow the result keep the shape, and the verifier does not model them |
| `RotaryTable.rotate` | `index_select` gives a row of the table for each position; the verifier does not model the shapes of tensors inside module `tensor` |
| `rotary_rates` | the verifier does not model `**` on floats; a base above zero and an exponent from -1 to 0 give a finite number |
| `rotary_table` | a position below 2^24 times a rate of at most a million is finite, as `math.cos` and `math.sin` ask; the solver does not decide products of floats in time |
| `write_pages` | the host gives a cache of the same shape |
| `paged_attention` | the host gives one vector for each query |
| `sample` | the host gives one token for each row of `scores` |
| `scaled_dot_product_attention` | `shape[rank - 1] as float64` is exact only up to 2^53, and a last axis of length zero makes the scale divide by zero; the verifier cannot bound the host's dimensions, so those checks stay at run time. The result is a product with `value`, so a matrix `value` gives its last axis |
| `MultiheadAttention.split` | `x` comes from a `Linear` layer applied to the `[batch, length, width]` input, so it has three axes; a tensor with fewer fails the index check, which stays at run time |
| `MultiheadAttention.forward` | `split` gives tensors of four axes, which meet the `requires` of `scaled_dot_product_attention`; the verifier does not model the shapes of tensors inside module `tensor`, so that check stays at run time. The output layer keeps the rank of `x` |
| `top_mask` | with no step taken the result compares two one-element tensors; with a step, `one_hot` of `argmax` over the last axis rebuilds the shape of `x` when it has two axes or more, and `where` and `+` keep it; the verifier does not model the shapes of tensor parameters inside module `tensor` |
| `MixtureOfExperts.weights` | the gate keeps the rank of `x`, and `top_mask`, `where` and `softmax` give at least the axes of their operand; the verifier does not model the shapes of tensor parameters inside module `tensor` |
| `MixtureOfExperts.forward` | `__init__` gives `narrow` one layer for each layer of `wide`; only fields replaced by hand with lists of other lengths fail the index check, which stays at run time |
| `windows` | the products `height * width`, `rows * columns` and `kernel_height * kernel_width` are bounded only by the host's limits on a tensor's size, which the verifier does not model (a tensor with an empty axis may have other huge ones); those overflow checks stay at run time |
| `conv2d` | the products of dimensions `kernel[1] * kernel[2] * kernel[3]` and `shape[0] * rows * columns` are bounded only by the host's limits on a tensor's size, which the verifier does not model; those overflow checks stay at run time. The result is reshaped to `[batch, out_channels, rows, columns]` |
| `max_pool2d` | the result is reshaped to `[batch, channels, rows, columns]`; the verifier does not model the shapes of tensor parameters inside module `tensor`, so the index checks on `shape` stay at run time |
| `avg_pool2d` | the result is reshaped to `[batch, channels, rows, columns]`; the verifier does not model the shapes of tensor parameters inside module `tensor`, so the index checks on `shape` stay at run time |
| `Conv2d.__init__` | the product `in_channels * kernel_size * kernel_size` and its conversion to float64 are bounded only by the weight tensor's size, which the verifier does not model; those overflow and exactness checks stay at run time, and the division is by a square root of at least 1 |
| `Conv2d.forward` | the stride and padding are public fields that nothing constrains, and the weight a parameter the verifier cannot see the shape of, so the `requires` of `conv2d`, the host's rules for a window, is checked at run time on each call; an impl cannot add a `requires` its trait lacks |
| `MaxPool2d.forward` | the kernel size, stride and padding are public fields that nothing constrains, so the `requires` of `max_pool2d`, the host's rules for a window, is checked at run time on each call; an impl cannot add a `requires` its trait lacks |
| `AvgPool2d.forward` | the kernel size, stride and padding are public fields that nothing constrains, so the `requires` of `avg_pool2d`, the host's rules for a window, is checked at run time on each call; an impl cannot add a `requires` its trait lacks |
| `BatchNorm2d.forward` | the input is a `[batch, channels, height, width]` tensor, whose products of dimensions the verifier cannot bound and whose element count it cannot convert to a float exactly; the index, overflow and exactness checks stay at run time, as an impl cannot add a `requires` its trait lacks |
| `AdamW.step` | `__init__` gives `first` and `second` one entry for each parameter and this method rebuilds them with `count` entries, so the indexes are in range; `beta1` and `beta2` are the private constants 0.9 and 0.999, so after the update `power1` and `power2` are below 1 and `1 - power` is not zero. A class invariant cannot state this: other modules do not model private fields |
| `reduce` | `__aura_reduce` with a lane stops the run unless the lane names an axis of `node`, so `shape[lane]`, or `shape[lane + rank]` for a negative lane, is in range when it is written; the shape comes from the host, so the verifier cannot see it |
| `cross_entropy` | `shape[0] as float64` is exact only up to 2^53 and an empty batch divides by zero; the verifier cannot bound the host's dimensions, so those checks stay at run time. The sum over every element has the shape `[1]`, which the scale of one element keeps |
| `where` | the host operation gives the broadcast of the three shapes, which has as many axes as the largest |

:::

::: details time: 2

| Function | Why it is trusted |
| --- | --- |
| `add` | the assert traps by design when the result leaves the years 1 to 9999; past it the invariants hold |
| `sub` | negating a Duration traps only for the smallest one, which no real amount is, and add keeps the offset |

:::

::: details tz: 1

| Function | Why it is trusted |
| --- | --- |
| `available` | the runtime sorts the database's zone names and removes duplicates; the host contract cannot state it, since a forall in a host contract does not lower yet |

:::

::: details xml: 3

| Function | Why it is trusted |
| --- | --- |
| `parse` | a document needs a root element, so the host parser rejects empty text |
| `dumps` | a serialized element has at least its tag, such as `<a/>` |
| `find` | the host returns the element itself for an empty path |

:::

<!-- trusted-functions:end -->

Design record: [ADR-0340](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0340-trust-page.md).
