#!/usr/bin/env python3
"""Compile the kernels the tensor tests generate with NVIDIA's compiler.

The runtime tests run the generated CUDA C on the CPU. This checks that
NVRTC takes the same source, on a machine with no GPU. NVRTC is one file of
the `nvidia-cuda-nvrtc-cu12` package:

    pip download --no-deps nvidia-cuda-nvrtc-cu12 && unzip *.whl
    mkdir kernels
    AURA_TEST_KERNEL_SOURCES=$PWD/kernels cargo test -p aura-runtime --lib tensor
    python3 scripts/check_cuda_kernels.py nvidia/cuda_nvrtc/lib/libnvrtc.so.12 kernels
"""

import argparse
import ctypes
from pathlib import Path


def compile_ptx(library: ctypes.CDLL, source: bytes) -> tuple[bool, str]:
    """Whether `source` compiles, and its PTX or the compiler's log."""
    program = ctypes.c_void_p()
    library.nvrtcCreateProgram(ctypes.byref(program), source, b"plan.cu", 0, None, None)
    options = (ctypes.c_char_p * 1)(b"--gpu-architecture=compute_80")
    status = library.nvrtcCompileProgram(program, 1, options)
    size = ctypes.c_size_t()
    kind = "PTX" if status == 0 else "ProgramLog"
    getattr(library, f"nvrtcGet{kind}Size")(program, ctypes.byref(size))
    text = ctypes.create_string_buffer(size.value)
    getattr(library, f"nvrtcGet{kind}")(program, text)
    library.nvrtcDestroyProgram(ctypes.byref(program))
    return status == 0, text.value.decode()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("library", type=Path, help="the NVRTC library")
    parser.add_argument("sources", type=Path, help="a directory of .cu files")
    parser.add_argument("--ptx", action="store_true", help="write a .ptx beside each source")
    args = parser.parse_args()
    library = ctypes.CDLL(str(args.library.resolve()))
    files = sorted(args.sources.glob("*.cu"))
    failed = 0
    for file in files:
        compiled, text = compile_ptx(library, file.read_bytes())
        if not compiled:
            failed += 1
            print(f"{file}:\n{text}")
        elif args.ptx:
            file.with_suffix(".ptx").write_text(text)
    print(f"{len(files) - failed} of {len(files)} sources compile")
    return 1 if failed or not files else 0


if __name__ == "__main__":
    raise SystemExit(main())
