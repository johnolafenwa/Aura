def strip_line_ending(line):
    if line.endswith("\n"):
        return line[:-1]
    return line
