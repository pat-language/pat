"""float_fields.pat — floats read from byte ranges.

`p.parse_float(i, j)` on a `ptr[uint8]` reads the float the bytes i to j
spell, the whole range, with no string made: a table's field. It gives
the value `float(s)` gives, correctly rounded, and None for a field that
is not a float literal (blanks, `NA`, the empty field). read_df's float
columns read their fields the same way.
"""

from std.dataframe import read_df
from std.fs import remove, write_file

def field(s: str) -> Option[float]:
    """The float a whole text spells, read through its bytes.

    s: the text.
    returns: the float, or None.
    """
    unsafe:
        return s.text_ptr().parse_float(0, s.byte_len())

def show(s: str) -> str:
    """A text and what it reads as.

    s: the text.
    returns: both, as text.
    """
    match field(s):
        case Some(x):
            return f"[{s}] {x} {x.to_bits():016x}"
        case None:
            return f"[{s}] None"

def fields(line: str) -> list[Option[float]]:
    """The comma-separated fields of a line, each read in place.

    line: the text.
    returns: each field's float, or None.
    """
    var out: list[Option[float]] = []
    var start = 0
    var n = line.byte_len()
    unsafe:
        var p = line.text_ptr()
        for i in range(n + 1):
            if i == n or p[i] == uint8(44):
                out.append(p.parse_float(start, i))
                start = i + 1
    return out

def digits(state: uint64, k: int) -> str:
    """k decimal digits from a generator's state.

    state: the state.
    k: how many digits.
    returns: the digits.
    """
    var s = ""
    var x = state
    for i in range(k):
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
        s = s + str(int(x >> 60) % 10)
    return s

def mismatches() -> tuple[int, int]:
    """Random texts read in place and by float(s): the shortest repr of
    random doubles (any bits), and decimal texts of 1 to 40 digits with
    a point and an exponent from -350 to 350 (beyond the fast path's
    reach: 19 digits, 2^53, 10^22; halfway cases among them).

    returns: how many differ, of each kind.
    """
    var bad_repr = 0
    var bad_dec = 0
    var x: uint64 = 0x243f6a8885a308d3
    for i in range(3000):
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
        var f = float_from_bits(x)
        if not isnan(f) and not isinf(f):
            var s = str(f)
            if field(s).unwrap().to_bits() != f.to_bits():
                bad_repr += 1
        var k = int(x >> 59) % 40 + 1
        var d = digits(x, k)
        var p = int(x >> 50) % (k + 1)
        var e = int(x >> 20) % 701 - 350
        var t = d.byte_slice(0, p) + "." + d.byte_slice(p, k) + "e" + str(e)
        if field(t).unwrap().to_bits() != float(t).to_bits():
            bad_dec += 1
    return (bad_repr, bad_dec)

HARD = [
    "3.14159265358979323846",
    "81435393652414055e-12",
    "0.12345678901234567891",
    "123456789.123456789123",
    "9007199254740993e-5",
    "18446744073709551615.0",
    "9999999999999999999e27",
    "1e-27",
    "2.4703282292062328e-324",
    "-0.1000000000000000055511151231257827",
]

def csv_mismatches() -> int throws IoError, ValueError:
    """Hard fields written to a CSV and read back by read_df, against
    float(s).

    returns: how many differ.
    throws IoError: the file cannot be written or read.
    throws ValueError: the file does not parse.
    """
    write_file("float_fields.csv", "x\n" + "\n".join(HARD) + "\n")?
    var xs = read_df("float_fields.csv").column("x").unwrap().floats()
    remove("float_fields.csv")?
    var bad = 0
    for i in range(len(HARD)):
        if xs[i].to_bits() != float(HARD[i]).to_bits():
            bad += 1
    print(xs[0], xs[1], xs[2], xs[3], xs[4])
    return bad

def main() throws IoError, ValueError:
    """Run.

    throws IoError: the CSV cannot be written or read.
    throws ValueError: the CSV does not parse.
    """
    for s in [
        "1.5",
        "-0",
        "+3e-2",
        ".5",
        "1.",
        "0.1",
        "1e22",
        "1e23",
        "9007199254740993",
        "123456789012345678901234567890",
    ]:
        print(show(s))
    for s in [
        "1e308",
        "1.7976931348623158e308",
        "1e309",
        "4.9e-324",
        "2.4703282292062327e-324",
        "2.4703282292062328e-324",
        "1e-400",
    ]:
        print(show(s))
    for s in [
        "inf",
        "-Infinity",
        "INF",
        "nan",
        "-NaN",
        "0.00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001",
    ]:
        print(show(s))
    # not a float literal
    for s in [
        "",
        " 1",
        "1 ",
        "NA",
        "1e",
        "e5",
        ".",
        "+",
        "-",
        "1.5.2",
        "1_000",
        "0x10",
        "inf ",
        "nan(1)",
        "1e+",
        "--1",
        "infinit",
    ]:
        print(show(s))
    print(fields("a,1.5,NA,,-2e3, 4,7"))
    var line = "x12.5e1y"
    unsafe:
        var t = line.text_ptr()
        print(
            t.parse_float(1, 7),
            t.parse_float(1, 3),
            t.parse_float(0, 7),
            t.parse_float(3, 3),
            t.parse_float(5, 2),
        )
    print(mismatches())
    print(csv_mismatches())
