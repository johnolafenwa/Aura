import csv


def csv_split_two(line: str) -> list[str]:
    if "\n" in line or "\r" in line:
        return []
    in_quotes = False
    field_start = True
    i = 0
    while i < len(line):
        char = line[i]
        if char == '"' and in_quotes:
            if i + 1 < len(line) and line[i + 1] == '"':
                i += 2
                continue
            in_quotes = False
        elif char == '"':
            if not field_start:
                return []
            in_quotes = True
        if not in_quotes and char == ",":
            field_start = True
        else:
            field_start = False
        i += 1
    try:
        fields = next(csv.reader([line], strict=True))
    except (csv.Error, StopIteration):
        return []
    return fields if len(fields) == 2 else []
