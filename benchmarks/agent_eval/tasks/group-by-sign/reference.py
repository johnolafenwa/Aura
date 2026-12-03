def group_by_sign(values: list[int]) -> list[list[int]]:
    groups = [[], [], []]
    for value in values:
        group = int(value > 0) - int(value < 0) + 1
        groups[group].append(value)
    return groups
