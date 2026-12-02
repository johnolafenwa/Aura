def multiset_intersection(left, right):
    allowed = set(right)
    return list(dict.fromkeys(value for value in left if value in allowed))
