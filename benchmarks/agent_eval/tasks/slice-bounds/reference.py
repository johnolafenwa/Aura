def slice_bounds(length: int, start: int, stop: int) -> list[int]:
    start, stop, _ = slice(start, stop).indices(length)
    return [start, max(start, stop)]
