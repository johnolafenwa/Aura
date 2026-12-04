# Page Bounds

`page_bounds(total: int64, page: int64, page_size: int64) -> list[int64]`

Return the half-open bounds `[start, end]` of a zero-based page of items.
A full page contains `page_size` items. A partial final page stops at
`total`. An empty page at or beyond the end gives `[total, total]`.
The total is nonnegative. Pages range from 0 through 1,000,000 and page
sizes range from 1 through 1,000,000.
