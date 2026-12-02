# Returns the nearest integer in place of the floor.
from math import isqrt

def integer_square_root(value):
    root = isqrt(value)
    return root + (value - root * root > root)
