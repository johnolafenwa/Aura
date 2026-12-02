def roman_value(text):
    ones = ["", "I", "II", "III", "IIII", "V", "VI", "VII", "VIII", "VIIII"]
    for value in range(1, 40):
        if "X" * (value // 10) + ones[value % 10] == text:
            return value
    return 0
