import csv

def csv_split_two(line):
    try:
        fields = next(csv.reader([line]))
    except (StopIteration, csv.Error):
        return []
    return fields if len(fields) == 2 else []
