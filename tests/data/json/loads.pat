"""json_loads on each line of a cases file (`\n` in a line stands for
a newline): the value json_dumps writes, or the error's message."""

from std.json import json_loads, json_dumps

def main():
    """Read the cases file given, print one line per case."""
    var text = read_file(argv()[0]).unwrap()
    for line in text.split("\n"):
        var t = line.replace("\\n", "\n")
        try:
            print(json_dumps(json_loads(t)))
        except ValueError as e:
            print(f"error {e}")
