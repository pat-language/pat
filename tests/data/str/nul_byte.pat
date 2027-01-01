"""A NUL inside a text beyond ASCII."""

def last[T: Display](x: T) -> str:
    """The end of a value's text.

    x: the value.
    returns: its last two characters.
    """
    var s = f"{x}é\0y"
    return str(s[len(s) - 1]) + str(s[-1])

def main():
    """Run."""
    var s = "é\0zy"
    var all = list(s)
    print(len(all), int(all[1]), all[2], all[3])
    print(sorted(set(s))[1:], [list("é\0z")[-1]], last(3))
    var one = s[1:2]
    print(int(char(one)), int(char(s[0:1])))
