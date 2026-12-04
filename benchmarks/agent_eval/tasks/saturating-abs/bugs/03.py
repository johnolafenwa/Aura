# Uses 32-bit saturation for a 64-bit input.
def saturating_abs(value):
    return min(abs(value), 2**31 - 1)
