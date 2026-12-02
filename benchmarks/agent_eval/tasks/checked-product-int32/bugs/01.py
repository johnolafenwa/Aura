# Wraps when the result does not fit in a signed 32-bit integer.
def checked_product_int32(left, right):
    return (left * right + 2**31) % 2**32 - 2**31
