# Uses greater-than for the first position that wraps.
def ring_offset(head, distance, capacity):
    slot = head + distance
    return slot - capacity if slot > capacity else slot
