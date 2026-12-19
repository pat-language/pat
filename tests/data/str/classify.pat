"""The classifications of a str and of a char: ASCII, Python's on ASCII
text."""

def main():
    """Print each method on each text, then on each of its chars."""
    var texts = [
        "",
        "0123",
        "12a",
        "abc",
        "aBc",
        "ABC",
        "AB1",
        "ab1",
        " \t\n\r",
        "\x0b\x0c\x1c\x1f",
        " x",
        "é",
        "É",
        "1.5",
        "-1",
        "a b",
        "A_B",
    ]
    for i in range(len(texts)):
        var t = texts[i]
        print(
            i,
            t.isdigit(),
            t.isdecimal(),
            t.isnumeric(),
            t.isalpha(),
            t.isalnum(),
            t.isspace(),
            t.isupper(),
            t.islower(),
        )
    var line = ""
    for ch in "a7Z \t_é\n":
        line += f"{int(ch)}:{ch.isdigit()}{ch.isalpha()}{ch.isalnum()}{ch.isspace()}{ch.isupper()}{ch.islower()}{ch.isdecimal()}{ch.isnumeric()} "
    print(line)
    var n = 0
    for ch in "80x":
        if ch.isdigit():
            n += 1
    print(n)
