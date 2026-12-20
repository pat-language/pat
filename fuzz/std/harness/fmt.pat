"""Fuzz harness for the format-spec parser and formatter (`format(x,
spec)`): the input's first line is the spec, the second the value's
type (int, float, str, bool, uint8, int32, uint64, float32, float16),
the third its text. A spec that does not apply is the `ValueError`
panic the API promises: the driver compares it between the modes like
any output."""

from std.args import argv
from std.crypto import decode_utf8_lossy

def show(s: str):
    """Print a formatted text, up to a NUL character (`c` of 0): a
    compiled program's str ends there.

    s: the text.
    """
    print(s.split("\0")[0])

def large(spec: str) -> bool:
    """Whether a spec has a width or a precision over 100,000 that
    formats (2^31 - 1 at most): text of that size costs memory and time,
    with nothing new to find. A larger one, the error, is kept.

    spec: the spec.
    returns: true when the case is skipped.
    """
    var run = ""
    for c in spec + " ":
        if c.isdigit():
            run += str(c)
            continue
        if len(run) > 5 and len(run) < 11:
            var v = run.parse_int().unwrap_or(0)
            if v > 100000 and v <= 2147483647:
                return true
        run = ""
    return false

def main() throws IoError:
    """Format the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    # a compiled program's str ends at a NUL byte: the text before it
    var lines = decode_utf8_lossy(read_bytes(argv()[0])?).split("\0")[0].split("\n")
    while len(lines) < 3:
        lines.append("")
    var spec = lines[0]
    if large(spec):
        print("skipped: a width or a precision over 100,000")
        return
    var kind = lines[1].trim()
    var text = lines[2]
    var i = text.trim().parse_int().unwrap_or(0)
    if spec.ends_with("c") and i % 256 == 0:
        # `c` of 0 is a NUL, which a compiled program's str cannot hold
        # (as an int of each type: 0, 256, 2^31 are 0 for some)
        i += 1
    var f = text.trim().parse_float().unwrap_or(0.0)
    if kind == "float":
        show(format(f, spec))
    elif kind == "str":
        show(format(text, spec))
    elif kind == "bool":
        show(format(i != 0, spec))
    elif kind == "uint8":
        show(format(uint8(i % 256), spec))
    elif kind == "int32":
        show(format(int32(i % 2147483648), spec))
    elif kind == "uint64":
        show(format(uint64(i), spec))
    elif kind == "float32":
        show(format(float32(f), spec))
    elif kind == "float16":
        show(format(float16(f), spec))
    else:
        show(format(i, spec))
