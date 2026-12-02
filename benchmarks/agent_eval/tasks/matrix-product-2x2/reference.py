def matrix_product(left: list[int], right: list[int]) -> list[int]:
    a, b, c, d = left
    e, f, g, h = right
    return [a*e + b*g, a*f + b*h, c*e + d*g, c*f + d*h]
