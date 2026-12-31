# Tensor Module

The `tensor` module has `Tensor[T]`: numbers of one dtype that live on a
device and are computed there. The device is the CPU, the Metal GPU of a
Mac, or an NVIDIA GPU through CUDA. The same
program runs on either, and gives the same integers and masks and the
same floats to within a few units in the last place.

```aura
from tensor import Device, Tensor
```

Use an `Array` for numeric work on the CPU. Use a tensor when the work is
large enough to be worth a GPU: arithmetic over millions of elements, or a
long expression over big operands. Small work is faster on the CPU,
because each run on a GPU has a fixed cost of about a fifth of a
millisecond.

This release has the CPU device on every platform, the Metal device on a
Mac, and the CUDA device on Linux. See [Devices](#devices) for what each
needs.

## Example

```aura
from tensor import Device, Tensor, where

def main():
    device = Device.default()
    prices = Array[float32].from_list([10.0, 12.5, 9.0, 14.0], [4])
    counts = Array[float32].from_list([3.0, 1.0, 4.0, 2.0], [4])
    x = Tensor[float32].from_array(prices, device)
    y = Tensor[float32].from_array(counts, device)
    total = (x * y).sum()
    print(total.item())
    capped = where(x.greater(x.scalar(12.0)), x.scalar(12.0), x)
    print(capped.to_array())
```

```text
106.5
Array[float32](shape=[4], values=[10.0, 12.0, 9.0, 12.0])
```

## Devices

`Device` is a Copy class that names where a tensor's memory is.

| API | Result |
| --- | --- |
| `Device.cpu()` | The CPU device. Every machine has it. |
| `Device.metal()` | The Metal GPU of this Mac as `Device \| None`. `None` on other systems and on a Mac whose GPU cannot be used, such as a virtual machine. |
| `Device.cuda()` | The NVIDIA GPU of this machine as `Device \| None`. `None` when there is no NVIDIA driver or the CUDA libraries are missing. |
| `Device.default()` | The GPU when this machine has one Aura can use, else the CPU. |
| `name(self) -> str` | `"cpu"`, `"metal"`, or `"cuda"`. |
| `is_gpu(self) -> bool` | Whether the device is a GPU. |

A tensor stays on the device it was made on. Both operands of an operation
must be on one device. `to(device)` copies a tensor to another device.

The CUDA device needs an NVIDIA driver and two libraries of the CUDA
toolkit at run time: NVRTC, which compiles kernels, and cuBLAS. Aura
looks for them in the loader's path and under `CUDA_HOME`, `CUDA_PATH`,
and `/usr/local/cuda`. Building Aura or an Aura program needs no CUDA
toolkit. The device uses the first GPU.

Aura requires no particular CUDA version. It opens the libraries of CUDA
13, 12, or 11, the newest it finds, and `Device.cuda()` is `None` when it
finds none. It is tested with CUDA 13.2 and driver 595.91 on an A40. CUDA
11 and 12 have the functions Aura calls but have not been run.

There is no Windows GPU device yet. The CPU device runs every program
there.

## Dtypes

`T` is `float32`, `float16`, `bfloat16`, `int32`, `int64`, or `bool` on every
device, and also `float64` on the CPU and CUDA devices. A mask, the
result of a comparison, is a `Tensor[bool]`.

### Half Precision

`tensor.float16` names the dtype of a `Tensor[float16]`: IEEE
half-precision floats, 16 bits each, with about three decimal digits and
a largest value of 65,504. On a GPU a half tensor takes half the memory of a
`float32` one, and its matrix products are faster: GPT-2 runs 2.8 times
faster in half precision on an NVIDIA A40.

Aura has no `float16` number. A `Tensor[float16]` takes and gives
`float32` numbers and arrays, and keeps each element as the nearest
half:

```aura
from tensor import Device, Tensor, float16

def main():
    device = Device.cpu()
    values = Array[float32].from_list([0.1, 2048.0, 60000.0], [3])
    x = Tensor[float16].from_array(values, device)
    print(x.to_array())
    print((x + 1.0).to_array())
    print((x + x).to_array())
```

```console
Array[float32](shape=[3], values=[0.099975586, 2048.0, 60000.0])
Array[float32](shape=[3], values=[1.0996094, 2048.0, 60000.0])
Array[float32](shape=[3], values=[0.19995117, 4096.0, inf])
```

Every operation rounds its result to the nearest half, ties to the even
one, so `2048.0 + 1.0` is `2048.0`, and a result past 65,504 is an
infinity. A `float16` tensor and a `float32` tensor do not mix in one
operation: convert one with `to_float16()` or `to_float32()`. A sum, a
mean, a softmax or a matrix product of halves adds in `float32` and
rounds once at the end, on every device. `layer_norm` computes in
`float32` throughout, because the square of an element overflows a half
long before the result does. Keep that in mind when writing your own
arithmetic on halves: `x * x` is an infinity for an element past 255.

A gradient of a `float16` tensor is a `float16` tensor. The layers and
optimizers of this module hold `float32` parameters, so training stays
in `float32`. The functions `linear`, `layer_norm` and
`scaled_dot_product_attention` take float tensors of any dtype, which is
enough to run a trained transformer in half precision.

On the CUDA device a `float16` tensor is stored as halves and its
products are cuBLAS half products. The Metal device stores halves too,
and runs kernels of Aura's own on them.

### bfloat16

`tensor.bfloat16` names the other 16-bit float. It has the range of
`float32` and about two decimal digits, so it does not overflow where a
half does. Most language models are published in it. A
`Tensor[bfloat16]` follows the rules above for a `Tensor[float16]`: it
takes and gives `float32` numbers and arrays, rounds each result to the
nearest `bfloat16`, and adds in `float32` inside a sum or a product.

`to_bfloat16()` converts a tensor, and `load_bfloat16` reads one from a
file. The two 16-bit floats do not mix with each other or with `float32`
in one operation.

Metal has no `float64`. Making a `Tensor[float64]` on the Metal device, or
converting one to `float64` there, is error `AU4007`. A tensor never
narrows a `float64` silently. Convert the `Array` first, with `values as Array[float32]`.

Float operations on a tensor follow IEEE 754 on every device: an
overflow gives an infinity, division by zero gives an infinity or a NaN,
and a value outside a function's domain, such as `log` of a negative
number, gives a NaN. The program does not
stop. `Array` division and the `Array` math members stop the program in those
cases.

Integer arithmetic on a tensor wraps on every device. A GPU cannot stop a
program on overflow, and a result must not depend on the device. This is
different from an `Array`, whose integer arithmetic is checked.

## Making and Reading Tensors

These members name the dtype, so they are called on `Tensor[T]` with the
dtype written: `Tensor[float32].from_array(values, device)`. `E` is the
element type.

A picture becomes a tensor through an `Array`: `image.Image.to_planes()`
returns `[channels, height, width]` values from 0 to 1 for `from_array`.
See the [Image Module](/manual/image#arrays-and-tensors).

| API | Signature | Result |
| --- | --- | --- |
| `Tensor[E].from_array` | `from_array(values: Array[E], device: Device) -> Tensor[E]` | A tensor holding a copy of the Array's elements. |
| `Tensor[E].full` | `full(shape: list[int64], value: E, device: Device) -> Tensor[E]` | Every element is `value`. |
| `Tensor[E].zeros` | `zeros(shape: list[int64], device: Device) -> Tensor[E]` | Every element is zero, or `false`. |
| `dtype` | `dtype(self) -> str` | The name of `E`, including `"float16"` for a half tensor. |
| `device` | `device(self) -> Device` | The device that holds this tensor. |
| `to_array` | `to_array(self) -> Array[E]` | An Array holding a copy of the elements. |
| `item` | `item(self) -> E` | The element of a tensor that has exactly one. |
| `scalar` | `scalar(self, value: E) -> Tensor[E]` | A one-element tensor on this tensor's device, to use as an operand. |

Moving between an `Array` and a tensor is always written. No operation
takes one where it expects the other.

## Shape Types

A parameter or result can state its tensor's shape in its type:

```aura
from tensor import Tensor


def scores(q: Tensor[float32, (T, C)], k: Tensor[float32, (T, C)]) -> Tensor[float32, (T, T)]:
    return q.matmul(k.transpose())
```

An axis is a size such as `768`, a name, or `_` for any size. A name that
is a parameter of the function must equal that parameter. Any other name
stands for the size where it first appears, and every later axis with the
name must match. The shape is a contract: a call with the wrong shapes
fails with `AU4009`, and `aura verify` proves the shapes at each call. The
value's type is still `Tensor[float32]`. See
[Tensor Shape Types](/manual/contracts#tensor-shape-types).

## Metadata Contracts

Use `x.dtype()` to read a tensor's element type as a string, and
`x.device().name()` to read its device. You can check both alongside
the shape.

<<< ../../examples/numbers/tensor_metadata.au{aura}

The shared axis `C` makes the shapes agree for multiplication. The
`requires` clause puts both tensors on the same device. Callers know
the result's shape, dtype and device.

A [refinement](/manual/contracts#refinement-types) can restrict the
device too. For example, `x: Tensor[float32] where x.device().name() == "cpu"`
accepts a CPU tensor. Use `x.device().is_gpu()` for either GPU.

The verifier checks that matrix products and elementwise operations
combine tensors on one device. If the devices differ, copy one tensor
with `b.to(a.device())`. For different dtypes, convert one operand
with a method such as `b.to_float32()`. The device must support the
target dtype. Device availability is checked when the program runs.

## Operations

A tensor is never changed. Each operation gives a new tensor. Shapes
follow the [`Array` rules](/manual/numeric-arrays): two shapes broadcast
when each pair of dimensions, counted from the last, is equal or has a
one.

| API | Result |
| --- | --- |
| `a + b`, `a - b`, `a * b` | The operation on each pair of elements. |
| `a / b` | Division, for float tensors. |
| `-a` | Each element negated. |
| `minimum(other)`, `maximum(other)` | The smaller or larger of each pair. A NaN operand gives NaN. |
| `pow(exponent)` | Each element raised to the matching exponent. Float tensors. |
| `powf(exponent)` | Each element raised to one `float64` exponent. Float tensors. |
| `relu()` | Each element, or zero where it is negative. |
| `clamp(low, high)` | Each element kept between two `float64` bounds. Float tensors. |
| `abs()` | The absolute value of each element. |
| `sqrt()`, `exp()`, `log()`, `sin()`, `cos()`, `tanh()`, `erf()` | The function of each element. Float tensors. |
| `sigmoid()` | `1 / (1 + exp(-x))` of each element. Float tensors. |
| `gelu()` | `x * (1 + erf(x / sqrt(2))) / 2` of each element. Float tensors. |
| `softmax(dim=-1)`, `log_softmax(dim=-1)` | Each lane along `dim` as positive numbers that sum to one, and the logarithm of that, computed without overflow. |
| `less(other)`, `less_equal(other)`, `greater(other)`, `greater_equal(other)`, `equal(other)`, `not_equal(other)` | A `Tensor[bool]` of where the comparison holds. |
| `where(mask, input, other)` | A module function. Each element of `input` where `mask` holds, else of `other`. |
| `sum(dim=None, keepdim=false)`, `min(...)`, `max(...)`, `mean(...)` | Over every element, as a tensor of shape `[1]`, or along one axis, which removes that axis. With `keepdim`, the result has the tensor's rank, with length one on each reduced axis, so it broadcasts against the tensor. `mean` is for float tensors and keeps the dtype. |
| `argmax(dim=-1)`, `argmin(dim=-1)` | A `Tensor[int64]` of the place of the largest or smallest element of each lane along `dim`. The first wins a tie, and a NaN wins over every number. |
| `matmul(other)` | The matrix product, with the `Array.matmul` shape rules. |
| `reshape(shape)`, `flatten()`, `transpose()`, `permute(axes)` | The same elements in a new shape or axis order. |
| `slice(dim, start, stop, step=1)` | The entries from `start` up to, and not including, `stop` along `dim`, `step` apart. A negative bound counts from the end. |
| `index_select(dim, indices)` | For each index of a `Tensor[int64]`, the entry at that place along `dim`. The shape of `indices` takes the place of the axis. With a table of rows this is an embedding lookup. |
| `index_add(indices, size, dim=0)` | The reverse of `index_select`: a tensor with `size` entries along `dim`, where entry `k` is the sum of this tensor's entries whose index is `k`. |
| `cat(tensors, dim=0)` | A module function: the tensors of a list, one after another along `dim`. |
| `expand(shape)` | This tensor repeated to a shape that its own broadcasts to. |
| `to_int32()`, `to_int64()`, `to_float16()`, `to_bfloat16()`, `to_float32()`, `to_float64()` | Each element converted. A float that does not fit the integer type is an error. A value that a 16-bit float does not hold is rounded to the nearest one. |
| `to(device)` | This tensor on another device. |
| `shape()`, `len()`, `device()` | The shape as `list[int64]`, the element count, and the device. |
| `clone()` | Another handle to the same memory. Nothing is copied. |
| `eval()` | Runs the work the tensor is waiting on. |

An operator takes two tensors of the same dtype, or a tensor and a
number on either side: `x * 2.0`, `1 - x`, `x / n`. The number becomes
one element of the tensor's dtype, so `x * 2.0` on a `Tensor[float32]`
stays `float32`. An integer tensor takes integers only: a float with it
is error `AU4007`, because its fraction would be lost unseen. The
elementwise members take tensors. For a number there, use `relu()`,
`clamp(low, high)`, `powf(exponent)`, or make a tensor with `scalar`:
`x.greater(x.scalar(12.0))`.

A mistake in shapes or dtypes is reported by the call that makes it, on
every device, with the message the same `Array` operation gives.

An index given to `index_select` or `index_add` must be inside the axis. The CPU
device reports one that is not as `AU4007`. A GPU cannot stop the
program, so there such an index reads as zero and adds nothing.

## Random Tensors

| API | Result |
| --- | --- |
| `rand(shape, seed, device)` | A `Tensor[float32]` of floats spread evenly from zero up to, and not including, one. |
| `randn(shape, seed, device)` | A `Tensor[float32]` of the normal distribution with mean zero and deviation one. |
| `arange(count, device)` | A `Tensor[int64]` of the integers from zero up to, and not including, `count`. |
| `dropout(x, p, seed)` | `x` with a share `p` of its elements set to zero and the others scaled up by `1 / (1 - p)`. |

A seed always gives the same tensor, on every device, and a longer
tensor begins with the shorter one of the same seed. Use a new seed for
each tensor that must differ, such as the step number for `dropout`. A
GPU makes the numbers in its own memory.

## Gradients

`requires_grad()` gives a float tensor that gradients are taken with
respect to. A float tensor computed from one remembers how it was made.
`result.gradient(of)` is the gradient of the sum of `result` with
respect to `of`, in the shape of `of`. It is a value: nothing changes in
place.

```aura
from tensor import Device, Tensor

def main():
    device = Device.default()
    x = Tensor[float32].from_array(Array[float32].from_list([1.0, 2.0, 3.0], [3]), device).requires_grad()
    y = (x * x + x * 2.0).sum()
    print(y.gradient(x).to_array())
```

```text
Array[float32](shape=[3], values=[4.0, 6.0, 8.0])
```

| API | Result |
| --- | --- |
| `requires_grad()` | This tensor as one that gradients are taken with respect to. Float tensors only. |
| `detach()` | This tensor as a constant. No gradient passes through it. |
| `gradient(of)` | The gradient with respect to `of`. A tensor the result does not depend on has a gradient of zeros. |
| `backward()` | Adds the gradient to the `grad` of every `Parameter` behind this tensor. See the next section. |

The first `gradient` or `backward` call on a result computes the
gradients for every tensor behind it, and later calls on the same result
take them. A gradient is built from the ordinary operations, so on a GPU
it waits and runs with the rest of the expression. Every float operation
has a gradient except `matmul` with a rank-one operand. Reshape the
vector to a matrix first. Masks and integer tensors have none. Where
several elements tie for a `min` or `max`, they share the gradient
equally. A gradient is not itself tracked, so there are no second
derivatives.

## Parameters, Layers, and Optimizers

The names here follow PyTorch: `Parameter`, `forward`, `parameters`,
`backward`, `grad`, `zero_grad`, and `step`. A training loop reads the
way it does there:

```aura
import tensor
from tensor import Device, Linear, SGD, Tensor

def main():
    device = Device.default()
    # Learn y = 2 * a - 3 * b + 1 from four points.
    inputs = Tensor[float32].from_array(Array[float32].from_list([1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, -1.0], [4, 2]), device)
    wanted = Tensor[float32].from_array(Array[float32].from_list([3.0, -2.0, 0.0, 8.0], [4, 1]), device)
    mut model = Linear(2, 1, 7, device)
    mut optimizer = SGD(model.parameters(), lr=0.1)
    for step in range(500):
        error = model.forward(inputs) - wanted
        loss = (error * error).mean()
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()
    print(model.weight.value().to_array())
```

### What Can Change

A `Tensor[T]` never changes. A `Parameter[T]` is the one tensor type
that does: it holds a float tensor that training replaces. The compiler
keeps this rule:

> The weights of a model that is not declared `mut` never change.

It holds because of three things. `parameters()` takes `mut self`, so
only a model declared `mut` can give its parameters to an optimizer.
`step()` and `zero_grad()` take `mut self`, so the optimizer is declared
`mut` too. And a program cannot copy a `Parameter`: moving one out of a
model ends the use of that model. So `model = Linear(...)` without `mut`
is a model you can pass around and run, and no code can train it.

`loss.backward()` is the one effect the types do not show. It adds to
the `grad` of each parameter behind `loss`. A gradient is working
storage: it never changes what `forward` computes.

| API | Result |
| --- | --- |
| `Parameter[T](value: Tensor[T])` | A parameter that starts as a float tensor. |
| `value(self) -> Tensor[T]` | The tensor the parameter holds now. A result computed from it has a gradient with respect to it. |
| `grad` | A property: the gradients `backward()` has added since the parameter was last replaced. Zeros when there are none. |
| `copy_(mut self, value: Tensor[T])` | Replaces the tensor the parameter holds, for example with loaded weights, and clears `grad`. |
| `evaluate(tensors)` | A module function. Runs the work of a list of tensors as one piece, so an expression several of them share is computed once. |

### Turning Gradients Off

`tensor.set_grad_enabled(false)` stops the recording of gradients for
the whole program, and `tensor.set_grad_enabled(true)` starts it again.
While it is off, a result computed from a parameter has no gradient.
Turn it off around a model that only predicts, as PyTorch's `no_grad()`
does. The model then keeps no record of its steps, and a GPU device
starts its work earlier. See [When the Work Runs](#when-the-work-runs).

```aura fragment
tensor.set_grad_enabled(false)
labels = model.forward(x).argmax()
tensor.set_grad_enabled(true)
```

### Gradients Add Up, and a Step Uses Them

Each `backward()` adds to `grad`, as in PyTorch, so a loop can call it
for several batches before one `step()`. `step()` clears the gradients
it used. A loop that forgets `zero_grad()` therefore still trains
correctly, which differs from PyTorch, where the old gradients would
stay. `zero_grad()` is for dropping gradients that no step will use.

`backward()` does not run anything on a GPU. `step()` runs the loss,
every gradient, and every new weight as one piece of GPU work. Read the
loss with `item()` after `step()`. Reading it between `backward()` and
`step()` is correct and slower: the model runs once for the loss and
again inside the step.

### Layers

Each layer is a class whose fields are parameters. Its constructor makes
fresh weights from a seed, `forward` runs it, and `parameters()` lists
its parameters for an optimizer. A model is a class of your own whose
fields are layers. See [Modules](#modules).

| Class or function | What it computes |
| --- | --- |
| `Linear(in_features, out_features, seed, device)` | `x.matmul(weight) + bias` over the last axis. `weight` has shape `[in_features, out_features]`. |
| `Embedding(num_embeddings, embedding_dim, seed, device)` | A row of `weight` for each index of a `Tensor[int64]`. |
| `LayerNorm(normalized_shape, device)` | Each lane along the last axis moved to mean zero and deviation one, then scaled by `weight` and moved by `bias`. |
| `MultiheadAttention(embed_dim, num_heads, seed, device)` | Self-attention with several heads over a `[batch, length, width]` tensor. `forward(x, is_causal=false)`. |
| `MixtureOfExperts(width, hidden, experts, active, seed, device)` | Several two layer networks and a gate. `forward(x)` weights the outputs of each row's `active` highest scoring experts by the softmax of their scores. `weights(x)` gives those weights. Every expert runs on every row. |
| `Conv2d(in_channels, out_channels, kernel_size, stride, padding, seed, device)` | `conv2d` of a `[batch, channels, height, width]` tensor with `weight`, plus a `bias` for each output channel. `weight` has shape `[out_channels, in_channels, kernel_size, kernel_size]`. |
| `BatchNorm2d(num_features, device)` | Each channel moved to mean zero and deviation one, then scaled by `weight` and moved by `bias`. See [Training and Evaluation Mode](#training-and-evaluation-mode). |
| `MaxPool2d(kernel_size, stride, padding=0)`, `AvgPool2d(kernel_size, stride, padding=0)` | The largest element, or the mean, of each window. |
| `Flatten()` | `[batch, ...]` to `[batch, features]`. |
| `conv2d(input, weight, stride=1, padding=0)` | The two-dimensional convolution. `padding` rows and columns of zeros stand on each side of the image. |
| `max_pool2d(input, kernel_size, stride, padding=0)`, `avg_pool2d(input, kernel_size, stride, padding=0)` | The pooling functions. Padding never wins a maximum, and counts as zeros in a mean. |
| `Sequential(layers: list[dyn Layer])` | The layers applied one after another. |
| `ReLU()`, `GELU()` | `relu` and `gelu` as layers, for a `Sequential`. |
| `one_hot(indices, num_classes)` | A mask with one more axis, of length `num_classes`, that holds at the place each index names. |
| `top_indices(x, count)` | The places of the `count` largest elements of each lane along the last axis, largest first. |
| `top_mask(x, count)` | A mask in the shape of `x` that holds at the `count` largest elements of each lane along the last axis. |
| `scaled_dot_product_attention(query, key, value, is_causal=false)` | Attention over the last two axes, for float tensors of any dtype. With `is_causal`, row `i` attends to rows `0` to `i` only. |
| `linear(x, weight, bias)` | What a `Linear` layer computes, for float tensors of any dtype: the last axis of `x` times the `[in, out]` matrix `weight`, plus `bias`. |
| `layer_norm(x, weight, bias, eps=0.00001)` | What a `LayerNorm` layer computes, for float tensors of any dtype. |
| `rms_norm(x, weight, eps=0.000001)` | `x` divided by the root of the mean of its squares along the last axis, times `weight`, for float tensors of any dtype. |
| `cross_entropy(logits, targets)` | The mean over the rows of `logits` of the negative logarithm of the softmax entry the row's target names. |
| `SGD(params, lr)` | `step()` moves each parameter against its gradient. |
| `AdamW(params, lr=0.001, weight_decay=0.01)` | `step()` takes one Adam step with weight decay. |

Both optimizers also have `minimize(loss)`, which is `loss.backward()`
followed by `step()`.

### Modules

A model is a class whose fields are layers, and it implements the
`Module` trait. This is Aura's form of PyTorch's `nn.Module`. Write
`impl Module for Net` with no body, and the compiler finds the fields
that hold weights:

```aura
import tensor
from tensor import AdamW, Device, Layer, Linear, Module, ReLU, Sequential, Tensor

class Net:
    hidden: Linear
    output: Linear

    def forward(self, x: Tensor[float32]) -> Tensor[float32]:
        return self.output.forward(self.hidden.forward(x).relu())

impl Module for Net

def main():
    device = Device.default()
    x = tensor.randn([64, 4], 1, device)
    labels = x.matmul(tensor.randn([4, 3], 2, device)).argmax()
    mut net = Net(hidden=Linear(4, 16, 3, device), output=Linear(16, 3, 4, device))
    mut optimizer = AdamW(net.parameters(), lr=0.01)
    for step in range(100):
        loss = tensor.cross_entropy(net.forward(x), labels)
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()
    for name, param in net.named_parameters():
        print(f"{name} {param.value().shape()}")
    # The same network as a list of layers.
    stack = Sequential([Linear(4, 16, 3, device) as dyn Layer, ReLU(), Linear(16, 3, 4, device)])
    print(stack.forward(x).shape())
```

| API | Result |
| --- | --- |
| `collect(self, into: mut Collector)` | Names each field that holds weights. The compiler writes it for an implementation with no body. |
| `parameters(mut self) -> list[Parameter[float32]]` | The model's parameters, for an optimizer. |
| `named_parameters(mut self) -> list[(str, Parameter[float32])]` | Each parameter with its name, such as `hidden.weight`. |
| `state_dict(self) -> dict[str, Tensor[float32]]` | The tensor each parameter holds now, by name. |
| `load_state_dict(mut self, state) -> Result[int64, str]` | Replaces every parameter with the tensor of its name, and gives how many it replaced. Changes nothing and gives an error when a name is missing or a shape differs. |

The compiler-written `collect` walks three kinds of field, in the
order the class declares them:

| Field type | Parameters named |
| --- | --- |
| `Parameter[float32]` | `name` |
| A type that implements `Module`, or `dyn Layer`, `dyn Module`, or a trait object of a trait of the same module that extends one of them | `name.` and the names inside it, such as `hidden.weight` |
| A list of such a type | `name.0.`, `name.1.`, and so on |

A field of any other type holds no weights and is left out: a number, a
string, a plain `Tensor`. A plain `Tensor` field is a constant of the
model, and it does not train.

A field that holds weights in another shape is an error, `AU2046`, so a
derived `collect` never leaves weights out silently. Such shapes are a
union as in `Linear | None`, a tuple, a dictionary, a nested list, a list
of parameters, and a `Parameter` of another dtype. A generic class cannot
derive `Module` either. For those, write `collect` by hand. It calls a
`Collector` once for each field:

| Collector method | Field |
| --- | --- |
| `add(name, module)` | A layer or another model: anything that implements `Module`. |
| `add_list(name, modules)` | A list of modules of one type. |
| `parameter(name, param)` | A `Parameter[float32]` of the model's own. |

```aura
from tensor import Collector, Linear, Module

class Pair:
    left: Linear
    right: Linear | None

impl Module for Pair:
    def collect(self, into: mut Collector) -> None:
        into.add("left", self.left)
        match self.right:
            case None:
                return
            case Linear as right:
                into.add("right", right)

def main():
    return
```

A weight that a hand-written `collect` does not name is not given to the
optimizer and does not train.

`Module` keeps the rule in [What Can Change](#what-can-change).
`parameters()`, `named_parameters()`, and `load_state_dict()` take
`mut self`. `state_dict()` reads a model that is not `mut`, and the
tensors it gives are values: changing the model later does not change
them. A program cannot read what a `Collector` holds, so `collect`
gives no second way to a model's weights.

`Layer` is the trait of a module whose `forward` maps one
`Tensor[float32]` to another. `Linear`, `LayerNorm`, `MixtureOfExperts`,
`Conv2d`, `BatchNorm2d`, `MaxPool2d`, `AvgPool2d`, `Flatten`, `ReLU`,
`GELU`, and `Sequential` implement it, and so can a model of
your own. A `Sequential` holds a list of `dyn Layer`. `Embedding` and
`MultiheadAttention` are modules and not layers, because their `forward`
takes other arguments.

### Training and Evaluation Mode

A `BatchNorm2d` works in one of two modes. In training mode, the mode it
starts in, `forward` uses the mean and variance of the batch, and moves
`running_mean` and `running_var` toward them by `momentum`, which is
0.1. In evaluation mode, `forward` uses the running statistics.

`model.train()` and `model.eval()` set the mode of every layer of a
model. Both take `mut self`. `Module` gives them to every model.

The running statistics are saved by `state_dict()` and loaded by
`load_state_dict()`. They are not parameters: `parameters()` leaves them
out, so no optimizer changes them. `forward` in training mode updates
them through a model that is not `mut`. This is the one place a layer
changes what it holds without a `mut` binding, and the weights still
follow the rule in [What Can Change](#what-can-change).

A hand-written `collect` names a tensor of this kind with
`into.buffer(name, param)`, and a mode flag with `into.mode(flag)`.

### Differences From PyTorch

- A tensor's dtype is part of its type: `Tensor[float32]`.
- The device and the random seed are arguments. There is no default
  device, global seed, or gradient mode to set.
- A layer's weight has shape `[in_features, out_features]`.
- `dim` and `keepdim` are spelled as in PyTorch. Aura's `Array` uses
  `axis` for the same thing.
- `step()` clears the gradients it used.
- A model implements `Module` with `impl Module for Net`. It does not
  inherit from a base class, and `model.forward(x)` is called by name:
  `model(x)` is not a call.
- `state_dict()` gives the tensors as values, not as live references to
  the weights.

## Saving and Loading

Tensors are saved in the safetensors file format, which PyTorch and the
Hugging Face libraries read and write. The functions that load also read
GGUF files, the format of llama.cpp.

| API | Result |
| --- | --- |
| `save(path, names, tensors) -> Result[int64, str]` | Writes a list of tensors of one dtype under a list of names. Gives the file's length in bytes. |
| `weight_names(path) -> Result[list[str], str]` | The names of the tensors in a file, in the file's order. |
| `load_float32(path, name, device) -> Result[Tensor[float32], str]` | One float tensor of a file. A tensor stored as `float16`, `bfloat16`, `float64`, or in 4 to 8 bits is converted. |
| `load_float16(path, name, device) -> Result[Tensor[float16], str]` | One float tensor of a file as halves. A tensor stored at another width is rounded. |
| `load_bfloat16(path, name, device) -> Result[Tensor[bfloat16], str]` | One float tensor of a file as `bfloat16` floats. A tensor stored at another width is rounded. |
| `load_int64(path, name, device) -> Result[Tensor[int64], str]` | One integer tensor of a file. |

The error is a message that names the file and what is wrong with it. A
tensor the file stores with no axes loads with shape `[1]`. `save`
writes a `Tensor[float16]` as the format's `F16` and a
`Tensor[bfloat16]` as its `BF16`, two bytes an element.

## Weights in 4 to 8 Bits

A language model reads all its weights for each token it writes, so a model
whose weights are smaller writes faster. A `PackedTensor` is a weight matrix
that takes 4 to 8 bits an element. Models in this form are published as GGUF
files.

```aura
from tensor import Device, Tensor, load_packed, pack


def main() -> None:
    device = Device.default()
    weight = Tensor[float32].full([2, 32], 0.5, device)
    match pack(weight, "q8_0"):
        case Ok(packed):
            x = Tensor[float32].full([1, 32], 1.0, device)
            print(f"{packed.format()} {packed.shape()}")
            print(packed.linear(x).to_array())
        case Err(message):
            print(message)
    match load_packed("model.gguf", "blk.0.attn_q.weight", device):
        case Ok(packed):
            print(packed.format())
        case Err(_):
            print("no such file")
```

| API | Result |
| --- | --- |
| `load_packed(path, name, device) -> Result[PackedTensor, str]` | One matrix of a GGUF file, with the values the file gives it. The file keeps it as `Q4_0`, `Q8_0`, `Q4_K`, `Q5_K` or `Q6_K`. |
| `pack(matrix, format) -> Result[PackedTensor, str]` | A `Tensor[float32]` rounded to `"q8_0"` or `"q4_0"`. Its rows have a multiple of 32 elements. |
| `linear(x)` | The last axis of `x` times the matrix. The result has the dtype of `x`, which is `float32`, `float16` or `bfloat16`. |
| `rows(indices, like)` | For each index of a `Tensor[int64]`, that row of the matrix, in the dtype of `like`. An embedding layer reads its rows this way. On CUDA an index outside the matrix gives zeros. On the CPU it is an error. |
| `to_float32()` | The matrix as a `Tensor[float32]`. |
| `shape()`, `format()`, `device()`, `to(device)`, `clone()` | As on a `Tensor`. `format()` is `"q4_0"`, `"q8_0"`, `"q4_k"`, `"q5_k"` or `"q6_k"`. |

- The shape is `[outputs, inputs]`, as in the file. `tensor.linear` takes a
  weight the other way round.
- There is no bias. Add one with `+`.
- A packed matrix has no gradient. Train with `to_float32()`.
- On CUDA a product with 64 tokens or more writes the matrix out in the
  dtype of `x` first. In `float16` and `bfloat16` that rounds the elements.
- On Metal the kernels read the packed elements for any number of tokens.

A GGUF file also holds values beside its tensors, such as the number of
layers and the words of the tokenizer:

| API | Result |
| --- | --- |
| `gguf_ints(path, key) -> Result[list[int64], str]` | The integers named `key`, such as `qwen3.block_count`. A value that is not a list gives one element. A `bool` is 0 or 1. |
| `gguf_floats(path, key) -> Result[list[float64], str]` | The floats named `key`. |
| `gguf_strings(path, key) -> Result[list[str], str]` | The strings named `key`. |

## When the Work Runs

The CPU device runs each operation when it is called.

A GPU device waits. An operation gives a tensor that knows its shape and
dtype but has not been computed. The whole expression behind a tensor
runs as one piece of GPU work when the program reads it: `to_array()`,
`item()`, `to(device)`, or `eval()`. This is why a long expression costs
one trip to the GPU and not one for each operator.

```aura fragment
z = (x * y + x).sqrt()    # nothing has run on the GPU
z.eval()                  # the three operations run together
```

Aura compiles each distinct expression for the GPU once and keeps it. A
loop that evaluates the same expression over tensors of the same shapes
pays that cost on its first pass only.

A matrix product whose operands wait on a chain of 32 or more operations
starts that work when the product is made. The GPU computes it while
the program builds the operations that follow, so a deep model keeps
the GPU busy from the start of a pass. Nothing starts early while work
that records gradients waits, so turn gradients off for a model that
only predicts.

A chain of more than 8,192 waiting operations runs when it reaches that
length, so a loop that never reads a result cannot grow without bound.

The results do not depend on when the work runs.

## What Runs on the GPU

On a GPU device these run on the GPU:

- `+`, `-`, `*`, `minimum`, `maximum`, negation, and comparisons, for
  float and integer tensors
- `/`, `pow`, `abs`, `sqrt`, `exp`, `log`, `sin`, `cos`, the four
  reductions, and `matmul` of operands of rank two or more, for float
  tensors
- `where`, `reshape`, `flatten`, `transpose`, `permute`
- `tanh`, `sigmoid`, `erf`, `slice`, `index_select`, `index_add`, `cat`,
  `expand`, `argmax`, `argmin`, and the random tensors. On Metal the
  indexed operations need macOS 12 and the random tensors need macOS 13.
  An older system runs them on the CPU. A normal tensor of more than
  1,073,741,823 elements also runs on the CPU.
- conversions from an integer dtype to a float dtype, and from `int32` to
  `int64`
- the products and the rows of a `PackedTensor`

A float tensor is `float16`, `bfloat16` or `float32` on both, and also
`float64` on CUDA. `index_add` on a 16-bit float tensor runs on the
CPU.

An attention splits `[batch, length, width]` rows into heads with a
`reshape` and a `permute`. On CUDA the products of the attention read
each head where it lies in the rows, so the split copies nothing.
Setting `AURA_TENSOR_HEADS_IN_PLACE=0` turns this off, which is useful
only for measuring it.

Every other operation on a GPU tensor runs on the CPU and gives a tensor
on the same device: integer reductions and `abs`, which are checked for
overflow, conversions from a float to an integer, which are checked for
range, integer `matmul`, and `matmul` with a rank-one operand. So every
operation exists on every device and means the same thing. An empty
tensor is always computed on the CPU.

Tensors that are evaluated together, such as the weights an optimizer
step updates, run as one piece of work on both GPU devices. The work
they share is computed once.

The two GPU devices do the work differently. Metal hands most expressions
to Apple's MPSGraph. Expressions with 16-bit floats, a `PackedTensor`, a
paged cache, `sample`, or a `slice` or `index_select` of integers run as
Metal kernels that Aura writes, on an M1 or a later chip with macOS 14 or
later. Other Macs compute those on the CPU. CUDA has no library of elementwise operations, so
Aura writes the expression as one CUDA kernel, compiles it the first time
the expression is evaluated, and keeps the compiled kernel. A chain of
elementwise operations is a single pass over the data with no temporary
tensors in between. `matmul` is a cuBLAS call. The first evaluation of
each distinct expression on CUDA therefore takes 10 to 20 milliseconds,
and later ones take none of that. Compiled kernels are also kept on disk,
in `cuda-kernels` under `~/.cache/aura` (or under `AURA_CACHE_DIR` when
it is set), so a later run of the program does not compile them again.
The directory can be deleted at any time.

## Running Language Models

These functions run a language model that serves many texts at once. The
texts share one cache of keys and values, and each step reads tokens from any
mix of them. The [inference example](https://github.com/johnolafenwa/Aura/tree/main/examples/packages/inference)
runs Qwen3 and Llama models with them.

| Function | Meaning |
| --- | --- |
| `page_table(rows, positions, pages, pages_per_row, page_tokens, page_count, device) -> Result[PageTable, str]` | Where the tokens of a step belong. Token `i` is at place `positions[i]` of the text in row `rows[i]`. `pages` lists the pages of each row in order, with -1 past the end. |
| `write_pages(cache, values, table)` | The cache with the `[tokens, heads, width]` entries `values` in their places. A cache has the shape `[pages, heads, page_tokens, width]`. |
| `paged_attention(query, keys, values, table)` | The attention of each token over its own text, up to and including itself. |
| `rotary_rates(width, base)` | The usual rates of rotary positions, `width / 2` of them. |
| `rotary_table(rates, count, device) -> RotaryTable` | The angles of positions below `count`. |
| `RotaryTable.rotate(x, positions)` | The `[tokens, heads, width]` vectors of `x` turned by their positions. |
| `sample(scores, limits, choices)` | One token for each row of `scores`. |
| `start(tensors)` | Starts the work of the tensors and does not wait for it. |
| `Replay` | Runs a step again over new tensors without describing it again. |
| `compiled_plans() -> int64` | How many pieces of work the program has made kernels for. |

A text may hold its pages in any order, and several texts may read the same
page, for example when they begin with the same words. A token with row -1
fills a step up to a fixed size: it writes nothing and gives zeros. The
kernels depend on the number of tokens in a step and not on whose they are,
so a server compiles a few sizes before its first request and none later.

`write_pages` gives a new cache and leaves the old one as it was. When nothing
else holds the old cache, a CUDA device writes into its memory and copies
nothing. So move the cache in, and keep only the result:

```aura fragment
keys = write_pages(keys, new_keys, table)
values = write_pages(values, new_values, table)
mixed = paged_attention(query, keys, values, table)
```

A cache may have fewer heads than the queries. Each of its heads then serves
the same number of query heads.

`sample` takes a temperature and a top-p for each row in `limits`, a
`[rows, 2]` tensor, and a top-k, a seed and a place in the text in `choices`,
a `[rows, 3]` tensor. A temperature of zero takes the best token. Top-k keeps
that many of the best tokens, or all of them when it is zero. Top-p then
keeps the best tokens whose chances add up to it. The same scores, seed and
place give the same token on every device, whatever the other rows hold.

`start` lets a program prepare its next step while a GPU device runs this
one. The next step can use a tensor of the running one, such as the tokens it
picks. Reading a started tensor waits for that tensor and not for work that
was started after it. On the CPU device the work is done when `start`
returns, and so is the work Metal hands to MPSGraph.

A model asks for thousands of operations in each step, and they are the same
ones every time. Describing them again can take the program longer than the
GPU needs to run them. A `Replay` keeps a step and runs it again over new
tensors:

```aura fragment
mut replay = Replay()

replay.give(cache)
replay.give(tokens.clone())
if not replay.run(0):
    # The step is not known yet, so describe it.
    (last, cache) = step(replay.take_bfloat16(), tokens)
    replay.give(last)
    replay.give(cache)
    replay.record(0, 1)
last = replay.take_int64()
cache = replay.take_bfloat16()
```

- `give` hands over each tensor that the step reads, and `give_table` a page
  table. Give the caches themselves and not clones of them, so that the step
  can write into their memory.
- `run(key)` runs the step that is kept for tensors of these shapes. When it
  is false, `take_int64`, `take_float32`, `take_float16` and `take_bfloat16`
  give the tensors back in order. Then describe the step and `give` its
  results.
- `record(key, read)` starts that step and keeps it. The program reads the
  elements of the first `read` results.
- The step must depend on the given tensors alone. Whatever else it reads
  must be the same tensors every time, such as weights.

A step runs without its description once it was described the same way twice
in a row. A step is not kept when it reads an element on the way, when it has
gradients, or on the CPU, which runs each operation at once. The results are
the same either way.

## Results Across Devices

| Operation | GPU result compared with the CPU device |
| --- | --- |
| Integer arithmetic, comparisons, `where`, shape changes | Equal. |
| `+`, `-`, `*`, `/`, `sqrt`, `abs`, `minimum`, `maximum`, `min`, `max` on `float32` | Equal. |
| `sum`, `mean`, `matmul` | Within a few units in the last place. The GPU adds in a different order. |
| `exp`, `log`, `sin`, `cos`, `pow`, `tanh`, `sigmoid`, `erf`, `randn` | Within a few units in the last place. |
| `slice`, `index_select`, `cat`, `expand`, `argmax`, `argmin`, `rand`, `write_pages`, `sample` | Equal. |
| `paged_attention` | Within a few units in the last place. |
| `+`, `-`, `*`, `/`, `sqrt` and the conversions on `float16` and `bfloat16` | Equal. |
| `sum`, `mean` and the functions on `float16` and `bfloat16` | Within a few steps of the dtype. |
| `matmul` on `float16` and `bfloat16` | Close. Both devices add the terms of a product in `float32` and round the sum once. |
| `linear` of a `PackedTensor` | Close, as `matmul` of the dtype. Its `rows` and `to_float32` are equal. |
| `index_add` | Within a few units in the last place. The GPU adds in a different order, and the order can differ from one run to the next. |

The test suite checks these on a machine with a GPU. The hosted CI
machines have no usable GPU, so the GPU checks run on a developer Mac and
on an NVIDIA machine and report that they were skipped elsewhere. The
generated CUDA kernels are also compiled for the CPU and checked on every
CI run.

## Errors

| Code | When |
| --- | --- |
| `AU4007` | Shapes that do not broadcast, operands of different dtypes or devices, an axis outside the rank, `item()` on a tensor with more than one element, `float64` on the Metal device, a device this machine does not have, or a GPU failure. |

## Limits

- No integer division. `Array` has none either.
- `aura verify` models tensor shapes but not devices or element values,
  so a device mismatch is a runtime failure.
- Convolution and pooling take square kernels over two dimensions, with
  one stride and one padding for both. There is no dilation, no groups,
  and no one- or three-dimensional form.
- No `float16` or `bfloat16` number, array, layer or optimizer: both are
  tensor dtypes for inference.
- One GPU. A tensor does not span devices or machines.
- No way yet to write your own GPU operation. That is the planned kernel
  layer, which will work on these same tensors without copying them.
