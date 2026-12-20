# 0269. Tensor Device Checks

## Decision

Carry the device with a tensor's shape through the symbolic executor.
A constructor takes its device from its argument. A transfer takes its
destination. An operation on one tensor preserves its device. A matrix
product or an elementwise operation over two tensors requires matching
devices. Check the restriction on `float64` on Metal where a tensor is
made, converted or transferred. Check numeric scalar arguments against
the tensor dtype. A cast that can fail on the value of an element
keeps its runtime check even when shape and device are known.

Represent a device by the same kind the standard module stores.
A successful optional device lookup identifies the device. Availability
is a runtime fact. Never use two independent parameters' matching
shapes or dtypes as evidence that their devices match.

## Consequences

The checks use the existing library preconditions. Hardware availability,
allocation, element values and numeric conversion failures remain runtime
concerns. A caller learns the device of a user function's result from its
contract. It cannot infer the device from the function's body.
