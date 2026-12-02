import csv

def csv_split_two(line):
    fields = line.split(",")
    if len(fields) != 2:
        return []
    return [field.strip('"') for field in fields]
