def group_by_sign(values):
    groups = [[x for x in values if x < 0], [0] * values.count(0),
              [x for x in values if x > 0]]
    return [group for group in groups if group]
