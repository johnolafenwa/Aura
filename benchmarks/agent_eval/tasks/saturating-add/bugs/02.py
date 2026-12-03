# Uses a symmetric range around zero.
def saturating_add(left, right):
    limit = 2**63 - 1
    return min(limit, max(-limit, left + right))
