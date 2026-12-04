# Saturates positive overflow only.
def saturating_add(left, right):
    return min(2**63 - 1, left + right)
