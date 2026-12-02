def multiset_intersection(left: list[int], right: list[int]) -> list[int]:
    unmatched = right.copy()
    result = []
    for value in left:
        if value in unmatched:
            unmatched.remove(value)
            result.append(value)
    return result
