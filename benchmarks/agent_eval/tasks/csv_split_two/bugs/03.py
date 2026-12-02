import csv

def csv_split_two(line):
    if "\n" in line or "\r" in line:
        return []
    try:
        fields = next(csv.reader([line], skipinitialspace=True, strict=True))
    except (StopIteration, csv.Error):
        return []
    return fields if len(fields) == 2 else []
