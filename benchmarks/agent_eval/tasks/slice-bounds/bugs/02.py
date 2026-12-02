# Keeps a reversed pair of normalized endpoints.
def slice_bounds(length, start, stop):
    lo, hi, _ = slice(start, stop).indices(length)
    return [lo, hi]
