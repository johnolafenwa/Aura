def roman_value(text: str) -> int:
    ones_digits = ("", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX")
    tens = len(text) - len(text.lstrip("X"))
    rest = text[tens:]
    if tens > 3 or rest not in ones_digits:
        return 0
    return tens * 10 + ones_digits.index(rest)
