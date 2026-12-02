# C Libraries

`aura build --lib` builds an Aura program as a C library: a shared library
(`.so`, `.dylib`, `.dll`) or a static one (`.a`, `.lib`). C, C++, Python
and any other language that calls C functions can then call its
`export "C"` functions. The build also writes a C header.

```sh
aura build --lib -o libstats.so stats.au       # Linux
aura build --lib -o libstats.dylib stats.au    # macOS
aura build --lib -o stats.dll stats.au         # Windows, with stats.lib to link against
aura build --lib -o libstats.a stats.au        # a static library
```

The library holds the Aura runtime, so the exported functions may use
everything a program may: text, collections, tasks, files, the network.

## Exporting Functions

Mark each function C calls with `export "C"`. A library needs at least one.

```aura
export "C" def mean(total: float64, count: int64) -> float64:
    requires count > 0
    return total / (count as float64)

export "C" def divide(a: int64, b: int64, remainder: mut int64) -> int64:
    requires a >= 0 and b > 0
    ensures 0 <= remainder and remainder < b
    remainder = a % b
    return a // b

export "C" def greet(name: str) -> str:
    return f"Hello, {name}!"
```

| Aura | C parameter | C result |
| --- | --- | --- |
| `bool` | `bool` | `bool` |
| `int8` to `int64`, `int` | `int8_t` to `int64_t` | the same |
| `uint8` to `uint64` | `uint8_t` to `uint64_t` | the same |
| `float32`, `float64` | `float`, `double` | the same |
| `mut` of a scalar above | a pointer to it, such as `int64_t *` | not allowed |
| `str` | `const char *`: UTF-8 text ending in a NUL byte | `char *`, which the caller frees |
| `None` | not allowed | `void` |

The shape rules of [Exported Functions](/manual/freestanding#exported-functions)
apply: a module-level function with a body, no type parameters, no
defaults and no decorators. The symbol is the function's name. A function
without `export` stays inside the library, and the exported functions may
call it.

Pass any other address as a `uint64`. A `str` argument is copied when the call starts. Text that is not valid
UTF-8, or a null pointer, makes the call fail. A `mut` argument may be a
null pointer: the function then reads and writes a zero that C never sees.

## The Header

The header is the output path with the extension `.h`, or the path given
with `--header`. For the functions above it declares:

```c
int stats_init(void);
void stats_shutdown(void);
const char *stats_last_error(void);
void stats_free(char *text);

double mean(double total, int64_t count);
int64_t divide(int64_t a, int64_t b, int64_t *remainder);
char *greet(const char *name);
```

The four functions before the exports are the library's own. Their prefix
is the library name: the output file's name without its extension and
without a leading `lib`, with any character that C does not allow in a
name changed to `_`. `--name` sets another one.

| Function | Use |
| --- | --- |
| `<name>_init()` | Starts the runtime. The first call starts it otherwise. Returns 0, or 1 with the reason in `<name>_last_error()`. |
| `<name>_shutdown()` | Stops the runtime. Calls made afterwards fail. Call it before a program unloads the library, and never while a call runs. |
| `<name>_last_error()` | The reason this thread's last call failed, or `NULL` after a call that succeeded. The text is valid until the thread's next call. |
| `<name>_free(text)` | Frees text an exported function returned. `NULL` is ignored. |

## Failures

A trap in an exported function never crashes the program that called it.
The call returns zero, `false`, or `NULL`, and `<name>_last_error()`
returns the diagnostic as Aura prints it:

```c
double nothing = mean(0.0, 0);
const char *error = stats_last_error();
if (error != NULL) {
    fprintf(stderr, "%s\n", error);
}
```

A `mut` argument keeps the value it had when a call fails.

A `requires` clause on an exported function is checked at every call,
because `aura verify` cannot see the C code that calls it. A call that
breaks it fails with `AU4009` like any other trap. `aura verify` proves
the exported function's own body and its `ensures` clauses as usual.

## Calling From C

Link against the library and include the header:

```sh
cc main.c -I. -L. -lstats -Wl,-rpath,'$ORIGIN' -o main   # Linux
cc main.c -I. -L. -lstats -Wl,-rpath,@loader_path -o main # macOS
cl main.c stats.lib                                       # Windows
```

On Windows the build writes the import library `stats.lib` beside
`stats.dll`. The program finds the DLL in its own directory or on `PATH`.

A static library holds the program's code and the whole runtime, so a C
program links it with the system libraries the runtime uses. The header
lists them on a line that begins `Link ... with these system libraries`,
for example on Linux:

```sh
cc main.c -I. libstats.a -lgcc_s -lutil -lrt -lpthread -lm -ldl -lc -o main
```

## Calling From Python

`ctypes` loads the shared library. Declare each function's argument and
result types. Read returned text as an address, so that it can be freed:

```python
import ctypes

lib = ctypes.CDLL("./libstats.so")
lib.mean.argtypes = [ctypes.c_double, ctypes.c_int64]
lib.mean.restype = ctypes.c_double
lib.greet.argtypes = [ctypes.c_char_p]
lib.greet.restype = ctypes.c_void_p
lib.stats_free.argtypes = [ctypes.c_void_p]

print(lib.mean(10.0, 4))
address = lib.greet("Python".encode())
print(ctypes.string_at(address).decode())
lib.stats_free(address)
```

A `restype` of `ctypes.c_char_p` copies the text into a Python string and
loses the address, so the library's copy is never freed.

## Threads And The Runtime

Any thread may call an exported function, and several threads may call at
once. Each call runs as an Aura task on the library's own worker threads,
which the first call or `<name>_init()` starts. The calling thread waits
for the task to end. `AURA_WORKERS` sets the number of workers, as it
does for a program.

So the code a call reaches may start tasks, sleep, wait on queues, and do
I/O. A call costs about 3 microseconds more than the work it does,
because the call crosses to a worker thread and back. Pass a large piece
of work per call, not one number at a time.

A call made from a thread that already runs Aura code, such as a C
function that Aura code called and that calls back into the library,
runs on that thread instead.

Output that Aura code prints goes to the process's standard output, but
through its own buffer. A line appears when it is complete.
`<name>_shutdown()` writes a last line that has no newline.

## Shared And Static Libraries

| | Shared | Static |
| --- | --- | --- |
| Extension | `.so`, `.dylib`, `.dll` | `.a`, `.lib` |
| Exports | the exported functions and the library's own four | every symbol of the program and the runtime |
| Several Aura libraries in one program | yes: each keeps its runtime to itself | no: their runtimes define the same symbols |
| Linking | the library alone | the library and the system libraries in its header |

A shared library on Linux and macOS records the run paths of the native
libraries its packages name under `[ffi]`, as a program does.

## Limits

- `aura build --lib` builds for the machine it runs on. `--target` and
  `--debug` do not apply to it.
- Lists, dictionaries, classes and closures do not cross the boundary. Pass
  text, numbers, and addresses as `uint64`. See [Foreign Function Interface](/manual/ffi)
  for calling C from Aura.
- A library cannot hold top-level statements, because no program runs
  them. A `main` function is allowed: it is an ordinary function there.
- The runtime does not start again after `<name>_shutdown()`.

The checks a library build makes report `AU2098`. See
[Diagnostics](/manual/diagnostics).

Design record: [ADR-0205](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0205-c-libraries.md).
