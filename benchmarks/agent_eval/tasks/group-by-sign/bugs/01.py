def group_by_sign(values):
    return [[x for x in values if x <= 0], [], [x for x in values if x > 0]]
