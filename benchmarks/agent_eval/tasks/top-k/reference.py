from heapq import nlargest


def top_k(values: list[int], k: int) -> list[int]:
    return nlargest(min(len(values), max(0, k)), values)
