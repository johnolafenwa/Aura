# A Library for Other Languages

The first section of this chapter called C from Aura. Often you want the
opposite: a C program, or a Python script, already exists, and you want one
piece of it written in Aura. Rewriting the whole program is rarely an
option. What you need is a library that the existing code can load and call
like any other C library. `aura build --lib` builds one.

## Exporting a function

We met `export "C"` in the last section, where it marked the entry points of
a freestanding program. A hosted program uses the same marker. Let's write a
small statistics library and save it as *stats.au*:

```aura
export "C" def mean(total: float64, count: int64) -> float64:
    requires count > 0
    requires count <= 9_007_199_254_740_992
    return total / (count as float64)

export "C" def greet(name: str) -> str:
    return f"Hello, {name}!"
```

The two `requires` clauses are the contract from
[Chapter 11](/book/ch11-04-contracts-and-proofs): the count must be positive,
and no larger than 2^53, the largest count a `float64` holds exactly, so
the conversion `count as float64` loses nothing.

Because this is a hosted build, the functions have the whole runtime behind
them. `greet` takes and returns text, which a freestanding export cannot do.
Now build it as a library instead of a program:

```console
$ aura build --lib -o libstats.so stats.au
aura: built library `libstats.so` with header `libstats.h`
```

On macOS the file is *libstats.dylib*, and on Windows it is *stats.dll*. The
extension you pass to `-o` decides what kind of library you get, and `.a` or
`.lib` gives you a static one instead. There is no `main` here. A library
does not run on its own, so the build would refuse any statement at the top
level of the file: nothing would ever run it.

## The header

Next to the library, the build wrote *libstats.h*. Here is the part that
matters:

```c
int stats_init(void);
void stats_shutdown(void);
const char *stats_last_error(void);
void stats_free(char *text);

double mean(double total, int64_t count);
char *greet(const char *name);
```

The last two lines are our functions, with each Aura type turned into its C
equivalent. `str` became `const char *` going in and `char *` coming out.
The first four lines are functions every Aura library has, named after the
library. We'll need two of them in a moment.

## Calling it from C

Here is a C program that uses the library:

```c
#include <stdio.h>
#include "libstats.h"

int main(void) {
    printf("mean = %.2f\n", mean(10.0, 4));

    char *greeting = greet("C");
    printf("%s\n", greeting);
    stats_free(greeting);

    double nothing = mean(0.0, 0);
    printf("mean of nothing = %.1f\n", nothing);
    printf("%s\n", stats_last_error());

    stats_shutdown();
    return 0;
}
```

```console
$ cc main.c -I. -L. -lstats -Wl,-rpath,'$ORIGIN' -o main
$ ./main
mean = 2.50
Hello, C!
mean of nothing = 0.0
error[AU4009]: `requires` clause failed: `count > 0`
...
```

Two things in that program deserve a closer look.

The text `greet` returns was allocated by the Aura library, so the program
gives it back with `stats_free` when it is done. Freeing it with C's `free`
would be wrong on Windows, where the library and the program can use
different allocators, so the library provides its own.

The call `mean(0.0, 0)` breaks the contract of `mean`. Inside an Aura
program, `aura verify` would prove that no caller does that, but it cannot
read the C program, so the library checks `requires` at every call. In an
Aura program a failed check stops the program with a trap. Stopping a C program that only asked a library
for an average would be rude, so a library does something else: the call
returns zero, and `stats_last_error` returns the diagnostic you would have
seen. This is the same idea as C's `errno`. The message belongs to the thread
that made the call, and the next call on that thread replaces it.

## Calling it from Python

Python can load the same library with `ctypes`, which ships with Python:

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

`ctypes` knows nothing about the header, so each function's types are
spelled out again. The result of `greet` is declared as an address rather
than as text, because we need the address to free it.

## What runs where

An Aura library carries the runtime inside it, and the runtime starts the
first time you call one of the library's functions. From then on it keeps
its own worker threads, the same ones a program's tasks run on. Every call
from C becomes one task on those workers, and the calling thread waits for
it to finish. This is why `greet` can format text and why an exported
function could start tasks of its own or read a file: as far as the Aura
code can tell, it is running in a program like any other.

The price is the trip to a worker thread and back, about three microseconds
per call. That is nothing next to a function that parses a file, and a lot
next to one that adds two numbers. Design the exports of a library around
pieces of work, not single operations. When the program is finished with
the library, `stats_shutdown` stops the workers. Call it before a program
unloads the library.

The full rules, including the other types that cross and how static
libraries link, are in [C Libraries](/manual/c-libraries). The repository's
*examples/c_library* directory has this library with a C program and a
Python script that call every function.

## Calling a library from JavaScript

What if the caller runs in a browser? We can keep the same `export "C"`
declarations and build a WebAssembly module. Try the two functions in
*examples/webassembly/exports.au* after following the
[WebAssembly setup instructions](/manual/webassembly).

```sh
aura build --target wasm32-unknown-unknown --lib -o exports.wasm examples/webassembly/exports.au
```

Once you've loaded the module, `instance.exports.add(19, 23)` gives you
`42n`. The `n` tells you JavaScript received a `BigInt`. We added two
32-bit integers and returned a 64-bit sum so every possible sum fits.
For `echo`, we need one more step. The browser and the module have separate
storage, so we copy the text into the module's memory before the call.
[Passing Text](/manual/webassembly#passing-text) shows how to copy the
answer back and release both references.
