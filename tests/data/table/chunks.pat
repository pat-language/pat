"""read_df over files of several chunks (the compiled modes cut a file of
more than 64 KB into chunks read by tasks): each column's type and a
digest of its cells, against pandas' (chunks_expected.txt, written by
make_expected.py --chunks from the files this program writes). A
column's type is decided late in the file (a float, an NA, a word after
20,000 ints), a quoted field holds a line break every 997 records, odd
records end in CRLF, ints above 2^53 become floats."""

from std.dataframe import read_df

def fnv(s: str) -> uint64:
    """FNV-1a 64 of a string's bytes.

    s: the string.
    returns: the hash.
    """
    var h = uint64(0xcbf29ce484222325)
    for i in range(s.byte_len()):
        h = (h ^ uint64(s.byte(i))).wrapping_mul(uint64(0x100000001b3))
    return h

def digest(c: Column) -> uint64:
    """A column's cells folded: h * 1000003 + the cell (a float's bits, an int, a bool, a str's FNV-1a).

    c: the column.
    returns: the digest.
    """
    var h = uint64(0)
    for r in range(c.len()):
        var x = uint64(0)
        if c.kind == "float":
            x = c.flts[r].to_bits()
        elif c.kind == "int":
            # two's complement
            var v = c.ints[r]
            if v < 0:
                x = uint64(v + 9223372036854775807 + 1).wrapping_add(uint64(9223372036854775808))
            else:
                x = uint64(v)
        elif c.kind == "bool":
            x = uint64(1) if c.bools[r] else uint64(0)
        else:
            x = fnv(c.strs[r])
        h = h.wrapping_mul(uint64(1000003)).wrapping_add(x)
    return h

def late(path: str) throws IoError:
    """Write the file whose columns are decided late.

    path: the file.
    throws IoError: it cannot be written.
    """
    var lines = ["a,b,c,d,e,f,g,h"]
    for i in range(20000):
        var a = "2.5" if i == 15000 else str(i)
        var b = "NA" if i == 19990 else str(i * 7 - 50000)
        var c = "x" if i == 18000 else f"{i}.{i % 1000}e-3"
        var d = "" if i == 17000 else ("True" if i % 3 == 0 else "False")
        var f = str(i) if i >= 19000 else ""
        var h = f"\"line {i}\nnext, \"\"q\"\"\"" if i % 997 == 0 else f"w{i % 13}"
        var end = "\r" if i % 2 == 1 else ""
        lines.append(f"{a},{b},{c},{d},id{i},{f}, {i % 100} ,{h}{end}")
    write_file(path, "\n".join(lines) + "\n")?

def big_ints(path: str) throws IoError:
    """Write the tab-separated file whose ints above 2^53 become floats.

    path: the file.
    throws IoError: it cannot be written.
    """
    var lines = ["k\tv\tw"]
    for i in range(20000):
        var v = "0.5" if i == 19000 else str(9007199254740993 + i * 1234567)
        lines.append(f"{i}\t{v}\t{-9223372036854775807 + i}")
    write_file(path, "\n".join(lines))?

def main() throws IoError, ValueError:
    """Write both files, read them and print each column's digest.

    throws IoError: a file cannot be written or read.
    throws ValueError: read_df refuses a file.
    """
    late("late.csv")
    big_ints("big_ints.tsv")
    for f in [("late.csv", ","), ("big_ints.tsv", "\t")]:
        var df = read_df(f[0], sep = f[1])
        print(f"{f[0]}: {df.height} rows")
        for i in range(len(df.names)):
            print(f"{df.names[i]} {df.cols[i].kind} {digest(df.cols[i])}")
