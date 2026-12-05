"""std.table: line readers over byte ranges against one pass and against
`split`, a LineIndex read again, scan_floats and scan_values, on files
with a byte-order mark, CRLF and LF ends, empty lines, a line of `\r`,
empty and trailing fields, NA, and a last line without its newline,
cut into 1 to 1,000 ranges."""

from std.table import byte_ranges, byte_reader, index_lines, line_reader, scan_floats, scan_values

def lines_of(path: str, start: int, k: int) -> list[str] throws IoError:
    """The lines from `start` on read by k readers over meeting ranges, each as `offset:text`.

    path: the file.
    start: the first line's offset.
    k: the ranges.
    returns: the lines.
    throws IoError: the file cannot be read.
    """
    var out: list[str] = []
    for r in byte_ranges(start, file_size(path)?, k):
        var rd = line_reader(path, r[0], r[1])
        while rd.next_line():
            out.append(f"{rd.start()}:{rd.text()}")
        rd.close()
    return out

def expected(text: str, start: int) -> list[str]:
    """The lines of a text from `start` on by `split`: `offset:text`, the `\\r`s before each `\\n` left out.

    text: the file's text.
    start: the first line's offset.
    returns: the lines.
    """
    var out: list[str] = []
    var at = start
    var n = text.byte_len()
    while at < n:
        var nl = text.find_from("\n", at)
        var stop = n if nl < 0 else nl
        var e = stop
        while e > at and text.byte(e - 1) == uint8(13):
            e -= 1
        out.append(f"{at}:{text.byte_slice(at, e)}")
        at = stop + 1
    return out

def check(name: str, text: str) throws IoError:
    """One file: every range count against `split`, from 0 and past the first line; the index; the fields.

    name: the file to write.
    text: its text.
    throws IoError: the file cannot be written or read.
    """
    write_file(name, text)?
    var first = text.find("\n") + 1
    for start in [0, first]:
        var want = expected(text, start)
        var same = true
        for k in [1, 2, 3, 7, 64, 1000]:
            if lines_of(name, start, k) != want:
                same = false
                print(f"{name} start {start} k {k}: {lines_of(name, start, k)} != {want}")
        var ix = index_lines(name, start, 7)
        var one = index_lines(name, start, 1)
        var js: list[int] = []
        for j in range(ix.count()):
            js.append(ix.count() - 1 - j)
        var again = ix.lines(js)
        var ok = ix.off == one.off and ix.len == one.len and ix.count() == len(want)
        for j in range(ix.count()):
            ok = ok and f"{ix.off[j]}:{again[ix.count() - 1 - j]}" == want[j]
        print(f"{name} from {start}: {len(want)} lines, ranges {same}, index {ok}")

def fields(text: str) throws IoError:
    """scan_floats and scan_values over each line of a tab-separated text.

    text: the text.
    throws IoError: the file cannot be written or read.
    """
    write_file("f.tsv", text)?
    var rd = line_reader("f.tsv")
    unsafe:
        var out: ptr[float] = alloc(16)
        var idx: ptr[int] = alloc(16)
        var vals: ptr[float] = alloc(16)
        while rd.next_line():
            var n = scan_floats(rd.buf, rd.a, rd.e, uint8(9), out, 6, -1.0)
            var dense: list[str] = []
            for i in range(min(n, 6)):
                dense.append(str(out[i]))
            var m = scan_values(rd.buf, rd.a, rd.e, uint8(9), idx, vals, 3)
            var sparse: list[str] = []
            for i in range(min(m, 3)):
                sparse.append(f"{idx[i]}={vals[i]}")
            print(f"{n} [{', '.join(dense)}] {m} [{', '.join(sparse)}]")
        out.free()
        idx.free()
        vals.free()
    rd.close()

def main() throws IoError:
    """The files of a table reader's tests, and a longer one.

    throws IoError: a file cannot be written or read.
    """
    check(
        "x.tsv",
        "﻿gene\ts1\ts2\ts3\ts4\r\nf1\t1.5\t\t0\t2\r\nf2\tNA\t3e-2\t-0.0\t\t\nf3\nf4\t1\t1\t1\t1\t9\r\nf5\t0.25\t\t\t",
    )
    var z = "id\ts1\ts2\r\nf1\t1\t2\n\n\r\nf3\t\t4e0\t5\nf4\tNA\t0\t0.5\nf5\t3\t\nf6\t1"
    check("z.tsv", z + "".join(["\t2"] * 50000))
    check("e.tsv", "")
    check("n.tsv", "\n\n\n")
    check("r.tsv", "a\r\r\nb\r")
    var parts: list[str] = []
    for i in range(3000):
        parts.append(f"row{i}\t{i}\t{i * 0.5}\t\t\t\t\t\t\t\t\t{i % 7}")
    check("w.tsv", "h\n" + "\n".join(parts) + "\n")
    fields("a\t1\t\t\t\t\t\t\t\t\t2.5\tNA\t-0\t0\t1e400\n\t\n\nx\n1 \t+inf\t-nan\t.5\t5.\t0x1")
