# Rounds ties toward the smaller multiple.
def nearest_multiple(value, unit):
    remainder = value % unit
    result = value - remainder
    if remainder > unit - remainder:
        result += unit
    return result if result < 2**63 else -1
