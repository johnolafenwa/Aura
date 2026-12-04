# Requires the same magnitude limit for both positive and negative values.
def checked_product_int32(left, right):
    product = left * right
    if abs(product) > 2**31 - 1:
        raise OverflowError
    return product
