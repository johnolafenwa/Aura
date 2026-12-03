# Continues alternating month lengths after July.
def days_in_month(year, month):
    if not 1 <= month <= 12:
        return 0
    if month == 2:
        return 29 if year % 400 == 0 or year % 4 == 0 and year % 100 != 0 else 28
    return 31 if month % 2 else 30
