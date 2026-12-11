"""Fuzz harness for std.gzip: the input file read by `gz_open` line by
line, then whole, then line by line in place."""

from std.args import argv

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be opened.
    """
    var path = argv()[0]
    var g = gz_open(path, "r")?
    var n = 0
    for line in g:
        print(n, len(line), line.byte_len(), line)
        n += 1
    match gz_open(path, "r")?.read():
        case Ok(t):
            print("read", len(t), t.byte_len())
        case Err(e):
            print("read IoError", e.message().split("\0")[0])
    var h = gz_open(path, "r")?
    while true:
        var k = h.skip_line()
        if k < 0:
            break
        var t = h.line_text()
        if t.byte_len() < k:
            panic(f"line_text shorter than skip_line's {k}")
        print("skip", k, len(t))
