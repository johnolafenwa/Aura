# Stable Multiset Intersection

Return the common entries of `left` and `right`. Each right-hand entry
can match only one equal left-hand entry. Use the earliest unmatched
left-hand entry first and preserve the order of the matched entries
from `left`. Each list contains at most 64 integers.

Aura: `def multiset_intersection(left: list[int64], right: list[int64]) -> list[int64]`

Python: `def multiset_intersection(left: list[int], right: list[int]) -> list[int]`
