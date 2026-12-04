def checked_product_int32(left: int, right: int) -> int:
    product = left * right
    if not -(2**31) <= product < 2**31:
        raise OverflowError("product is outside the signed 32-bit range")
    return product
