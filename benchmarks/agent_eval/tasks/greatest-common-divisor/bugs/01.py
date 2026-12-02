# Handles a zero first argument as if both arguments were zero.
from math import gcd

def greatest_common_divisor(left, right):
    if left == 0:
        return 0
    return gcd(left, right)
