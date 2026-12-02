# Normalize Slice Bounds

`slice_bounds(length: int64, start: int64, stop: int64) -> list[int64]`

Return the nonnegative half-open bounds `[start, stop]` for a forward
slice. A negative input bound is relative to the end of the sequence.
Clamp each translated bound to the closed interval from zero through
`length`. If the resulting stop precedes the resulting start, return
an empty slice anchored at the resulting start. Length is nonnegative.
