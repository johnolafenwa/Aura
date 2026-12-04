# Wraps at the final physical slot instead of the capacity.
def ring_offset(head, distance, capacity):
    return (head + distance) % max(1, capacity - 1)
