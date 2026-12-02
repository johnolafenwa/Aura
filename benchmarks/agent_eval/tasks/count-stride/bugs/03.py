# Uses a rounding numerator that can overflow a signed integer.
def count_stride(start, stop, stride):
    if start >= stop:
        return 0
    numerator = (stop - start + stride - 1 + 2**63) % 2**64 - 2**63
    return numerator // stride
