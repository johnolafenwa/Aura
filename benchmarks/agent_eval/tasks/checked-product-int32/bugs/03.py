# Checks only the positive side of the result range.
def checked_product_int32(left, right):
    product = left * right
    if product > 2**31 - 1:
        raise OverflowError
    return product
