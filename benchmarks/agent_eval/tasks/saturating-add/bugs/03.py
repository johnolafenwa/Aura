# Wraps instead of saturating.
def saturating_add(left, right):
    return (left + right + 2**63) % 2**64 - 2**63
