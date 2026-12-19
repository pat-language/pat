"""String and char escapes: Python's, in plain strings, f-strings and
char literals; a raw string keeps its backslashes, and an unknown escape
keeps its backslash."""

def codes(s: str) -> list[int]:
    """The code points of a string.

    s: the string.
    returns: each character's code.
    """
    return [int(c) for c in s]

def main():
    """Escapes as code points."""
    print(codes("\a\b\t\n\v\f\r"))
    print(codes("\0\7\12\101\1234\08\777"))
    print(codes("\x41\u00e9\U0001F600"))
    print(codes("\\ \' \""))
    print(int('\v'), int('\f'), int('\a'), int('\b'), int('\0'), int('\101'))
    print(codes(f"{1}\v{2}\b"))
    print(codes(r"\v\b\0"), len(r"\n"))
    print(codes("\q\8\N{DASH}"))
    print("\v" == "\x0b", "\f" == "\x0c", "\a" == "\x07", "\b" == "\x08")
