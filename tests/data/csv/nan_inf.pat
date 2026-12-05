"""read_df on NaN and infinity spellings. With na_values=[] n.csv's column
x is a float column whose values have float(s)'s bits, and a column
holding NA, an empty field or a word that only starts as one of them is
a str column. With pandas' NA words (the default), nan, -nan and NaN are
missing (the NaN 0x7ff8000000000000) and the columns of NA and of an
empty field are float columns."""

from std.dataframe import read_df
from std.fs import read_file

def show(na: list[str]) throws IoError, ValueError:
    """Print each column's kind, then each x field's text, bits and whether they are float(s)'s.

    na: the NA words.
    throws IoError: the file cannot be read.
    throws ValueError: the file does not parse.
    """
    var df = read_df("n.csv", na_values = na)
    for name in df.names:
        print(name, df.column(name).unwrap().kind)
    var xs = df.column("x").unwrap().floats()
    var lines = read_file("n.csv")?.split("\n")
    for i in range(len(xs)):
        var s = lines[i + 1].split(",")[0]
        var b = xs[i].to_bits()
        print(s, f"{b:016x}", b == float(s).to_bits())

def main() throws IoError, ValueError:
    """Without NA words, then with pandas'.

    throws IoError: the file cannot be read.
    throws ValueError: the file does not parse.
    """
    show([])
    show(
        [
            "",
            "#N/A",
            "#N/A N/A",
            "#NA",
            "-1.#IND",
            "-1.#QNAN",
            "-NaN",
            "-nan",
            "1.#IND",
            "1.#QNAN",
            "<NA>",
            "N/A",
            "NA",
            "NULL",
            "NaN",
            "None",
            "n/a",
            "nan",
            "null",
        ],
    )
