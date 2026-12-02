def ring_offset(head: int, distance: int, capacity: int) -> int:
    return (head + distance) % capacity
