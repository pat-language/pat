"""Delimited tables read as pandas reads them, and a wide table's lines
read in byte ranges: std.dataframe's read_df and read_table (a header,
quoted fields, pandas' NA words, typed columns), std.table's line
readers, line index and field scans."""

from std.dataframe import read_df, read_table
from std.table import byte_ranges, index_lines, line_reader, scan_floats, scan_values

def write_tables() throws IoError:
    """Write the two tables this example reads.

    throws IoError: a file cannot be written.
    """
    write_file(
        "table_demo.csv",
        "﻿sample,group,age,score,smoker,note\r\n" + "s1,a,34,1.5,true,\"likes \"\"tea\"\", not coffee\"\r\n" + "s2,b,NA,2.25,False,\r\n" + "s3,a,51,,TRUE,\"two\nlines\"\r\n" + "s4,b,47,-0.5,false,n/a\r\n",
    )?
    var head = ["gene"]
    for i in range(8):
        head.append(f"x{i}")
    var rows = ["\t".join(head)]
    for g in range(40):
        var cells = [f"g{g}"]
        for i in range(8):
            cells.append("" if (g + i) % 3 == 0 else str(float(g * i) / 4.0))
        rows.append("\t".join(cells))
    write_file("table_demo.tsv", "\n".join(rows) + "\n")?

def frames() throws IoError, ValueError:
    """read_df and read_table: each column's type and cells.

    throws IoError: a file cannot be read.
    throws ValueError: a file does not parse.
    """
    var df = read_df("table_demo.csv")
    var cols = df.columns()
    for i in range(len(df.names)):
        var c = cols[i]
        var cells: list[str] = []
        for r in range(c.len()):
            cells.append(repr_cell(c, r))
        print(f"{df.names[i]} ({c.kind}): {', '.join(cells)}")
    var wide = read_table("table_demo.tsv", only = ["gene", "x3"])
    print(f"read_table: {wide.height} rows, {wide.schema()}")
    var x3 = wide.column("x3").unwrap().floats()
    var n = 0
    for v in x3:
        if v != v:
            n += 1
    print(f"x3: {n} missing, the first {x3[1]}, the last {x3[len(x3) - 1]}")

def repr_cell(c: Column, r: int) -> str:
    """A cell, a str one between quotes (its line break shown as \\n).

    c: the column.
    r: the row.
    returns: the text.
    """
    if c.kind == "str":
        return "'" + c.strs[r].replace("\n", "\\n") + "'"
    return c.cell(r)

def lines() throws IoError:
    """std.table on the wide table: its lines in 3 ranges, an index, the fields of two lines read again.

    throws IoError: the file cannot be read.
    """
    var size = file_size("table_demo.tsv")?
    var first = line_reader("table_demo.tsv", 0, 1)
    first.next_line()
    var data = first.after()
    first.close()
    var counts: list[int] = []
    for r in byte_ranges(data, size, 3):
        var rd = line_reader("table_demo.tsv", r[0], r[1])
        var n = 0
        while rd.next_line():
            n += 1
        rd.close()
        counts.append(n)
    print(f"lines per range: {counts}")
    var ix = index_lines("table_demo.tsv", data, 4)
    print(f"index: {ix.count()} lines, line 7 at offset {ix.off[7]}, {ix.len[7]} bytes")
    var again = ix.lines([7, 2])
    print(f"read again: {again[0].split("\t")[0]}, {again[1].split("\t")[0]}")
    var rd = line_reader("table_demo.tsv", ix.off[7], ix.off[7] + 1)
    rd.next_line()
    unsafe:
        var out: ptr[float] = alloc(9)
        var idx: ptr[int] = alloc(9)
        var vals: ptr[float] = alloc(9)
        var n = scan_floats(rd.buf, rd.a, rd.e, uint8(9), out, 9, -1.0)
        var dense: list[float] = []
        for i in range(n):
            dense.append(out[i])
        var m = scan_values(rd.buf, rd.a, rd.e, uint8(9), idx, vals, 9)
        var sparse: list[str] = []
        for i in range(m):
            sparse.append(f"{idx[i]}:{vals[i]}")
        print(f"g7 dense: {dense}")
        print(f"g7 values: {sparse}")
        out.free()
        idx.free()
        vals.free()
    rd.close()

def main() throws IoError, ValueError:
    """Write the tables, read them both ways, remove them.

    throws IoError: a file cannot be written or read.
    throws ValueError: a file does not parse.
    """
    write_tables()
    frames()
    lines()
    remove("table_demo.csv")?
    remove("table_demo.tsv")?
