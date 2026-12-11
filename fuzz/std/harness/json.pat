"""Fuzz harness for std.json: the input file's text (ill-formed UTF-8
replaced) is read by `json_loads`; a value is written back and read
again, and must give the same text."""

from std.args import argv
from std.crypto import decode_utf8_lossy
from std.json import json_dumps, json_loads

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var text = decode_utf8_lossy(read_bytes(argv()[0])?)
    try:
        var v = json_loads(text)
        var out = json_dumps(v)
        print("ok", out)
        print("pretty", json_dumps(v, indent = 1, ensure_ascii = false, sort_keys = true))
        var again = json_dumps(json_loads(out))
        if again != out:
            panic("json round trip: " + out + " -> " + again)
    except ValueError as e:
        print("ValueError", e.message().split("\0")[0])
