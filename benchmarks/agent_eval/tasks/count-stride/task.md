# Count a Strided Range

`count_stride(start: int64, stop: int64, stride: int64) -> int64`

Count the values a range emits when it starts at `start`, adds
`stride` at each step, and stops before `stop`. Return zero when the
starting value is already at or beyond the stop. Both endpoints are
nonnegative and the stride is positive. Use constant time and handle
the full signed 64-bit input range within these bounds.
