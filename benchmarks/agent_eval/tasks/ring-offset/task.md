# Ring Buffer Offset

`ring_offset(head: int64, distance: int64, capacity: int64) -> int64`

Return the physical slot reached by moving `distance` slots forward from
`head` in a circular buffer. Slots range from zero through
`capacity - 1`. Capacity is positive, and both head and distance are
valid slot numbers. The calculation must handle every allowed `int64`
input, including when head plus distance exceeds the integer range.
