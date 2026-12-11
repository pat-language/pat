"""Fuzz harness for std.parquet: the input file read by `read_parquet`
(compiled modes: the interpreter raises IoError for any file)."""

from std.args import argv
from std.parquet import read_parquet

def main():
    """Read the case named by the first argument."""
    try:
        var df = read_parquet(argv()[0])
        print(df)
    except IoError as e:
        print("IoError", e.message().split("\0")[0])
    except ValueError as e:
        print("ValueError", e.message().split("\0")[0])
