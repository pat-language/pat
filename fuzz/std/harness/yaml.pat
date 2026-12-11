"""Fuzz harness for std.yaml: the input's text read with both schemas;
each document is written with `yaml_dumps` and must read back as the
same value."""

from std.args import argv
from std.crypto import decode_utf8_lossy
from std.json import json_dumps
from std.yaml import yaml_dumps, yaml_loads, yaml_loads_all

def read(text: str, pyyaml: bool):
    """Read every document of a text, print each and check its round trip.

    text: the YAML text.
    pyyaml: read with PyYAML's schema.
    """
    try:
        for v in yaml_loads_all(text, pyyaml):
            var out = json_dumps(v)
            print("ok", pyyaml, out)
            var back = json_dumps(yaml_loads(yaml_dumps(v), pyyaml))
            if back != out:
                panic("yaml round trip: " + out + " -> " + back)
    except ValueError as e:
        print("ValueError", pyyaml, e.message().split("\0")[0])

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var text = decode_utf8_lossy(read_bytes(argv()[0])?)
    read(text, false)
    read(text, true)
