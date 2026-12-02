def stable_dedupe(values):
    return list(reversed(list(dict.fromkeys(reversed(values)))))
