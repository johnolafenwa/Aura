def saturating_abs(value: int) -> int:
    return min(abs(value), 2**63 - 1)
