# Leaves the minimum signed value unchanged when negation overflows.
def saturating_abs(value):
    if value == -(2**63):
        return value
    return abs(value)
