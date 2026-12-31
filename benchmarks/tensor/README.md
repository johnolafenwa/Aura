# Tensor operations on the CPU and GPU devices

The `tensor` module of ADR-0097 beside the same work in NumPy and
PyTorch: elementwise arithmetic, a reduction, elementwise maths, and
`matmul`, over `float32`.

Each row runs at two sizes. 1,024 elements show the fixed cost of one
piece of work on a device. 16,777,216 elements show the speed of the
arithmetic.

- **Aura** (`ops.au`) runs twice: on `Device.cpu()` and, with the
  argument `gpu`, on `Device.default()`. Every pass reads its result with `eval()` or `item()`,
  so the GPU does the work inside the timed loop.
- **NumPy and PyTorch** (`ops.py`) run the same expressions. The PyTorch
  MPS and CUDA sides wait for the device after each pass.

Each row prints `<name> <size> <milliseconds> <checksum> <first pass
milliseconds>`. Every row runs once before its timed passes. That first
pass carries what an expression costs once, such as compiling it for the
device, and its time is the last column.

## Running

```sh
cargo build --release -p aura -p aura-runtime
bash benchmarks/tensor/run.sh
```

## Workloads

`workloads.au` and `workloads.py` run eight whole programs in Aura and in
PyTorch: training a two layer network with AdamW, labelling a large
batch with a three layer network, k-means, conjugate gradient on a dense
system, training a small transformer of the nanoGPT shape, pricing an
option by Monte Carlo, training a small residual network of
convolutions and batch norms, and naming the next token with a model of
the GPT-2 shape and random weights. Each prints a result that shows the work was done,
such as the final loss. The two sides draw different random numbers, so
a result is close to the other side's, not equal to it.

```sh
bash benchmarks/tensor/run_workloads.sh          # the GPU sides
bash benchmarks/tensor/run_workloads.sh small    # sizes that finish in seconds
CPU=1 bash benchmarks/tensor/run_workloads.sh    # the CPU sides as well
```

## Real Weights and a Real Text

`gpt2.au` and `gpt2.py` run GPT-2 with the weights OpenAI released, the
124M model. Each writes 20 tokens after a fixed prompt, one token at a
time, and then names the next token of 8 rows of 256 tokens ten times.
Both parts run in `float32` and again in `float16`. The two sides print
the same tokens.

`nanogpt.au` and `nanogpt.py` train a character model of the nanoGPT
shape, 6 layers of 384 with 6 heads and a context of 256, for 200 steps
of 64 rows of Tiny Shakespeare.

```sh
curl -L -o model.safetensors https://huggingface.co/openai-community/gpt2/resolve/main/model.safetensors
curl -L -o input.txt https://raw.githubusercontent.com/karpathy/char-rnn/master/data/tinyshakespeare/input.txt
bash benchmarks/tensor/run_models.sh model.safetensors input.txt          # the GPU sides
bash benchmarks/tensor/run_models.sh model.safetensors input.txt small    # sizes that finish in seconds
```

## Packed Weights

`packed.au` multiplies every 4- to 8-bit matrix of a GGUF model's layers by
1 to 512 tokens. Its rows are `<dtype> <tokens> <milliseconds> <gigabytes of
weights a second> <first pass milliseconds>`.

```sh
target/release/aura build -o packed benchmarks/tensor/packed.au
./packed model.gguf gpu
bash benchmarks/tensor/run_packed.sh model.gguf    # each tile and unpacking choice
```

## Results

### Whole Programs, NVIDIA A40

NVIDIA A40, CUDA 13.2, PyTorch 2.8, 2026-11-14. Milliseconds for the
timed passes of a row, the range of the runs with compiled kernels. Other work held the
pod's processors during these runs (load average 10 to 17), which
slows the rows that are bound by host time, PyTorch's `mlp_train` most
of all.

| Program | Aura, CUDA device | PyTorch, CUDA |
| --- | ---: | ---: |
| `mlp_train`, 500 steps | 251 to 259 | 838 to 1,567 |
| `mlp_infer`, 65,536 rows | 739 to 746 | 904 to 906 |
| `kmeans`, 200,000 rows | 38 to 39 | 68 |
| `conjugate_gradient`, 4,096 | 19 to 20 | 20 |
| `transformer_train`, 4 layers of 256 | 318 to 334 | 323 to 387 |
| `monte_carlo`, 10,000,000 paths | 4 | 21 |
| `cnn_train`, 50 steps | 319 to 339 | 290 to 343 |
| `gpt_infer`, 12 layers of 768 | 274 to 277 | 270 to 272 |

