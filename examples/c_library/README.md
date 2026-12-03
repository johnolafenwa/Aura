# An Aura library for C and Python

`stats.au` is built as a C library with `aura build --lib`. `main.c` calls
it from C, and `main.py` calls it from Python through `ctypes`. Both call
every exported function, including one that starts tasks and one that
fails on purpose.

| File | Purpose |
| --- | --- |
| `stats.au` | The library: `mean`, `divide` (a `mut` result), `word_count` and `greet` (text in and out), `sum_of_squares` (tasks) |
| `main.c` | A C program that links the library and its header |
| `main.py` | A Python script that loads the shared library with `ctypes` |

On Linux:

```sh
aura build --lib -o out/libstats.so examples/c_library/stats.au
cc examples/c_library/main.c -Iout -Lout -lstats -Wl,-rpath,'$ORIGIN' -o out/main
out/main
python3 examples/c_library/main.py out
```

On macOS, build `out/libstats.dylib` and link with `-Wl,-rpath,@loader_path`.
On Windows, build `out\stats.dll` and run `cl /Iout examples\c_library\main.c out\stats.lib`
from a Visual Studio prompt, with the DLL next to the program.

Both programs print the same lines, apart from the greeting:

```text
mean = 2.50
17 / 5 = 3 remainder 2
words = 3
Hello, C!
sum of squares = 285
mean of nothing = 0.0, failed: yes
```

See [C Libraries](../../docs/manual/c-libraries.md) for the rules.
