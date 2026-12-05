"""Strings: iteration by character, ASCII or not, and the string methods

at their edges (an empty separator, positions out of range or reversed).
"""

def vowels(s: str) -> int:
    """The vowels of a text.

    s: the text.
    returns: how many of its characters are vowels.
    """
    var n = 0
    for c in s:
        if c == ' ':
            continue
        if c == 'a' or c == 'e' or c == 'i' or c == 'o' or c == 'u' or c == 'é' or c == 'ö':
            n += 1
    return n

def main():
    """Every method, ASCII and not."""
    var t = "  héllo, wörld,,x  "
    var marked = ""
    for c in "日本 ok":
        marked = marked + str(c) + "|"
    print(marked, vowels(t), vowels(""))
    print(
        t.trim(),
        t.split(","),
        "a,b,,c".split(","),
        "日本".split(""),
        "".split(""),
        "xx".split("x"),
    )
    print(", ".join(t.split(",")), "-".join([]), "日".join(["a", "本", ""]), "".join(["x", "y"]))
    print(
        t.starts_with("  h"),
        t.ends_with("x  "),
        t.ends_with("a much longer suffix"),
        "abc".starts_with(""),
    )
    print(
        "héllo".slice(1, 3),
        "héllo".slice(-3, 2),
        "abc".slice(2, 1),
        "abcdef".slice(-100, 100),
        "x".slice(0, 0),
    )
    # bytes: offsets without decoding (é and ö take two bytes)
    var rec = "@r1 desc\nACGT\n+\nIIII\n"
    var sp = rec.find(" ")
    print(rec.byte_len(), t.byte_len(), len(t), rec.byte(0), rec.byte(-1), "é".byte(0))
    print(
        sp,
        rec.find("+\n"),
        rec.find("zz"),
        rec.find(""),
        rec.find_from("\n", sp),
        rec.find_from("\n", 100),
        rec.find_from("@", -3),
    )
    print(
        rec.byte_slice(1, sp),
        rec.byte_slice(sp, 1),
        t.byte_slice(t.find("w"), t.find(",,")),
        t.byte_slice(-5, 3),
    )
    var lines = 0
    var at = rec.find("\n")
    while at >= 0:
        lines += 1
        at = rec.find_from("\n", at + 1)
    print(lines)
    # numbers in text: Python's float() and int() grammar, None where
    # Python raises
    for s in ["1.5e3", " -2.5 ", ".5", "-inf", "1e", "abc"]:
        print(s.parse_float())
    for s in ["42", " -7 ", "9223372036854775808", "1.0"]:
        print(s.parse_int())
