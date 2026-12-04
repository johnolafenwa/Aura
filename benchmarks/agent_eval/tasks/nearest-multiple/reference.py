def nearest_multiple(value: int, unit: int) -> int:
    quotient, remainder = divmod(value, unit)
    if remainder >= unit - remainder:
        quotient += 1
    nearest = quotient * unit
    return nearest if nearest < 2**63 else -1
