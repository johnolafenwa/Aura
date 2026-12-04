# Groups all occurrences of each value together.
from collections import Counter

def encode_runs(values):
    return [[value, count] for value, count in Counter(values).items()]
