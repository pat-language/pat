"""Fuzz harness for `str.parse_int` and `str.parse_float`: each line of
the input, and each blank-separated word, read as both; a number read is
written back and must read again as itself."""

from std.args import argv
from std.crypto import decode_utf8_lossy

def number(s: str):
    """Read one text as an int and as a float.

    s: the text.
    """
    match s.parse_int():
        case Some(i):
            print("int", i)
            if str(i).parse_int() != Some(i):
                panic("parse_int round trip: " + s)
        case None:
            print("int None")
    match s.parse_float():
        case Some(f):
            print("float", f)
            if f == f and str(f).parse_float() != Some(f):
                panic("parse_float round trip: " + s)
        case None:
            print("float None")

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var text = decode_utf8_lossy(read_bytes(argv()[0])?)
    for line in text.split("\n"):
        number(line)
        for w in line.split(" "):
            number(w)
