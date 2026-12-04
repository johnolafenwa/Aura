# Topological Order

Return an ordering of all nodes in which each source appears before its
edge's destination. If more than one ordering works, return the
lexicographically smallest one. Return an empty list if the graph has a
cycle or has no nodes. There are 0 to 6 nodes numbered from 0 through
`n - 1`. The list `edges` has exactly `n * n` entries in row-major order.
Entry `edges[u * n + v]` is 1 for an edge from `u` to `v` and 0 otherwise.
Self-edges are allowed and count as cycles.

Aura: `def topological_order(edges: list[int64], n: int64) -> list[int64]`

Python: `def topological_order(edges: list[int], n: int) -> list[int]`
