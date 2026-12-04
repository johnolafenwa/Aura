# Shortest Distance

Return the minimum total weight of a path from node `start` to node `end`
in a directed graph. Use zero for the path from a node to itself. Return
-1 if no path reaches the destination. There are 1 to 6 nodes numbered from
0 through `n - 1`. Both endpoints are valid nodes. The list `weights` has
exactly `n * n` entries in row-major order. Entry `weights[u * n + v]` is
the weight from `u` to `v`. An entry of -1 means no edge. All other entries
are between 0 and 50 inclusive, and zero is a valid edge weight.

Aura: `def shortest_distance(weights: list[int64], n: int64, start: int64, end: int64) -> int64`

Python: `def shortest_distance(weights: list[int], n: int, start: int, end: int) -> int`
