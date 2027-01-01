"""The products of `float32_products.au` with NumPy, or with MKL, the
library PyTorch calls: `float32_products.py mkl <path of libmkl_rt>`."""

import ctypes
import sys
import time

import numpy as np

SHAPES = [
    (4, 4, 4, 500000),
    (64, 64, 64, 10000),
    (256, 256, 256, 500),
    (1024, 1024, 1024, 8),
    (128, 768, 3072, 40),
    (8, 2048, 2048, 100),
    (1, 4096, 4096, 100),
    (4096, 4096, 1, 50),
]


def mkl_product(library):
    def product(a, b):
        (n, k), m = a.shape, b.shape[1]
        out = np.empty((n, m), np.float32)
        pointers = [x.ctypes.data_as(ctypes.POINTER(ctypes.c_float)) for x in (a, b, out)]
        one, zero = ctypes.c_float(1), ctypes.c_float(0)
        # Row-major, neither operand transposed.
        library.cblas_sgemm(
            101, 111, 111, n, m, k, one, pointers[0], k, pointers[1], m, zero, pointers[2], m
        )
        return out

    return product


def main():
    product = np.matmul
    if len(sys.argv) > 2 and sys.argv[1] == "mkl":
        product = mkl_product(ctypes.CDLL(sys.argv[2]))
    for n, k, m, reps in SHAPES:
        a = ((np.arange(n * k) % 97).astype(np.float32) * np.float32(0.01)).reshape(n, k)
        b = ((np.arange(k * m) % 89).astype(np.float32) * np.float32(0.01)).reshape(k, m)
        acc = 0.0
        start = time.perf_counter()
        for _ in range(reps):
            acc += float(product(a, b)[n - 1, m - 1])
        print(f"{n}x{k}x{m} {reps} {int((time.perf_counter() - start) * 1000)} {acc}")


main()
