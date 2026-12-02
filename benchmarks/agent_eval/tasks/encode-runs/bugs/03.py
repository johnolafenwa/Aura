# Counts the repeated values without counting the first in each run.
from itertools import groupby

def encode_runs(values):
    return [[value, len(list(group)) - 1] for value, group in groupby(values)]
