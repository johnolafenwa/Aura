def strip_line_ending(line):
    if "\r\n" in line:
        return line.split("\r\n", 1)[0]
    if "\n" in line:
        return line.split("\n", 1)[0]
    return line
