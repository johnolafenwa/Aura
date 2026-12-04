def window_maxima(values, width):
    if not 1 <= width <= len(values):
        return []
    result = []
    for i in range(len(values) - width + 1):
        result.append(max(0, *values[i:i + width]))
    return result
