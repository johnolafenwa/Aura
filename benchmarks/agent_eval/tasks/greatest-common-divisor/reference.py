def greatest_common_divisor(left: int, right: int) -> int:
    while right:
        left, right = right, left % right
    return left
