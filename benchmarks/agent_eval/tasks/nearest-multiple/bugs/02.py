# Uses a floating-point quotient and loses precision near the limits.
import math

def nearest_multiple(value, unit):
    result = math.floor(value / unit + 0.5) * unit
    return result if result < 2**63 else -1
