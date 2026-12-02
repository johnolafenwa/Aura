# Interprets negative indexes as wrapping offsets.
def slice_bounds(length, start, stop):
    if not length:
        return [0, 0]
    lo = start % length if start < 0 else min(start, length)
    hi = stop % length if stop < 0 else min(stop, length)
    return [lo, max(lo, hi)]
