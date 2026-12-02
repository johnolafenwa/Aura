# Uses the square-root limit of a signed 32-bit input.
from math import isqrt

def integer_square_root(value):
    return min(46340, isqrt(value))
