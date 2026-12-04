# Forms the sum in a signed 64-bit accumulator before wrapping.
def ring_offset(head, distance, capacity):
    signed_sum = (head + distance + 2**63) % 2**64 - 2**63
    return signed_sum % capacity
