"""csv_reader against read_csv on awkward files (written in the current
directory)."""

from std.csv import csv_reader, read_csv
from std.fs import write_file


def main() throws IoError:
    """Compare the two on awkward files.

    throws IoError: the files cannot be written or read.
    """
    var texts = [
        "a,b,c\n1,2,3\n",
        "x\n\n\ny\n",
        "\"multi\nline\",2\n3,\"q \"\"x\"\" y\"\n",
        "a,b\r\n1,\"2\r\nz\"\r\n",
        "ab\"c,d\ne,f\n",
        "\"open,never\nclosed\n",
        "last,no newline",
        "",
    ]
    for i in range(len(texts)):
        var p = f"pat_csvr_{i}.csv"
        write_file(p, texts[i])?
        var want = read_csv(p, ',')?
        var got: list[list[str]] = []
        var lines: list[int] = []
        var r = csv_reader(p, ',')?
        for rec in r:
            got.append(rec)
            lines.append(r.line)
        print(i, got == want, len(got), lines)
    var t = csv_reader("missing.tsv", '\t')
    print(t.is_err())
