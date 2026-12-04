def multiset_intersection(left, right):
    allowed = set(right)
    return [value for value in left if value in allowed]
