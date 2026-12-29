# names: read_parquet write_parquet
# calls: dataframe filename
"""Parquet I/O for std.dataframe, via the Arrow C Data Interface.

`read_parquet(path)` reads a parquet file into a DataFrame: the parquet
shim (runtime/parquet-shim — a staticlib over the arrow-rs `arrow` and
`parquet` crates, one portable library cargo resolves per platform) opens
the file as an ArrowArrayStream of record batches; built with pat, it is
linked by patc into programs that name these functions and loaded by `pat
run` (the same pattern as std.gpu). Arrow types map to pat column kinds: int64/int32 ->
int, float64/float32 -> float, utf8/binary -> str, bool -> bool; nulls
and any other type raise ValueError. `write_parquet(df, path)` writes a
frame (its columns at the view's rows, snappy-compressed, row groups of
1M rows; int64/float64/utf8/bool columns). Both run compiled and in `pat
run`; the interpreter raises IoError.
"""

extern "C":
    fn __c_pat_parquet_open(path: str, out: ptr[int], rows: ptr[int]) -> int
    fn __c_pat_parquet_last_error() -> str
    fn __c_pat_shim_parquet_write(path: str, descsp: int, ncols: int, row_group: int) -> int
    fn __c_pat_df_parquet_prep(namesw: int, kindsw: int, colsw: int) -> int
    fn __c_pat_df_parquet_free(colsp: int)
    fn __c_pat_arrow_stream_schema(stream: int) -> int
    fn __c_pat_arrow_schema_nchildren(sw: int) -> int
    fn __c_pat_arrow_schema_field(sw: int, i: int) -> int
    fn __c_pat_arrow_schema_release(sw: int)
    fn __c_pat_arrow_stream_next(stream: int) -> int
    fn __c_pat_arrow_batch_len(bw: int) -> int
    fn __c_pat_arrow_batch_import(bw: int, fmtsw: int, owsw: int, base: int, lo: int, hi: int) -> int
    fn __c_pat_arrow_batch_release(bw: int)
    fn __c_pat_arrow_stream_release(stream: int)
    fn __c_pat_df_list_new_nz(kind: int, n: int) -> int

def __parquet_kind(fmt: str) -> str throws ValueError:
    """An arrow format string's pat column kind.

    fmt: the Arrow C Data Interface format (e.g. "l", "g", "u", "b").
    returns: "int", "float", "str" or "bool".
    throws ValueError: the type has no pat column kind.
    """
    if fmt == "l" or fmt == "i" or fmt == "s" or fmt == "c":
        return "int"
    if fmt == "g" or fmt == "f":
        return "float"
    if fmt == "u" or fmt == "U" or fmt == "z" or fmt == "Z":
        return "str"
    if fmt == "b":
        return "bool"
    raise ValueError("parquet: no pat column kind for arrow type '" + fmt + "'")

def __parquet_kindc(kind: str) -> int:
    """A pat column kind as the runtime's storage-kind byte.

    kind: "int", "float", "str" or "bool".
    returns: 'i' (105), 'f' (102), 'b' (98) or 'o' (111).
    """
    if kind == "float":
        return 102
    if kind == "str":
        return 98
    if kind == "bool":
        return 111
    return 105

def __pq_irange(bw: int, fmts: list[str], ows: list[int], base: int, lo: int, hi: int) -> int:
    """Import the batch's rows [lo, hi) of every column (C kernel).

    bw: the record batch's word.
    fmts: the per-column arrow format strings.
    ows: the per-column output list words.
    base: the batch's first row in the outputs.
    lo: the first row of this range.
    hi: one past the last row.
    returns: 0 ok, -1 nulls, -2 unsupported layout, -3 string offsets
        outside the data, -4 rows or columns that do not match.
    """
    unsafe:
        return __c_pat_arrow_batch_import(bw, __addr(fmts), __addr(ows), base, lo, hi)

