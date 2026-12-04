def roman_value(text):
    ones = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"]
    for value in range(1, 40):
        if "X" * (value // 10) + ones[value % 10] == text.strip().upper():
            return value
    return 0
