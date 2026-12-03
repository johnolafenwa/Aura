from calendar import monthrange


def days_in_month(year: int, month: int) -> int:
    return monthrange(year, month)[1] if 1 <= month <= 12 else 0
