def merge_sorted(left, right):
    order = []
    i = j = 0
    while i < len(left) and j < len(right):
        if left[i] <= right[j]:
            order.append(left[i])
            i += 1
        else:
            order.append(right[j])
            j += 1
    return order