def read_parquet(path: str) -> DataFrame throws IoError, ValueError:
    """Read a parquet file into a DataFrame.

    path: the file's path.
    returns: the frame: one column per parquet column, in file order.
    throws IoError: the file cannot be opened or read.
    throws ValueError: a column's type has no pat kind, or has nulls.
    """
    if not __native():
        raise IoError("read_parquet needs a compiled program (patc links the parquet shim)")
    if __name_holds_nul(path):
        raise __nul_error("read_parquet", path)
    var stream = 0
    var rows = 0
    unsafe:
        var sp: ptr[int] = alloc(1)
        var rp: ptr[int] = alloc(1)
        if __c_pat_parquet_open(path, sp, rp) != 0:
            raise IoError(__c_pat_parquet_last_error())
        stream = sp[0]
        rows = rp[0]
    var sw = 0
    unsafe:
        sw = __c_pat_arrow_stream_schema(stream)
    if sw == 0:
        unsafe:
            __c_pat_arrow_stream_release(stream)
        raise IoError("parquet: cannot read the schema of " + path)
    var ncols = 0
    unsafe:
        ncols = __c_pat_arrow_schema_nchildren(sw)
    var names: list[str] = []
    var fmts: list[str] = []
    var kinds: list[str] = []
    var ows: list[int] = []
    for i in range(ncols):
        var f: list[str] = []
        unsafe:
            var fw = __c_pat_arrow_schema_field(sw, i)
            f = __from_addr(fw)
        var kind = __parquet_kind(f[0])
        var ow = 0
        unsafe:
            ow = __c_pat_df_list_new_nz(__parquet_kindc(kind), rows)
        names.append(f[1])
        fmts.append(f[0])
        kinds.append(kind)
        ows.append(ow)
    var base = 0
    while true:
        var bw = 0
        unsafe:
            bw = __c_pat_arrow_stream_next(stream)
        if bw == 0:
            break
        var blen = 0
        unsafe:
            blen = __c_pat_arrow_batch_len(bw)
        # every batch fits the rows the metadata declares (the lists are
        # sized from it) before a row of it is imported
        if blen < 0 or base + blen > rows:
            unsafe:
                __c_pat_arrow_batch_release(bw)
                __c_pat_arrow_schema_release(sw)
                __c_pat_arrow_stream_release(stream)
            raise IoError(
                "parquet: row count mismatch in " + path + ": the data holds more than the " + str(rows) + " rows its metadata declares",
            )
        # big batches import chunked over the task pool
        var rc = 0
        var chunks = __chunk_ranges(blen, __nchunks(blen))
        if blen >= 32768 and chunks.len() > 1:
            var res: list[int] = par_map(
                chunks,
                lambda c: __pq_irange(bw, fmts, ows, base, c[0], c[1]),
            )
            for r in res:
                if r != 0 and rc == 0:
                    rc = r
        else:
            rc = __pq_irange(bw, fmts, ows, base, 0, blen)
        if rc != 0:
            unsafe:
                __c_pat_arrow_batch_release(bw)
            if rc == -3 or rc == -4:
                unsafe:
                    __c_pat_arrow_schema_release(sw)
                    __c_pat_arrow_stream_release(stream)
                if rc == -3:
                    raise IoError(
                        "parquet: a string column's offsets fall outside its data in " + path,
                    )
                raise IoError(
                    "parquet: a record batch's columns do not match the schema's rows or columns in " + path,
                )
            if rc == -1:
                raise ValueError("parquet: nulls are not supported yet")
            raise ValueError("parquet: unsupported column layout")
        base += blen
        unsafe:
            __c_pat_arrow_batch_release(bw)
    unsafe:
        __c_pat_arrow_schema_release(sw)
        __c_pat_arrow_stream_release(stream)
    if base != rows:
        raise IoError(
            "parquet: row count mismatch in " + path + ": read " + str(base) + ", metadata says " + str(rows),
        )
    var cols: list[Column] = []
    for i in range(ncols):
        match kinds[i]:
            case "int":
                var xs: list[int] = []
                unsafe:
                    xs = __from_addr(ows[i])
                cols.append(Column("int", xs, [], [], []))
            case "float":
                var xs: list[float] = []
                unsafe:
                    xs = __from_addr(ows[i])
                cols.append(Column("float", [], xs, [], []))
            case "str":
                var xs: list[str] = []
                unsafe:
                    xs = __from_addr(ows[i])
                cols.append(Column("str", [], [], xs, []))
            case _:
                var xs: list[bool] = []
                unsafe:
                    xs = __from_addr(ows[i])
                cols.append(Column("bool", [], [], [], xs))
    var fr_ = DataFrame(names, cols, rows)
    __df_attach(fr_)
    return fr_

def write_parquet(df: DataFrame, path: str) throws IoError:
    """Write the frame to a parquet file (compiled programs and `pat run`).

    df: the frame; its columns are written in order at the view's rows
        (a pending sort or selection is applied first). pat columns have
        no nulls, so none are written.
    path: the file's path (created or truncated).
    throws IoError: this is the interpreter (no shim linked), the frame
        has no columns, or the file cannot be written.
    """
    if not __native():
        raise IoError("write_parquet needs a compiled program (patc links the parquet shim)")
    if __name_holds_nul(path):
        raise __nul_error("write_parquet", path)
    if df.names.len() == 0:
        raise IoError("write_parquet: the frame has no columns")
    __df_must(__df_fault(df))
    var names: list[str] = []
    var kinds: list[int] = []
    var cols: list[int] = []
    var vcols: list[Column] = []  # keeps the gathered view columns alive
    for i in range(df.names.len()):
        var c = __vcol(df, i)
        names.append(df.names[i].clone())
        kinds.append(__parquet_kindc(c.kind))
        var cw = 0
        unsafe:
            cw = dfc_col_box(c)
        vcols.append(c)  # moves c; keeps the gathered column alive
        cols.append(cw)
    var rc = 0
    var msg = ""
    unsafe:
        var descsp = __c_pat_df_parquet_prep(dfc_box(names), dfc_box(kinds), dfc_box(cols))
        rc = __c_pat_shim_parquet_write(path, descsp, names.len(), 1048576)
        if rc != 0:
            msg = __c_pat_parquet_last_error()
        __c_pat_df_parquet_free(descsp)
    if rc != 0:
        raise IoError(msg)
