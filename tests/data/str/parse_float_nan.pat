"""The bits `float(s)`, `s.parse_float()` and `p.parse_float(i, j)` give
for each NaN and infinity spelling `float()` accepts, and a few numbers."""

def main():
    """Print each spelling's three readings, then whether they agree."""
    var texts = [
        "nan",
        "NaN",
        "-nan",
        "+nan",
        "-NAN",
        "inf",
        "-inf",
        "+Inf",
        "infinity",
        "-Infinity",
        "-1.5",
        "0",
        "-0",
    ]
    for s in texts:
        var a = float(s).to_bits()
        var b = s.parse_float().unwrap().to_bits()
        var c = 0
        unsafe:
            var p: ptr[uint8] = s.text_ptr()
            c = p.parse_float(0, len(s)).unwrap().to_bits()
        print(f"{s} {a:016x} {b:016x} {c:016x} {a == b and b == c}")
    var t = " -nan "
    print(f"{t.parse_float().unwrap().to_bits():016x}")
