# Merge Two Closed Intervals

`merge_intervals(first_start: int64, first_end: int64, second_start: int64, second_end: int64) -> list[int64]`

Merge two closed intervals. Each start is at most its corresponding end.
If they intersect, return their union as `[start, end]`. If they are
disjoint, return `[earlier_start, earlier_end, later_start, later_end]`.
A shared endpoint is an intersection. Consecutive integer endpoints
that differ by one belong to separate intervals.