`gpt_infer` is the row behind, by about 0.5 ms of a 28 ms step. The
matrix products take the same time on both sides, 23 ms of a step. A
layer norm and a softmax are one kernel each, at PyTorch's time for
each, and the operands of a product start on the GPU while the program
builds the rest of the step, which is worth about 23 ms of the row
(`AURA_TENSOR_EARLY_DEPTH=0` turns it off). The products of an
attention write its merged heads in place. Since 2026-11-24 the
products also read the heads of the queries, keys and values in place,
which removes three copies in each layer. That did not move the row:
272 to 276 ms with it and 274 to 277 with
`AURA_TENSOR_HEADS_IN_PLACE=0`, against 268 to 271 for PyTorch on the
same day. What is left is PyTorch's attention kernel, which is one pass
where Aura runs two products and a softmax. The loss of `cnn_train`
differs in its fourth digit between runs on both sides: gradients that
add into one element add in an order the GPU does not fix.

The same programs on 2026-11-24, on another A40 with driver 595.112,
CUDA 13.2 and PyTorch 2.8.0, with other tenants holding the processors
(load average 24 to 41 on 96 cores). The range of four warm runs:

| Program | Aura, CUDA device | PyTorch, CUDA |
| --- | ---: | ---: |
| `mlp_train`, 500 steps | 242 to 285 | 418 to 719 |
| `mlp_infer`, 65,536 rows | 737 to 757 | 899 to 909 |
| `kmeans`, 200,000 rows | 39 | 68 |
| `conjugate_gradient`, 4,096 | 20 to 21 | 19 to 20 |
| `transformer_train`, 4 layers of 256 | 314 to 356 | 192 to 227 |
| `monte_carlo`, 10,000,000 paths | 3 to 4 | 21 |
| `cnn_train`, 50 steps | 343 to 358 | 121 to 246 |
| `gpt_infer`, 12 layers of 768 | 272 to 277 | 268 to 271 |

The two training rows that were level on 2026-11-14 are behind here.
Aura's times are the same as then and PyTorch's are lower. Both rows
are bound by host time, which this machine's load changes from run to
run, and the cause has not been looked into.

### Real Weights and a Real Text, NVIDIA A40

The same A40 and day, 2026-11-24. Milliseconds for the timed passes,
the range of the warm runs of three.

| Program | Aura, CUDA device | PyTorch, CUDA |
| --- | ---: | ---: |
| `gpt2_infer`, 8 rows of 256 tokens, 10 passes | 279 to 286 | 369 to 372 |
| `gpt2_infer_float16`, the same in half precision | 100 to 101 | 126 to 128 |
| `gpt2_generate`, 20 tokens | 184 to 276 | 93 to 108 |
| `gpt2_generate_float16`, 20 tokens | 194 to 264 | 94 to 124 |
| `nanogpt_train`, 200 steps | 22,371 to 22,970 | 18,431 to 18,698 |

Both sides write the same 20 tokens, in `float32` and in `float16`, and
name the same next tokens for the batch.

- A batch through GPT-2 is 1.3 times faster in Aura, in both dtypes.
  Half precision is 2.8 times faster than `float32` on this GPU.
- Writing text one token at a time is about twice as slow in Aura.
  Each pass is 12 layers over one short row, so it is bound by the cost
  of each small piece of work, and every new length is an expression
  Aura has not seen. On the first run of the program Aura compiles
  kernels for each length, which took 20 to 27 seconds here. PyTorch
  pays nothing like it.
- Training the character model is 1.2 times slower in Aura. The final
  losses differ, 2.48 against 2.04, because the two sides start from
  different weights and draw different rows.

A half product adds its terms in `float32`. With cuBLAS's own half
product, which adds in half precision, GPT-2 named a different token
from PyTorch on one row of the batch.

### Whole Programs, Apple M2 Pro, Metal

Apple M2 Pro with 16 GB, macOS 26.5, PyTorch 2.8 on MPS, 2026-11-24,
on mains power. Milliseconds for the timed passes of a row, the range of
four runs. One `mlp_train` run of 1,089 ms is left out of its range. A
pass earlier the same day was about 10% faster on both sides.

