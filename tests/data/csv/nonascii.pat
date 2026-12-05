"""read_df on text beyond ASCII (written in the current directory): its
cells are read_csv's fields, whatever the file's size and chunk count."""

from std.csv import read_csv
from std.dataframe import read_df
from std.fs import write_file

def text(rows: int, quoted: bool) -> str:
    """A two-column CSV whose b fields hold 2-, 3- and 4-byte characters.

    rows: the record count.
    quoted: whether b is quoted, with a line break inside.
    returns: the text.
    """
    var words = ["IOScope 4 négatif", "probabilité", "日本語", "😀 ok", "plain"]
    var out = "a,b\n"
    for i in range(rows):
        var w = words[i % len(words)]
        if quoted:
            out += f"{i},\"{w}\n{i}\"\n"
        else:
            out += f"{i},{w}\n"
    return out

def main() throws IoError, ValueError:
    """Compare read_df's cells with read_csv's fields.

    throws IoError: the files cannot be written or read.
    throws ValueError: a file does not parse.
    """
    var n = 0
    for rows in [1, 3, 40, 1000, 20000]:
        for quoted in [false, true]:
            var p = f"pat_nonascii_{n}.csv"
            n += 1
            write_file(p, text(rows, quoted))?
            var want = read_csv(p, ',')?
            for only in [[], ["b"]]:
                var df = read_df(p, only)
                var b = df.column("b").unwrap()
                var same = b.len() == len(want) - 1
                if same:
                    for i in range(b.len()):
                        if b.cell(i) != want[i + 1][1]:
                            same = false
                print(rows, quoted, len(only), b.len(), same)
