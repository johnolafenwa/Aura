# Treats two numbers as coprime if neither divides the other.
def greatest_common_divisor(left, right):
    smaller, larger = sorted((left, right))
    if smaller == 0 or larger % smaller == 0:
        return smaller or larger
    return 1