| Program | Aura, Metal device | PyTorch, MPS | Aura, CPU device | PyTorch, CPU |
| --- | ---: | ---: | ---: | ---: |
| `mlp_train`, 500 steps | 524 to 592 | 451 to 509 | 3,367 | 803 |
| `mlp_infer`, 65,536 rows | 4,510 to 4,693 | 4,699 to 4,756 | 116,888 | 7,989 |
| `kmeans`, 200,000 rows | 265 to 270 | 724 to 784 | 2,666 | 834 |
| `conjugate_gradient`, 4,096 | 95 to 117 | 57 to 60 | 703 | 133 |
| `transformer_train`, 4 layers of 256 | 1,067 to 1,212 | 942 to 958 | 47,194 | 2,567 |
| `monte_carlo`, 10,000,000 paths | 729 to 770 | 124 to 134 | 3,340 | 1,956 |
| `cnn_train`, 50 steps | 2,484 to 2,546 | 355 to 387 | 44,825 | 7,101 |
| `gpt_infer`, 12 layers of 768 | 1,414 to 1,517 | 1,105 to 1,200 | 58,043 | 5,877 |

What the numbers say:

- Aura on Metal is ahead of PyTorch on MPS on `kmeans` by about 2.8
  times and level on `mlp_infer`. It is 10 to 30% behind on
  `mlp_train`, `transformer_train` and `gpt_infer`.
- `cnn_train` is about 7 times behind. Aura builds a convolution from
  an index select and a matrix product, and a training step is one
  MPSGraph of 812 steps that runs in about 45 ms. PyTorch calls the
  library's own convolution.
- `monte_carlo` is about 6 times behind. Aura makes its normal floats
  from a 64-bit hash, so a run on Metal gives the CPU device's floats.
  The hash is integer arithmetic that MPSGraph runs as many separate
  steps.
- `conjugate_gradient` is about 1.7 times behind, and PyTorch on MPS
  prints `nan` for its residual at this size.
- Each Metal result equals the CPU device's to the last digits. `kmeans`
  and `cnn_train` differ in the last digits between runs, because a float
  `index_add` adds repeated indices in an order the GPU does not fix.

### Single Expressions

### NVIDIA A40, CUDA

NVIDIA A40 with 46 GB on a rented cloud machine, driver 595.91, CUDA
13.2, PyTorch 2.8.0, 2026-11-12. Milliseconds for all the timed
repetitions of a row, then the first pass alone. The Aura column is the
third of three runs and the PyTorch column the second of two; the runs
of each side agreed to a few milliseconds. The machine's CPUs were
shared and busy (load average 13 to 18 on 96 cores), so the CPU sides
are not recorded here.

| Row | Elements | Repetitions | Aura, CUDA device | PyTorch, CUDA | Aura first pass | Aura first pass, empty kernel cache | PyTorch first pass |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `x + y` | 1,024 | 2,000 | 21 | 41 | 0 | 13 | 9 |
| `(x * y + x).sqrt()` | 1,024 | 2,000 | 33 | 69 | 0 | 15 | 17 |
| `(x * y).sum()` | 1,024 | 2,000 | 49 | 60 | 0 | 54 | 0 |
| `(x.sin() * y.cos()).abs().maximum(y.log())` | 1,024 | 2,000 | 34 | 128 | 0 | 15 | 34 |
| `x + y` | 16,777,216 | 20 | 7 | 7 | 3 | 15 | 1 |
| `(x * y + x).sqrt()` | 16,777,216 | 20 | 8 | 19 | 0 | 23 | 1 |
| `(x * y).sum()` | 16,777,216 | 20 | 6 | 10 | 1 | 94 | 0 |
| `(x.sin() * y.cos()).abs().maximum(y.log())` | 16,777,216 | 20 | 8 | 34 | 0 | 17 | 1 |
| `matmul` then `max` | 64 by 64 | 500 | 26 | 18 | 55 | 119 | 73 |
| `matmul` then `max` | 1,024 by 1,024 | 10 | 2 | 1 | 1 | 125 | 0 |

What the numbers say:

- On large tensors the CUDA device is level with PyTorch for one
  addition and two to four times faster for longer expressions. Aura
  compiles a whole expression into one kernel that passes over the data
  once, where PyTorch runs one kernel and writes one temporary tensor
  for each operation.
- One small piece of work costs 10 to 25 microseconds, about half of
  PyTorch's. The small `matmul` row is the exception: it is a cuBLAS
  call and two reduction kernels, and it is 1.4 times slower than
  PyTorch.
- The first evaluation of an expression compiles its kernel, which takes
  13 to 23 ms for an elementwise expression and more for a whole
  reduction, which has several kernels. The compiled kernels are kept on
  disk, so only the first run of a program pays this. On later runs the
  first pass costs what a timed pass costs. The 55 ms on the first
  `matmul` is cuBLAS starting, which PyTorch pays too.

### Apple M2 Pro, Metal

These times were taken before the first pass was timed on its own, so
each figure includes its row's first pass.

Apple M2 Pro with 16 GB, macOS 26.5, 2026-11-12, with other work on the
machine (load average about 4). Milliseconds for all the repetitions of a
row. The Aura columns are from the second of two runs, which agreed to a
few percent.

| Row | Elements | Repetitions | Aura, CPU device | Aura, Metal device | NumPy | PyTorch, CPU | PyTorch, MPS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `x + y` | 1,024 | 2,000 | 2 | 294 | 1 | 2 | 297 |
| `(x * y + x).sqrt()` | 1,024 | 2,000 | 7 | 299 | 3 | 6 | 293 |
| `(x * y).sum()` | 1,024 | 2,000 | 3 | 334 | 3 | 5 | 449 |
| `(x.sin() * y.cos()).abs().maximum(y.log())` | 1,024 | 2,000 | 29 | 301 | 20 | 24 | 383 |
| `x + y` | 16,777,216 | 20 | 50 | 32 | 118 | 35 | 29 |
| `(x * y + x).sqrt()` | 16,777,216 | 20 | 390 | 31 | 332 | 82 | 60 |
| `(x * y).sum()` | 16,777,216 | 20 | 67 | 21 | 197 | 46 | 32 |
| `(x.sin() * y.cos()).abs().maximum(y.log())` | 16,777,216 | 20 | 2,976 | 35 | 2,706 | 1,059 | 108 |
| `matmul` then `max` | 64 by 64 | 500 | 7 | 92 | 2 | 2 | 123 |
| `matmul` then `max` | 1,024 by 1,024 | 10 | 135 | 10 | 12 | 11 | 13 |

MLX was not installed on the machine.

What the numbers say:

- On large tensors the Metal device is level with PyTorch on MPS for one
  addition and ahead of it for every longer expression, up to three
  times for the row of maths functions. The whole expression runs as one
  piece of GPU work, and results are written into buffers that are
  reused.
- One piece of work on the Metal device costs about 0.15 ms whatever its
  size, the same as PyTorch on MPS. Below a few tens of thousands of
  elements the CPU device is faster.
- The CPU device is the reference for what an operation means, and it is
  not tuned. It runs one operation at a time on one thread. It is level
  with NumPy on elementwise work and behind PyTorch, which uses several
  threads. Its `float32` `matmul` is about ten times slower than the
  Accelerate library that NumPy and PyTorch call.
- Float sums differ in the last digits between sides because each adds in
  a different order. The 1,024-element `sum` row differs more between
  Aura and Python only because the Aura program keeps its running total
  in `float32`.

## Tracing a Run

`AURA_TENSOR_TRACE=2` makes a program on the CUDA device write one line
to standard error for each piece of GPU work: the size of its plan,
whether its kernels were already compiled, the host time since the last
traced event, the time to launch its actions, and the time waiting for
them. It also writes a line for each read into host memory and for each
operation that ran in host memory. `AURA_TENSOR_TRACE=1` adds the
slowest actions of each piece of work, and waits for the device after
every action to time it, so that run is slower. `AURA_TENSOR_TRACE=all`
lists every action in place of the slowest. Before each piece of work
the program reads, a `program=` line gives the time the program took to
build it. The host time on the line after it is then the time to collect
the plan.

`AURA_TENSOR_EARLY_DEPTH` sets how deep the waiting work of a matrix
product's operands is before the product starts it on the GPU. The
default is 32, and `0` makes all work wait until the program reads a
result. Nothing starts early while work that records gradients waits.
