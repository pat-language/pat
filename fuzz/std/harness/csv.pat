"""Fuzz harness for std.csv: the input file read whole by `read_csv`
and streamed by `csv_reader`, which must agree when both read it; each
record is joined and split again, and must come back the same."""

from std.args import argv
from std.csv import csv_join, csv_reader, csv_split, read_csv

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be opened.
    """
    var path = argv()[0]
    for sep in [',', '\t']:
        var streamed: list[list[str]] = []
        for rec in csv_reader(path, sep)?:
            streamed.append(rec)
        print("csv_reader", len(streamed))
        for rec in streamed:
            print(len(rec), rec)
            var back = csv_split(csv_join(rec, sep), sep)
            if back != rec:
                panic(f"csv join/split round trip: {rec} -> {back}")
        # read_csv refuses text that is not UTF-8, which csv_reader
        # replaces
        match read_csv(path, sep):
            case Ok(whole):
                if whole != streamed:
                    panic(f"csv_reader and read_csv differ")
            case Err(e):
                print("read_csv IoError", e.message().split("\0")[0])
