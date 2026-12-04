# Clamps negative indexes directly without first translating them.
def slice_bounds(length, start, stop):
    lo = min(length, max(start, 0))
    hi = min(length, max(stop, 0))
    return [lo, max(lo, hi)]
