"""Constant texts as tables: characters and bytes."""

from std.crypto import encode_utf8

NAME = "kernel é"
TITLE = NAME
CHARS = list("a\n\t\"\\é漢😀\0z")
BYTES = encode_utf8("é漢😀\0z")
OF_NAME: list[uint8] = encode_utf8(TITLE)
NONE = list("")
NO_BYTES = encode_utf8("")
FILE = embed_bytes("pat.toml")
ALIASED = list("abc")

def total(b: list[uint8]) -> int:
    """The bytes, added.

    b: the bytes.
    returns: their sum.
    """
    var n = 0
    for x in b:
        n += int(x)
    return n

def main():
    """Run."""
    print(CHARS, len(CHARS), CHARS[7] == '😀', CHARS[-1], int(CHARS[8]))
    print(BYTES, len(BYTES), BYTES[-1], uint8(0) in BYTES)
    print(OF_NAME, total(OF_NAME), len(NONE), NONE, len(NO_BYTES), NO_BYTES)
    print(len(FILE), FILE[0], FILE[-1], FILE[1:4])
    for c in NONE:
        print("never", c)
    for c in CHARS:
        print(int(c))
    var a = ALIASED
    print(a, ALIASED[1])
    print(NONE.get(0), list("ab")[1], BYTES == encode_utf8("é漢😀\0z"))
