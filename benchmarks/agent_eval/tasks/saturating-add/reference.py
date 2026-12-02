def saturating_add(left: int, right: int) -> int:
    return max(-(2**63), min(2**63 - 1, left + right))
