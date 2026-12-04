def window_maxima(values, width):
    if not 1 <= width <= len(values):
        return []
    return [max(values[i:i + width]) for i in range(len(values) - width)]
