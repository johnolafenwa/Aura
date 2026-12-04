"""Calls the Aura library built from stats.au through ctypes. See README.md."""
import ctypes
import pathlib
import sys

name = {"win32": "stats.dll", "darwin": "libstats.dylib"}.get(sys.platform, "libstats.so")
directory = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
lib = ctypes.CDLL(str(directory / name))

lib.mean.argtypes = [ctypes.c_double, ctypes.c_int64]
lib.mean.restype = ctypes.c_double
lib.divide.argtypes = [ctypes.c_int64, ctypes.c_int64, ctypes.POINTER(ctypes.c_int64)]
lib.divide.restype = ctypes.c_int64
lib.word_count.argtypes = [ctypes.c_char_p]
lib.word_count.restype = ctypes.c_int64
# Returned text is freed with stats_free, so it is read as an address.
lib.greet.argtypes = [ctypes.c_char_p]
lib.greet.restype = ctypes.c_void_p
lib.stats_free.argtypes = [ctypes.c_void_p]
lib.stats_last_error.restype = ctypes.c_char_p
lib.sum_of_squares.argtypes = [ctypes.c_int64]
lib.sum_of_squares.restype = ctypes.c_int64


def greet(name: str) -> str:
    address = lib.greet(name.encode())
    try:
        return ctypes.string_at(address).decode()
    finally:
        lib.stats_free(address)


print(f"mean = {lib.mean(10.0, 4):.2f}")
remainder = ctypes.c_int64()
quotient = lib.divide(17, 5, ctypes.byref(remainder))
print(f"17 / 5 = {quotient} remainder {remainder.value}")
print(f"words = {lib.word_count('one two three'.encode())}")
print(greet("Python"))
print(f"sum of squares = {lib.sum_of_squares(10)}")
nothing = lib.mean(0.0, 0)
error = lib.stats_last_error()
print(f"mean of nothing = {nothing:.1f}, failed: {'yes' if error else 'no'}")
lib.stats_shutdown()
