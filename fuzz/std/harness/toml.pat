"""Fuzz harness for std.toml: the input file's text (ill-formed UTF-8
replaced) is read by `toml_loads`; a value is written as JSON, which
must read back as the same text."""

from std.args import argv
from std.crypto import decode_utf8_lossy
from std.json import json_dumps, json_loads
from std.toml import toml_loads

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var text = decode_utf8_lossy(read_bytes(argv()[0])?)
    try:
        var v = toml_loads(text)
        var out = json_dumps(v)
        print("ok", out)
        var again = json_dumps(json_loads(out))
        if again != out:
            panic("toml's json round trip: " + out + " -> " + again)
    except ValueError as e:
        print("ValueError", e.message().split("\0")[0])
