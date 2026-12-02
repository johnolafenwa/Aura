# Saturates to the maximum integer, which need not be a multiple.
def nearest_multiple(value, unit):
    remainder = value % unit
    result = value - remainder
    if remainder >= unit - remainder:
        result += unit
    return min(result, 2**63 - 1)
