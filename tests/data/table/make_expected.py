"""expected.txt: pandas' read_csv of each case of cases.txt, written as
tests/data/table/frames.pat prints read_df's frame (run with pandas 3.1:
python3 make_expected.py > expected.txt). A str column's missing cell is
'' (std.dataframe has no null); pandas' errors are `ValueError`, its
EmptyDataError a frame of no column (read_df's).

With --chunks, chunks_expected.txt: the column digests chunks.pat prints,
of the files it writes (late.csv, big_ints.tsv: run chunks.pat first, in
this directory). A bool column with a missing cell is pandas' object
column of True, False and NaN, read_df's str column of the fields
(chunks.pat writes them True and False)."""
import math, os, struct, sys
import pandas as pd

SEPS = {"comma": ",", "tab": "\t", "semicolon": ";", "pipe": "|", "space": " "}

def cell(kind, v):
    if kind == "float":
        return f"{struct.pack('>d', v).hex()}:{v!r}"
    if kind == "bool":
        return "true" if v else "false"
    if kind == "str":
        if v is None or (isinstance(v, float) and math.isnan(v)):
            return "''"
        return f"'{v}'"
    return str(v)

def case(line):
    f, sep, header, na, only = line.split(" ")
    kw = {"sep": SEPS[sep]}
    if header == "false":
        kw["header"] = None
    if na == "none":
        kw["na_values"] = []
        kw["keep_default_na"] = False
    elif na != "default":
        kw["na_values"] = na.split(",")
        kw["keep_default_na"] = False
    cols = None if only == "-" else only.split(",")
    out = [f"== {line}"]
    try:
        df = pd.read_csv(os.path.join(os.path.dirname(__file__) or ".", f), **kw)
    except pd.errors.EmptyDataError:
        out.append("0 rows 0 cols")
        return out
    except (pd.errors.ParserError, ValueError):
        out.append("ValueError")
        return out
    if cols is not None:
        df = df[cols]
    out.append(f"{df.shape[0]} rows {df.shape[1]} cols")
    for c in df.columns:
        s = df[c]
        dt = str(s.dtype)
        kind = "int" if dt.startswith("int") else "float" if dt.startswith("float") else "bool" if dt == "bool" else "str"
        out.append(f"'{c}' {kind}: " + " | ".join(cell(kind, v) for v in s.tolist()))
    return out

def fnv(b):
    h = 0xcbf29ce484222325
    for x in b:
        h = ((h ^ x) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return h

def digest(kind, s):
    h = 0
    for v in s.tolist():
        if kind == "float":
            x = struct.unpack(">Q", struct.pack(">d", v))[0]
        elif kind == "int":
            x = v & 0xFFFFFFFFFFFFFFFF
        elif kind == "bool":
            x = 1 if v else 0
        elif isinstance(v, bool):
            # a bool column with a missing cell: pandas' object column of
            # True, False and NaN, read_df's str column of the fields
            x = fnv(str(v).encode())
        else:
            x = fnv(b"" if (v is None or (isinstance(v, float) and math.isnan(v))) else v.encode())
        h = (h * 1000003 + x) & 0xFFFFFFFFFFFFFFFF
    return h

if sys.argv[1:] == ["--chunks"]:
    for f, sep in [("late.csv", ","), ("big_ints.tsv", "\t")]:
        df = pd.read_csv(f, sep=sep)
        print(f"{f}: {df.shape[0]} rows")
        for c in df.columns:
            dt = str(df[c].dtype)
            kind = "int" if dt.startswith("int") else "float" if dt.startswith("float") else "bool" if dt == "bool" else "str"
            print(f"{c} {kind} {digest(kind, df[c])}")
    sys.exit(0)

for line in open(os.path.join(os.path.dirname(__file__) or ".", "cases.txt")):
    line = line.rstrip("\n")
    if line and not line.startswith("#"):
        print("\n".join(case(line)))
