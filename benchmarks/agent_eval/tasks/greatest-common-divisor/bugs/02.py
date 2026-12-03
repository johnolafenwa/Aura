# Returns the remainder from the last Euclidean step.
def greatest_common_divisor(left, right):
    while right:
        left, right = right, left % right
    return right
