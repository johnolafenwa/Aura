def topological_order(edges, n):
    remaining = set(range(n))
    order = []
    while remaining:
        ready = [v for v in remaining if not any(edges[u*n+v] for u in remaining)]
        if not ready:
            break
        chosen = min(ready)
        remaining.remove(chosen)
        order.append(chosen)
    return order
