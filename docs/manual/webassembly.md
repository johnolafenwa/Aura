# WebAssembly

Build a command for Wasmtime with `wasm32-wasip1`. Choose
`wasm32-unknown-unknown` and `--lib` to call Aura from a browser or Node.js.

## Setup

Start in an Aura source checkout with [the compiler built from source](https://github.com/johnolafenwa/Aura/blob/main/CONTRIBUTING.md)
and `aura` on your path. Install the target libraries once.

```sh
bash scripts/install-wasm.sh
```

The script installs both Rust targets and builds the Aura runtime for them.
The compiler uses LLVM's WebAssembly backend and the Rust toolchain's
`wasm-ld` linker. Keep `rustc` on your path. Aura looks for the runtime in
`AURA_WASM_RUNTIME_DIR`, then `CARGO_TARGET_DIR`, then the checkout's
`target` directory. Set the variable to the directory that contains both
target directories.

By default, `aura build` replaces the source file's extension with
`.wasm`. Set `-o` to choose another output path. If the build reports
`AU3101`, check that only the library uses `--lib`. Omit `--debug` and
`--target-cpu` for both targets. A WebAssembly library also rejects
`--name` and `--header`. Its entry points use the names in your source
and the build writes no C header.

## Run a Command

A command starts in a parameterless `main`. Return `None` for success or
`int32` for an exit code. Put executable statements inside functions.
Install [Wasmtime](https://wasmtime.dev/) to run this program.

<<< ../../examples/webassembly/hello.au{aura}

```sh
aura build --target wasm32-wasip1 -o hello.wasm examples/webassembly/hello.au
wasmtime hello.wasm
```

The command prints `Hello, WebAssembly!`. Wasmtime supplies the WebAssembly
System Interface (WASI) Preview 1 imports directly. You can run the
`.wasm` file without converting it to a component.

## Call a Library

Mark each entry point with `export "C" def`. A library needs no `main`.
Use scalar or `str` parameters and results, or return `None`. An export
cannot take a `mut` parameter. The runtime reserves names starting with
`aura_`, plus `memory`, `memcpy`, `memset` and `memmove`.

<<< ../../examples/webassembly/exports.au{aura}

```sh
aura build --target wasm32-unknown-unknown --lib -o exports.wasm examples/webassembly/exports.au
```

The module has no imports. Save this as `call.mjs` beside `exports.wasm`
and run `node call.mjs`.

```js
import { readFile } from "node:fs/promises"

const bytes = await readFile(new URL("./exports.wasm", import.meta.url))
const { instance } = await WebAssembly.instantiate(bytes, {})
const api = instance.exports
console.log(api.add(19, 23)) // 42n
```

In a browser, load the same module with
`const bytes = await (await fetch("./exports.wasm")).arrayBuffer()`.
The example adds two 32-bit integers and returns a 64-bit sum.

| Aura | WebAssembly | JavaScript |
| --- | --- | --- |
| `bool` | `i32` | `0` or `1` |
| Signed and unsigned integers through 32 bits | `i32` | `Number` |
| `int64`, `uint64` | `i64` | `BigInt` |
| `float32`, `float64` | `f32`, `f64` | `Number` |
| `str` | `i32` | Offset into memory |
| `None` result | No value | `undefined` |

JavaScript reads integer results as signed. For an unsigned result, use
`value >>> 0` for `uint32` or `BigInt.asUintN(64, value)` for `uint64`.

## Passing Text

A `str` crosses the boundary as a 32-bit offset into the exported
`memory`. The host writes UTF-8 bytes followed by one zero byte. Request
the exact byte count including that terminator. The allocator fills the
buffer with zeroes and returns zero on failure. Pass only live offsets
from this instance. Invalid UTF-8 or a missing terminator traps.

Append this code to `call.mjs` to send a string and read the result.

```js
const text = new TextEncoder().encode("café")
const input = api.aura_wasm_alloc(text.length + 1) >>> 0
if (!input) throw new Error("Allocation failed")
const buffer = new Uint8Array(api.memory.buffer, input, text.length)
buffer.set(text)

const output = api.echo(input) >>> 0
const length = api.aura_wasm_len(output)
const result = new Uint8Array(api.memory.buffer, output, length)
console.log(new TextDecoder().decode(result)) // café
api.aura_wasm_free(output)
api.aura_wasm_free(input)
```

The call borrows the input and returns an owned reference. Release each
reference once, even when the offsets are equal. Write only to a fresh
input buffer. The length excludes the terminator and counts embedded zero
bytes. The `>>> 0` conversion reads a WebAssembly integer as an unsigned
offset. Create a fresh view after a call that can grow memory because
growth can detach the old buffer.

## Runtime Limits

Both targets use the [freestanding subset](/manual/freestanding#what-a-freestanding-program-may-hold).
Build with `--target` alone for a command and add `--lib` for a library.
The `--freestanding` flag selects a relocatable object build.

| Feature | Command | Library |
| --- | --- | --- |
| Heap, text, lists and dictionaries | Freestanding operations | Freestanding operations |
| Closures | Unsupported | Unsupported |
| Tasks and threads | Unsupported | Unsupported |
| Failed checks | Trap | Trap |
| Standard output | `print` of text or a scalar | Unsupported |
| Files | `fs.exists` | Unsupported |
| Environment | `sys.env` | Unsupported |
| Clocks | `sys.unix_time_ms` and `sys.monotonic_time_ms` | Unsupported |

A failed check stops the current call. In JavaScript the call throws
`WebAssembly.RuntimeError`. Discard the instance after a trap.

Wasmtime exposes only the directories and environment variables you grant
to the command. For example, `wasmtime run --dir . --env MODE=test app.wasm`
grants access to the current directory and sets `MODE`.

See [WebAssembly diagnostics](/manual/diagnostics#webassembly-codes) for
unsupported imports, entry point errors and linker failures.

## File Size

These are the linked files from the commands above on x86-64 Linux with
LLVM 22.1.2 and Rust 1.95.0. Sizes depend on the runtime functions the
program uses. They exclude the host and its memory.

| File | Bytes |
| --- | ---: |
| `hello.wasm` | 49,710 |
| `exports.wasm` | 17,322 |

## Design Record

- [WebAssembly Targets](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0278-webassembly-targets.md)
- [Library Exports](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0279-webassembly-library-abi.md)
- [WASI Command Runtime](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0280-wasi-command-runtime.md)
