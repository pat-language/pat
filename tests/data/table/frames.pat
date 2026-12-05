"""read_df on each case of tests/data/table/cases.txt, its frame printed
as make_expected.py prints pandas' (expected.txt): the rows and columns,
then each column's name, type and cells (a float's bits and its text, a
str between quotes). An error read_df raises prints `ValueError`. Run
from tests/data/table (the files are found where cases.txt names them)."""

from std.dataframe import default_na_values, read_df

def sep_of(name: str) -> str:
    """A separator from its name in cases.txt.

    name: comma, tab, semicolon, pipe or space.
    returns: the separator.
    """
    return match name:
        case "comma": ","
        case "tab": "\t"
        case "semicolon": ";"
        case "pipe": "|"
        case _: " "

def cell(kind: str, c: Column, r: int) -> str:
    """A cell as expected.txt writes it.

    kind: the column's type.
    c: the column.
    r: the row.
    returns: the text.
    """
    if kind == "float":
        return f"{c.flts[r].to_bits():016x}:{c.flts[r]}"
    if kind == "str":
        return "'" + c.strs[r] + "'"
    return c.cell(r)

def run_case(line: str) throws IoError:
    """Read one case and print its frame.

    line: the case's line of cases.txt.
    throws IoError: a file cannot be read.
    """
    var f = line.split(" ")
    var na = default_na_values()
    if f[3] == "none":
        na = []
    elif f[3] != "default":
        na = f[3].split(",")
    var only: list[str] = []
    if f[4] != "-":
        only = f[4].split(",")
    print("== " + line)
    try:
        var df = read_df(
            f[0],
            only = only,
            sep = sep_of(f[1]),
            na_values = na,
            header = f[2] == "true",
        )
        print(f"{df.height} rows {len(df.names)} cols")
        for i in range(len(df.names)):
            var c = df.cols[i]
            var cells: list[str] = []
            for r in range(c.len()):
                cells.append(cell(c.kind, c, r))
            print(f"'{df.names[i]}' {c.kind}: " + " | ".join(cells))
    except ValueError:
        print("ValueError")

def main() throws IoError:
    """Every case of cases.txt.

    throws IoError: a file cannot be read.
    """
    for line in read_file("cases.txt")?.split("\n"):
        if line != "" and not line.starts_with("#"):
            run_case(line)
