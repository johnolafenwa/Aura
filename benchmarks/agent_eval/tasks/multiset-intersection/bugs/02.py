from collections import Counter


def multiset_intersection(left, right):
    common = Counter(left) & Counter(right)
    return sorted(common.elements())
