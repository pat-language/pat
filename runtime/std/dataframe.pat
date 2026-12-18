# names: DataFrame Column DfExpr column lit_i lit_f lit_s lit_b read_df read_table write_df default_na_values
# calls: csv stats
"""std.dataframe: columnar data frames (phase 1: eager, CSV, in memory).

A `DataFrame` is named columns of equal length (R's data.frame shape,
Arrow's columnar layout): each `Column` is a kind tag ("int", "float",
"str" or "bool") plus the cells in the matching list. There are no nulls:
read_df reads a delimited file as pandas' read_csv does, a missing field
(pandas' NA words) being NaN in a float column and "" in a str column.

Expressions are `DfExpr` trees: `column("name")` plus the arithmetic
operators (`column("amount") * column("qty")`; a literal is `lit_i(2)` /
`lit_f` / `lit_s` / `lit_b`), comparisons as methods
(`column("amount").gt(lit_i(500))`), aggregations as methods (`.sum()`,
`.mean()`, `.count()`, `.min()`, `.max()`) named with `.alias("...")`.
The verbs are dplyr's: `filter`, `select`, `with_column`,
`agg(keys, exprs)` (group_by + summarise in one), `sort`, `head`, `join`, `drop_columns`.

    from std.dataframe import column, read_df

    var df = read_df("sales.csv") throws IoError, ValueError
    var q = df.filter(column("amount").gt(lit_i(500)))
    q = q.agg(["category"], [column("amount").sum().alias("total"), column("qty").count().alias("n")])
    print(q.sort("total", descending=true))

Phase 1/2: eager, delimited text, in memory; the hot passes (parse, filter,
join, sort, aggregation) run chunked over the task pool (`par_map`) when
the frame is large. The loops compile with the program (or interpret in
--interp). A missing column or a type mismatch raises ValueError; a bad
CSV file is IoError.

Phase 4: in the compiled modes (`__native()`) the inner loops of the
vectorizable passes — column binops and comparisons, scalar broadcasts,
filter's mask scan, gather (`take`), and the per-chunk key sort — call C
kernels in runtime/c (`pat_df_*`, unsafe internally, safe here), one call
per chunk. The interpreter always takes the pure-pat reference paths.
"""

# the fields read_df reads as missing by default: pandas' (read_csv's
# STR_NA_VALUES, pandas 3.1)
NA_VALUES = [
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
]

def default_na_values() -> list[str]:
    """The fields read_df reads as missing by default: pandas' read_csv's
    (its STR_NA_VALUES, pandas 3.1), sorted. A program adds to them by
    extending this list (pandas' `na_values=[...]`).

    returns: "", "#N/A", "#N/A N/A", "#NA", "-1.#IND", "-1.#QNAN", "-NaN",
        "-nan", "1.#IND", "1.#QNAN", "<NA>", "N/A", "NA", "NULL", "NaN",
        "None", "n/a", "nan", "null".
    """
    return NA_VALUES.clone()

@clone
class Lit:
    """A literal in an expression.

    kind: "int", "float", "str" or "bool".
    i: the int value.
    f: the float value.
    s: the string value.
    b: the bool value.
    """
    kind: str
    i: int
    f: float
    s: str
    b: bool

@clone
class Column:
    """One column of a DataFrame: a kind tag and the cells in the
    matching list (the others are empty).

    kind: "int", "float", "str" or "bool".
    ints: the int cells.
    flts: the float cells.
    strs: the str cells.
    bools: the bool cells.
    """
    kind: str
    ints: list[int]
    flts: list[float]
    strs: list[str]
    bools: list[bool]

    def len(self) -> int:
        """The column's length.

        returns: the cell count.
        """
        if self.kind == "int":
            return self.ints.len()
        if self.kind == "float":
            return self.flts.len()
        if self.kind == "str":
            return self.strs.len()
        return self.bools.len()

    def cell(self, i: int) -> str:
        """A cell as text.

        i: the row.
        returns: the text.
        """
        if self.kind == "int":
            return str(self.ints[i])
        if self.kind == "float":
            return str(self.flts[i])
        if self.kind == "str":
            return self.strs[i]
        return str(self.bools[i])

    def floats(self) -> list[float] throws ValueError:
        """The cells as floats, for std.stats (int cells converted).

        returns: the values.
        throws ValueError: a str or bool column.
        """
        if self.kind == "float":
            return self.flts.clone()
        if self.kind == "int":
            var out: list[float] = []
            for v in self.ints:
                out.append(float(v))
            return out
        raise ValueError("a " + self.kind + " column is not numeric")

    def texts(self) -> list[str]:
        """The cells as text (group labels for std.stats).

        returns: the texts.
        """
        if self.kind == "str":
            return self.strs.clone()
        var out: list[str] = []
        for i in range(self.len()):
            out.append(self.cell(i))
        return out

    def take(self, idx: list[int]) -> Column:
        """The column of the rows at the indices.

        idx: the row indices.
        returns: the new column.
        """
        if __native():
            return dfc_take(self, idx)
        if self.kind == "int":
            var out: list[int] = []
            for i in idx:
                out.append(self.ints[i])
            return Column("int", out, [], [], [])
        if self.kind == "float":
            var out: list[float] = []
            for i in idx:
                out.append(self.flts[i])
            return Column("float", [], out, [], [])
        if self.kind == "str":
            var out: list[str] = []
            for i in idx:
                out.append(self.strs[i].clone())
            return Column("str", [], [], out, [])
        var out: list[bool] = []
        for i in idx:
            out.append(self.bools[i])
        return Column("bool", [], [], [], out)

    def slice(self, lo: int, hi: int) -> Column:
        """The contiguous rows [lo, hi) without building an index list.

        lo: the first row.
        hi: one past the last row.
        returns: the new column.
        """
        if self.kind == "int":
            var out: list[int] = []
            for i in range(lo, hi):
                out.append(self.ints[i])
            return Column("int", out, [], [], [])
        if self.kind == "float":
            var out: list[float] = []
            for i in range(lo, hi):
                out.append(self.flts[i])
            return Column("float", [], out, [], [])
        if self.kind == "str":
            var out: list[str] = []
            for i in range(lo, hi):
                out.append(self.strs[i].clone())
            return Column("str", [], [], out, [])
        var out: list[bool] = []
        for i in range(lo, hi):
            out.append(self.bools[i])
        return Column("bool", [], [], [], out)

@clone
class DfExpr:
    """An expression tree the verbs evaluate against a frame.

    kind: "col", "lit", "bin", "agg" or "alias".
    name: the column name, the operator, the aggregation or the alias.
    lit: the literal, when kind is "lit".
    left: the left child, when kind is "bin" or "agg".
    right: the right child, when kind is "bin".
    """
    kind: str
    name: str
    lit: Option[Lit]
    left: Option[DfExpr]
    right: Option[DfExpr]

    @trait(Add)
    operator +(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self + other` (add).

        other: the right side.
        returns: the tree node.
        """
        return __bin("+", self.clone(), other.clone())

    @trait(Sub)
    operator -(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self - other` (subtract).

        other: the right side.
        returns: the tree node.
        """
        return __bin("-", self.clone(), other.clone())

    @trait(Mul)
    operator *(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self * other` (multiply).

        other: the right side.
        returns: the tree node.
        """
        return __bin("*", self.clone(), other.clone())

    @trait(Div)
    operator /(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self / other` (float division).

        other: the right side.
        returns: the tree node.
        """
        return __bin("/", self.clone(), other.clone())

    @trait(Mod)
    operator %(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self % other` (modulo).

        other: the right side.
        returns: the tree node.
        """
        return __bin("%", self.clone(), other.clone())

    @trait(BitAnd)
    operator &(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self & other` (both filters).

        other: the right side.
        returns: the tree node.
        """
        return __bin("&", self.clone(), other.clone())

    @trait(BitOr)
    operator |(self: DfExpr, other: DfExpr) -> DfExpr:
        """`self | other` (either filter).

        other: the right side.
        returns: the tree node.
        """
        return __bin("|", self.clone(), other.clone())

    def eq(self, other: DfExpr) -> DfExpr:
        """`self == other`.

        other: the right side.
        returns: the comparison node.
        """
        return __bin("==", self.clone(), other.clone())

    def ne(self, other: DfExpr) -> DfExpr:
        """`self != other`.

        other: the right side.
        returns: the comparison node.
        """
        return __bin("!=", self.clone(), other.clone())

    def lt(self, other: DfExpr) -> DfExpr:
        """`self < other`.

        other: the right side.
        returns: the comparison node.
        """
        return __bin("<", self.clone(), other.clone())

    def le(self, other: DfExpr) -> DfExpr:
        """`self <= other`.

        other: the right side.
        returns: the comparison node.
        """
        return __bin("<=", self.clone(), other.clone())

    def gt(self, other: DfExpr) -> DfExpr:
        """`self > other`.

        other: the right side.
        returns: the comparison node.
        """
        return __bin(">", self.clone(), other.clone())

    def ge(self, other: DfExpr) -> DfExpr:
        """`self >= other`.

        other: the right side.
        returns: the comparison node.
        """
        return __bin(">=", self.clone(), other.clone())

    def sum(self) -> DfExpr:
        """Sum of the column, per group.

        returns: the aggregation node.
        """
        return __agg("sum", self.clone())

    def mean(self) -> DfExpr:
        """Mean of the column, per group.

        returns: the aggregation node.
        """
        return __agg("mean", self.clone())

    def count(self) -> DfExpr:
        """Row count, per group.

        returns: the aggregation node.
        """
        return __agg("count", self.clone())

    def min(self) -> DfExpr:
        """Minimum of the column, per group.

        returns: the aggregation node.
        """
        return __agg("min", self.clone())

    def max(self) -> DfExpr:
        """Maximum of the column, per group.

        returns: the aggregation node.
        """
        return __agg("max", self.clone())

    def alias(self, name: str) -> DfExpr:
        """Name the expression's output column.

        name: the output name.
        returns: the alias node.
        """
        return DfExpr("alias", name, None, Some(self.clone()), None)

def column(name: str) -> DfExpr:
    """A column reference.

    name: the column's name.
    returns: the node.
    """
    return DfExpr("col", name, None, None, None)

def lit_i(v: int) -> DfExpr:
    """An int literal.

    v: the value.
    returns: the node.
    """
    return DfExpr("lit", "", Some(Lit("int", v, 0.0, "", false)), None, None)

def lit_f(v: float) -> DfExpr:
    """A float literal.

    v: the value.
    returns: the node.
    """
    return DfExpr("lit", "", Some(Lit("float", 0, v, "", false)), None, None)

def lit_s(v: str) -> DfExpr:
    """A string literal.

    v: the value.
    returns: the node.
    """
    return DfExpr("lit", "", Some(Lit("str", 0, 0.0, v, false)), None, None)

def lit_b(v: bool) -> DfExpr:
    """A bool literal.

    v: the value.
    returns: the node.
    """
    return DfExpr("lit", "", Some(Lit("bool", 0, 0.0, "", v)), None, None)

def __bin(op: str, l: DfExpr, r: DfExpr) -> DfExpr:
    """A binary node.

    op: the operator.
    l: the left side.
    r: the right side.
    returns: the node.
    """
    return DfExpr("bin", op, None, Some(l.clone()), Some(r.clone()))

def __agg(op: str, arg: DfExpr) -> DfExpr:
    """An aggregation node.

    op: the aggregation.
    arg: the argument expression.
    returns: the node.
    """
    return DfExpr("agg", op, None, Some(arg.clone()), None)

@clone
class DataFrame:
    """A columnar table: named columns plus an optional row selection.

    names: the column names, in order.
    cols: the columns, in the same order.
    height: the row count of the view.
    sels: per-column row selections (late materialization): empty means
        every column is an identity view (column i's row r is cols[i]'s
        row r); otherwise sels[i] maps the view's rows to cols[i]'s rows
        (sels[i] empty: column i is already at view length). A verb
        (filter/sort/head/join) records its indices here instead of
        gathering; the columns are gathered only when read.
    sort_by: a pending sort's key column (sort records it instead of
        computing the permutation; the first read applies it, and head
        turns it into a top-k). Empty: no pending sort.
    sort_desc: the pending sort's direction.
    index: the lookup table of `column`: each name's first position, for a
        frame of 64 columns or more that a verb or a reader built (shared
        by the frames a verb derives with the same names; none for a
        narrower frame and for one a program built field by field, whose
        names `column` scans). A program leaves it alone.
    """
    names: list[str]
    cols: list[Column]
    height: int
    sels: list[list[int]] = []
    sort_by: str = ""
    sort_desc: bool = false
    index: Option[dict[str, int]] = None

    def column(self, name: str) -> Option[Column]:
        """The column of a name (the first of that name), at the view's
        rows (gathered through the row selection when there is one).

        name: the column's name.
        returns: the column, or none.
        """
        var i = __df_find(self, name)
        if i >= 0:
            return Some(__vcol(self, i))
        return None

    def schema(self) -> list[str]:
        """The columns as "name: kind" strings.

        returns: one string per column.
        """
        var out: list[str] = []
        for i in range(self.names.len()):
            out.append(self.names[i] + ": " + self.cols[i].kind)
        return out

    def filter(self, e: DfExpr) -> DataFrame throws ValueError:
        """The rows where the expression is true.

        e: the filter expression; it must evaluate to a bool column.
        returns: the filtered frame.
        throws ValueError: the expression is not a bool column.
        """
        var idx: list[int] = []
        if __native():
            # late materialization: evaluate only the referenced columns at
            # the view's rows, record the matching indices as the new row
            # selection, gather nothing yet
            var sv = __sorted_view(self)
            var refs0: list[str] = []
            var tv = __view_refs(sv, __expr_cols(e, refs0))
            var chunks = __chunk_ranges(tv.height, __nchunks(tv.height))
            if chunks.len() > 1:
                var parts = par_map(chunks, lambda c: __filter_range(tv, e, c[0], c[1]))
                idx = dfc_list_concat_i(parts)
            else:
                idx = __filter_range(tv, e, 0, tv.height)
            if sv.sels.len() == 0 and idx.len() == sv.height:
                var fr_ = DataFrame(
                    sv.names.clone(),
                    dfc_share_cols(sv.cols),
                    sv.height,
                    index = __df_ix(sv.index),
                )
                __df_attach(fr_)
                return fr_
            var fr_ = DataFrame(
                sv.names.clone(),
                dfc_share_cols(sv.cols),
                idx.len(),
                __sels_after(sv, idx),
                index = __df_ix(sv.index),
            )
            __df_attach(fr_)
            return fr_
        var chunks = __chunk_ranges(self.height, __nchunks(self.height))
        if chunks.len() > 1:
            var parts = par_map(chunks, lambda c: __filter_range(self, e, c[0], c[1]))
            for p in parts:
                for i in p:
                    idx.append(i)
        else:
            var c = __eval(self, e)
            if c.kind != "bool":
                raise ValueError("filter needs a bool expression, got " + c.kind)
            for i in range(c.bools.len()):
                if c.bools[i]:
                    idx.append(i)
        return __take_frame(self, idx)

    def select(self, exprs: list[DfExpr]) -> DataFrame throws ValueError:
        """A frame of the expressions' columns.

        exprs: what to compute; a col or alias names its output column.
        returns: the projected frame.
        throws ValueError: an expression fails.
        """
        var names: list[str] = []
        for e in exprs:
            names.append(__expr_name(e))
        var cols: list[Column] = []
        var refs: list[str] = []
        for e in exprs:
            refs = __expr_cols(e, refs)
        var tv = __eval_frame(self, refs)
        var chunks = __chunk_ranges(tv.height, __nchunks(tv.height))
        if chunks.len() > 1:
            var parts = par_map(chunks, lambda c: __eval_r_list(tv, exprs, c[0], c[1]))
            for j in range(exprs.len()):
                var cells: list[Column] = []
                for p in parts:
                    if __native():
                        cells.append(dfc_share(p[j]))
                    else:
                        cells.append(p[j].clone())
                cols.append(__col_concat(cells))
        else:
            for e in exprs:
                cols.append(__eval(tv, e))
        var h = 0
        if cols.len() > 0:
            h = cols[0].len()
        var fr_ = DataFrame(names, cols, h)
        __df_attach(fr_)
        return fr_

    def with_column(self, name: str, e: DfExpr) -> DataFrame throws ValueError:
        """A frame with the expression added (or replaced) as a column.

        name: the new column's name.
        e: the expression; it must evaluate to the frame's height.
        returns: the extended frame.
        throws ValueError: the expression fails or has the wrong length.
        """
        var sv = __sorted_view(self)
        var refs0: list[str] = []
        var tv = __eval_frame(sv, __expr_cols(e, refs0))
        var chunks = __chunk_ranges(tv.height, __nchunks(tv.height))
        var cells: list[Column] = []
        if chunks.len() > 1:
            var parts = par_map(chunks, lambda ch: __eval_r(tv, e, ch[0], ch[1]))
            for p in parts:
                if __native():
                    cells.append(dfc_share(p))
                else:
                    cells.append(p.clone())
        else:
            cells.append(__eval(tv, e))
        var c = __col_concat(cells)
        if c.len() != sv.height:
            raise ValueError(
                "with_column: the expression has " + str(c.len()) + " rows, the frame has " + str(sv.height),
            )
        var names = sv.names.clone()
        var cols: list[Column] = []
        var sels2: list[list[int]] = []
        for s in sv.sels:
            sels2.append(dfc_share_i(s))
        if __native():
            cols = dfc_share_cols(sv.cols)
        else:
            cols = sv.cols.clone()
        var i = 0
        var at = -1
        while i < names.len():
            if names[i] == name:
                at = i
            i += 1
        if at >= 0:
            cols[at] = c
            if sels2.len() > 0:
                sels2[at] = []
        else:
            names.append(name)
            cols.append(c)
            if sels2.len() > 0:
                sels2.append([])
        var fr_ = DataFrame(names, cols, sv.height, sels2)
        __df_attach(fr_)
        return fr_

    def drop_columns(self, names: list[str]) -> DataFrame:
        """A frame without the named columns (not `drop`: that name is a destructor).

        names: the columns to drop.
        returns: the frame.
        """
        var keep: list[int] = []
        for i in range(self.names.len()):
            var found = false
            for n in names:
                if self.names[i] == n:
                    found = true
            if not found:
                keep.append(i)
        var sv = __sorted_view(self)
        var ns: list[str] = []
        var cs: list[Column] = []
        var ss: list[list[int]] = []
        for i in keep:
            ns.append(sv.names[i].clone())
            cs.append(sv.cols[i].clone())
            if sv.sels.len() > 0:
                ss.append(dfc_share_i(sv.sels[i]))
        var fr_ = DataFrame(ns, cs, sv.height, ss)
        __df_attach(fr_)
        return fr_

    def head(self, n: int) -> DataFrame:
        """The first n rows (a top-k when a sort is pending on a numeric
        key and n is small).

        n: the row count.
        returns: the frame.
        """
        var n2 = n
        if n2 > self.height:
            n2 = self.height
        if n2 < 0:
            n2 = 0
        if __native():
            var base = __share_frame(self)
            if self.sort_by != "":
                var bi = 0
                while bi < self.names.len() and self.names[bi] != self.sort_by:
                    bi += 1
                var key = __vcol_raw(self, bi)
                if key.kind != "str" and n2 > 0 and n2 * 4 < self.height:
                    var tk = dfc_topk(key, n2, self.sort_desc)
                    var fr_ = DataFrame(
                        self.names.clone(),
                        dfc_share_cols(self.cols),
                        tk.len(),
                        __sels_after(self, tk),
                        "",
                        false,
                        index = __df_ix(self.index),
                    )
                    __df_attach(fr_)
                    return fr_
                base = __sorted_view(self)
            if base.sels.len() == 0 and n2 == base.height:
                var fr_ = DataFrame(
                    base.names.clone(),
                    dfc_share_cols(base.cols),
                    base.height,
                    index = __df_ix(base.index),
                )
                __df_attach(fr_)
                return fr_
            var idx: list[int] = []
            var i = 0
            while i < n2:
                idx.append(i)
                i += 1
            var fr_ = DataFrame(
                base.names.clone(),
                dfc_share_cols(base.cols),
                n2,
                __sels_after(base, idx),
                index = __df_ix(base.index),
            )
            __df_attach(fr_)
            return fr_
        var idx: list[int] = []
        var i = 0
        while i < n2:
            idx.append(i)
            i += 1
        return __take_frame(self, idx)

    def sort(self, by: str, descending: bool) -> DataFrame throws ValueError:
        """The rows sorted by a column. In compiled modes the permutation
        is pending: the first read sorts, and head right after turns it
        into a top-k.

        by: the key column's name.
        descending: sort descending when true.
        returns: the sorted frame.
        throws ValueError: no such column.
        """
        var found = false
        var i = 0
        while i < self.names.len():
            if self.names[i] == by:
                found = true
            i += 1
        if not found:
            raise ValueError("sort: no column " + by)
        if __native():
            # pending sort: record the key, compute nothing
            var base = __sorted_view(self)
            var sels2: list[list[int]] = []
            for s in base.sels:
                sels2.append(dfc_share_i(s))
            var fr_ = DataFrame(
                base.names.clone(),
                dfc_share_cols(base.cols),
                base.height,
                sels2,
                by,
                descending,
                index = __df_ix(base.index),
            )
            __df_attach(fr_)
            return fr_
        var c = self.column(by)
        match c:
            case Some(key):
                var n = key.len()
                var k16 = __nchunks(n)
                if k16 > 16:
                    k16 = 16
                var chunks = __chunk_ranges(n, k16)
                var idx: list[int] = []
                if chunks.len() > 1:
                    var parts = par_map(chunks, lambda r: __sort_range(key, r[0], r[1], false))
                    idx = __merge_sorted(parts, key, false)
                else:
                    idx = __sort_indices(key, false)
                if descending:
                    idx = __reverse_i(idx)
                return __take_frame(self, idx)
            case None:
                raise ValueError("sort: no column " + by)

    def agg(self, keys: list[str], exprs: list[DfExpr]) -> DataFrame throws ValueError:
        """Aggregate: one row per group of the key columns (group_by +
        summarise in one).

        keys: the key column names; the output's first columns.
        exprs: the aggregations (agg or alias-of-agg nodes).
        returns: one row per group, keys first.
        throws ValueError: no such key column, or an expression is not an
            aggregation or fails.
        """
        var refs: list[str] = []
        for k in keys:
            var found = false
            for n in refs:
                if n == k:
                    found = true
            if not found:
                refs.append(k.clone())
        for e in exprs:
            refs = __expr_cols(e, refs)
        var view_ok = __native() and keys.len() == 1 and __agg_args_plain(exprs)
        var src = __eval_frame(self, refs)
        var key_cols: list[Column] = []
        var key_sel: list[list[int]] = []
        if view_ok:
            # keep the view: the gid kernels take the key column's selection
            # and store storage rows in the group buffer, so the referenced
            # columns are never gathered
            src = __view_keep(self, refs)
            for k in keys:
                var i = 0
                var found = false
                while i < src.names.len():
                    if src.names[i] == k:
                        found = true
                        key_cols.append(dfc_share(src.cols[i]))
                        if src.sels.len() == src.cols.len():
                            key_sel.append(dfc_share_i(src.sels[i]))
                        else:
                            key_sel.append([])
                    i += 1
                if not found:
                    raise ValueError("agg: no column " + k)
        else:
            for k in keys:
                var c = src.column(k)
                match c:
                    case Some(col):
                        key_cols.append(dfc_share(col) if __native() else col.clone())
                    case None:
                        raise ValueError("agg: no column " + k)
        # group id per row; groups in first-seen order. A single key
        # column uses a typed dict (no per-row string building); several
        # keys join length-prefixed cell strings
        var row_gid: list[int] = []
        var ngroups = 0
        var buf: list[int] = []
        var native_single = view_ok
        if native_single:
            row_gid = dfc_list_new_i(src.height)
            var chunks2 = __chunk_ranges(src.height, __nchunks(src.height))
            var handles: list[int] = []
            if chunks2.len() > 1:
                handles = par_map(
                    chunks2,
                    lambda c: dfc_gids_local(key_cols[0], key_sel[0], c[0], c[1], row_gid),
                )
            else:
                handles.append(dfc_gids_local(key_cols[0], key_sel[0], 0, src.height, row_gid))
            var chflat: list[int] = []
            for c in chunks2:
                chflat.append(c[0])
                chflat.append(c[1])
            var mr = dfc_gids_merge(handles, chflat, row_gid, key_sel[0])
            ngroups = mr[0][0]
            buf = mr[1]
            if buf.len() == 0:
                # high-cardinality keys: the merge remapped row_gid in
                # place, build the group buffer separately
                buf = dfc_group_flat(row_gid, ngroups, key_sel[0])
        elif keys.len() == 1:
            ngroups = __assign_gids_typed(key_cols[0], row_gid)
        else:
            var gids: dict[str, int] = {}
            var group_keys: list[str] = []
            for r in range(src.height):
                var key = ""
                for c in key_cols:
                    var cell = c.cell(r)
                    key += str(cell.len()) + ":" + cell
                var g = gids.get(key)
                match g:
                    case Some(id):
                        row_gid.append(id)
                    case None:
                        var id = group_keys.len()
                        gids[key] = id
                        group_keys.append(key)
                        row_gid.append(id)
            ngroups = group_keys.len()
        var group_rows: list[list[int]] = []
        var firsts: list[int] = []
        if native_single:
            firsts = dfc_firsts(buf, ngroups)
        else:
            for g in range(ngroups):
                group_rows.append([])
            for r in range(src.height):
                group_rows[row_gid[r]].append(r)
            # the key columns: one cell per group (the group's first row)
            for g in range(ngroups):
                firsts.append(group_rows[g][0])
        var names: list[str] = []
        var cols: list[Column] = []
        for i in range(keys.len()):
            names.append(keys[i].clone())
            cols.append(key_cols[i].take(firsts))
        # the aggregations: evaluate the arguments once, aggregate per
        # group (over the pool when there are many groups)
        var arg_cols: list[Column] = []
        var arg_ops: list[str] = []
        for e in exprs:
            var inner = e
            var name = ""
            if e.kind == "alias":
                name = e.name
                inner = e.left.unwrap()
            if inner.kind != "agg":
                raise ValueError("agg: expected an aggregation, got " + inner.kind)
            if name == "":
                name = inner.name + "(" + __expr_name(inner.left.unwrap()) + ")"
            names.append(name)
            if view_ok:
                var an = inner.left.unwrap().name
                var j = 0
                while j < src.names.len() and src.names[j] != an:
                    j += 1
                if j < src.names.len():
                    arg_cols.append(dfc_share(src.cols[j]))
                else:
                    arg_cols.append(__eval(src, inner.left.unwrap()))
            else:
                arg_cols.append(__eval(src, inner.left.unwrap()))
            arg_ops.append(inner.name)
        if native_single:
            # one C call per chunk of groups; the per-chunk results are
            # concatenated with the C kernel (no per-group Columns)
            var gchunks = __chunk_ranges(ngroups, __nchunks(ngroups))
            for a in range(arg_cols.len()):
                var ac = arg_cols[a]
                var op = arg_ops[a]
                if ac.kind == "bool":
                    raise ValueError("cannot " + op + " a bool column")
                if ac.kind == "str" and (op == "sum" or op == "mean"):
                    raise ValueError("cannot " + op + " a str column")
                var words: list[int] = []
                if ngroups > 1:
                    words = par_map(
                        gchunks,
                        lambda c: dfc_agg_groups(ac, buf, ngroups, op, c[0], c[1]),
                    )
                elif ngroups == 1:
                    words.append(dfc_agg_groups(ac, buf, ngroups, op, 0, 1))
                if op == "count":
                    var parts: list[list[int]] = []
                    for w in words:
                        unsafe:
                            var xs: list[int] = __from_addr(w)
                            parts.append(xs)
                    cols.append(Column("int", dfc_list_concat_i(parts), [], [], []))
                elif ac.kind == "str":
                    var parts: list[list[str]] = []
                    for w in words:
                        unsafe:
                            var xs: list[str] = __from_addr(w)
                            parts.append(xs)
                    cols.append(Column("str", [], [], dfc_list_concat_s(parts), []))
                elif ac.kind == "float" or op == "mean":
                    var parts: list[list[float]] = []
                    for w in words:
                        unsafe:
                            var xs: list[float] = __from_addr(w)
                            parts.append(xs)
                    cols.append(Column("float", [], dfc_list_concat_f(parts), [], []))
                else:
                    var parts: list[list[int]] = []
                    for w in words:
                        unsafe:
                            var xs: list[int] = __from_addr(w)
                            parts.append(xs)
                    cols.append(Column("int", dfc_list_concat_i(parts), [], [], []))
            var fr_ = DataFrame(names, cols, ngroups)
            __df_attach(fr_)
            return fr_
        var gidx: list[int] = []
        for g in range(ngroups):
            gidx.append(g)
        var per_group: list[list[Column]] = []
        if ngroups > 1:
            per_group = par_map(gidx, lambda g: __agg_one_group(arg_cols, arg_ops, group_rows[g]))
        elif ngroups == 1:
            per_group.append(__agg_one_group(arg_cols, arg_ops, group_rows[0]))
        for a in range(arg_cols.len()):
            var cells: list[Column] = []
            for g in range(ngroups):
                cells.append(per_group[g][a].clone())
            cols.append(__col_concat(cells))
        var fr_ = DataFrame(names, cols, ngroups)
        __df_attach(fr_)
        return fr_

    def join(self, other: DataFrame, on: str, how: str) -> DataFrame throws ValueError:
        """A hash join on one key column.

        other: the right frame.
        on: the key column's name, present in both.
        how: "inner" (phase 1: the only kind).
        returns: the joined frame: the left columns, then the right's
            (the right's key column dropped; a name collision renames the
            right's to "<name>_r").
        throws ValueError: no such column, or how is not "inner".
        """
        if how != "inner":
            raise ValueError("join: phase 1 supports only inner joins, got " + how)
        var lk = self.column(on)
        var rk = other.column(on)
        if lk.is_none() or rk.is_none():
            raise ValueError("join: no column " + on)
        var lp: list[int] = []
        var rp: list[int] = []
        var lkc = lk.unwrap()
        var rkc = rk.unwrap()
        var jk = __nchunks(lkc.len())
        if jk > 16:
            jk = 16
        var chunks = __chunk_ranges(lkc.len(), jk)
        if __native() and lkc.kind == rkc.kind and lkc.kind != "bool":
            # build the right table once in C, probe per chunk in C
            var h = dfc_join_build(rkc)
            var words: list[int] = []
            if chunks.len() > 1:
                words = par_map(chunks, lambda c: dfc_join_probe(h, lkc, c[0], c[1]))
            else:
                words.append(dfc_join_probe(h, lkc, 0, lkc.len()))
            dfc_join_free(h)
            var lparts: list[list[int]] = []
            var rparts: list[list[int]] = []
            var kept: list[list[list[int]]] = []
            for w in words:
                unsafe:
                    var pr: list[list[int]] = __from_addr(w)
                    # share the part (one retain), and keep pr alive until
                    # the concat: cloning here would copy 2 x 80MB
                    lparts.append(dfc_share_i(pr[0]))
                    rparts.append(dfc_share_i(pr[1]))
                    kept.append(pr)
            lp = dfc_list_concat_i(lparts)
            rp = dfc_list_concat_i(rparts)
        elif chunks.len() > 1:
            var parts = par_map(chunks, lambda c: __hash_join_range(lkc, rkc, c[0], c[1]))
            for p in parts:
                for i in range(p[0].len()):
                    lp.append(p[0][i])
                    rp.append(p[1][i])
        else:
            __hash_join(lkc, rkc, lp, rp, 0, lkc.len())
        if __native():
            # late materialization: lp/rp become the row selections of the
            # left/right columns; nothing is gathered
            var base = __sorted_view(self)
            var obase = __sorted_view(other)
            var names = base.names.clone()
            var cols = dfc_share_cols(base.cols)
            var sels2 = __sels_after(base, lp)
            for j in range(obase.names.len()):
                if obase.names[j] == on:
                    continue
                var n = obase.names[j].clone()
                var i = 0
                while i < names.len():
                    if names[i] == n:
                        n = n + "_r"
                    i += 1
                names.append(n)
                cols.append(dfc_share(obase.cols[j]))
                if obase.sels.len() > 0 and obase.sels[j].len() > 0:
                    sels2.append(__compose(obase.sels[j], rp))
                else:
                    sels2.append(dfc_share_i(rp))
            var fr_ = DataFrame(names, cols, lp.len(), sels2)
            __df_attach(fr_)
            return fr_
        var names = self.names.clone()
        var cols: list[Column] = []
        for c in self.cols:
            cols.append(c.take(lp))
        for j in range(other.names.len()):
            if other.names[j] == on:
                continue
            var n = other.names[j].clone()
            var i = 0
            while i < names.len():
                if names[i] == n:
                    n = n + "_r"
                i += 1
            names.append(n)
            cols.append(other.cols[j].take(rp))
        var fr_ = DataFrame(names, cols, lp.len())
        __df_attach(fr_)
        return fr_

    @trait(Display)
    def fmt(self) -> str:
        """The frame as a small table (the first 10 rows).

        returns: the text.
        """
        var show = self.height
        if show > 10:
            show = 10
        var sv = __sorted_view(self)
        var vcs: list[Column] = []
        for i in range(sv.names.len()):
            if __native():
                vcs.append(__vcol_raw(sv, i))
            elif show < sv.height:
                vcs.append(sv.cols[i].slice(0, show))
            else:
                vcs.append(sv.cols[i].clone())
        var widths: list[int] = []
        for i in range(self.names.len()):
            var w = self.names[i].len()
            for r in range(show):
                var cw = vcs[i].cell(r).len()
                if cw > w:
                    w = cw
            if w > 24:
                w = 24
            widths.append(w)
        var out = ""
        for i in range(self.names.len()):
            if i > 0:
                out += "  "
            out += __pad(self.names[i], widths[i])
        out += "\n"
        for r in range(show):
            for i in range(self.names.len()):
                if i > 0:
                    out += "  "
                var cell = vcs[i].cell(r)
                if cell.len() > 24:
                    cell = cell.slice(0, 21) + "..."
                out += __pad(cell, widths[i])
            out += "\n"
        out += str(self.height) + " rows x " + str(self.names.len()) + " cols"
        if self.height > show:
            out += " (showing " + str(show) + ")"
        return out

    # ---------------------------------------------------------- statistics (std.stats)

    def describe(self, cols: list[str], by: str = "") -> DataFrame throws ValueError:
        """Per column (and per group of `by`): n, mean, sd, min, q1,
        median, q3, max (R's summary, rstatix's get_summary_stats; type 7
        quantiles), NaN cells left out (n counts the others).

        cols: the numeric columns.
        by: a grouping column ("": none).
        returns: one row per column (and group).
        throws ValueError: a missing or non-numeric column.
        """
        var groups: list[str] = []
        if by != "":
            groups = __df_col(self, by).texts()
        var lv: list[str] = [""]
        if by != "":
            lv = __df_levels(groups)
        var gcol: list[str] = []
        var ccol: list[str] = []
        var stats: list[list[float]] = []
        for k in range(8):
            stats.append([])
        var fc = __df_cols(self, cols)
        for ci in range(cols.len()):
            var name = cols[ci]
            var v = fc[ci].floats()
            for g in lv:
                var xs: list[float] = []
                for i in range(v.len()):
                    # a NaN cell is left out (R's na.rm, rstatix)
                    if (by == "" or groups[i] == g) and not isnan(v[i]):
                        xs.append(v[i])
                gcol.append(g)
                ccol.append(name)
                stats[0].append(float(xs.len()))
                if xs.len() == 0:
                    for k in range(1, 8):
                        stats[k].append(nan)
                    continue
                stats[1].append(mean(xs))
                stats[2].append(sd(xs))
                stats[3].append(quantile(xs, 0.0))
                stats[4].append(quantile(xs, 0.25))
                stats[5].append(median(xs))
                stats[6].append(quantile(xs, 0.75))
                stats[7].append(quantile(xs, 1.0))
        var names: list[str] = []
        var out: list[Column] = []
        if by != "":
            names.append(by)
            out.append(__df_str_col(gcol))
        names.append("column")
        out.append(__df_str_col(ccol))
        var labels = ["n", "mean", "sd", "min", "q1", "median", "q3", "max"]
        for k in range(8):
            names.append(labels[k])
            out.append(__df_float_col(stats[k]))
        var fr_ = DataFrame(names, out, ccol.len())
        __df_attach(fr_)
        return fr_

    def compare(
        self,
        value: str,
        group: str,
        method: str = "wilcoxon",
        ref_group: str = "",
        adjust: str = "holm",
    ) -> DataFrame throws ValueError:
        """Compare a value between the groups (ggpubr's compare_means,
        rstatix's pairwise tests): with "wilcoxon" or "t", every pair of
        groups (or each against ref_group), their n, the statistic, p and
        the adjusted p; with "kruskal" or "anova", one row for all the
        groups.

        value: the numeric column.
        group: the grouping column.
        method: "wilcoxon", "t", "kruskal" or "anova".
        ref_group: compare each group against this one ("": all pairs).
        adjust: the p-value adjustment (see std.stats p_adjust).
        returns: group1, group2, n1, n2, statistic, p, p_adj, method.
        throws ValueError: a missing column, an unknown method, or a
            group too small for its test.
        """
        var v = __df_col(self, value).floats()
        var g = __df_col(self, group).texts()
        var lv = __df_levels(g)
        var g1: list[str] = []
        var g2: list[str] = []
        var n1: list[int] = []
        var n2: list[int] = []
        var st: list[float] = []
        var ps: list[float] = []
        var meth: list[str] = []
        if method == "kruskal" or method == "anova":
            var r = kruskal_test(v, g)
            if method == "anova":
                r = anova_oneway(v, g)
            g1.append("")
            g2.append("")
            n1.append(v.len())
            n2.append(0)
            st.append(r.statistic)
            ps.append(r.p)
            meth.append(r.method)
        else:
            if method != "wilcoxon" and method != "t":
                raise ValueError("compare: unknown method " + method)
            for i in range(lv.len()):
                for j in range(i + 1, lv.len()):
                    var a = lv[i]
                    var b = lv[j]
                    if ref_group != "" and a != ref_group and b != ref_group:
                        continue
                    if ref_group != "" and b == ref_group:
                        var t = a
                        a = b
                        b = t
                    var xa = __df_where(v, g, a)
                    var xb = __df_where(v, g, b)
                    var r = TestResult()
                    if method == "wilcoxon":
                        r = wilcoxon_test(xa, xb)
                    else:
                        r = t_test(xa, xb)
                    g1.append(a)
                    g2.append(b)
                    n1.append(xa.len())
                    n2.append(xb.len())
                    st.append(r.statistic)
                    ps.append(r.p)
                    meth.append(r.method)
        var adj = p_adjust(ps, method = adjust)
        var names = ["group1", "group2", "n1", "n2", "statistic", "p", "p_adj", "method"]
        var out = [
            __df_str_col(g1),
            __df_str_col(g2),
            __df_int_col(n1),
            __df_int_col(n2),
            __df_float_col(st),
            __df_float_col(ps),
            __df_float_col(adj),
            __df_str_col(meth),
        ]
        var fr_ = DataFrame(names, out, g1.len())
        __df_attach(fr_)
        return fr_

    def test_features(
        self,
        features: list[str],
        group: str,
        method: str = "wilcoxon",
        adjust: str = "BH",
    ) -> DataFrame throws ValueError:
        """One test per feature column between two groups (the first two
        in order of appearance): the differential abundance / expression
        table, sorted by p. Columns: feature, n1, n2, mean1, mean2,
        median1, median2, log2fc (log2 of the means' ratio, NaN unless
        both are positive), statistic, p, p_adj.

        features: the feature columns (counts, abundances, expressions).
        group: the grouping column (two groups).
        method: "wilcoxon" or "t".
        adjust: the p-value adjustment (see std.stats p_adjust).
        returns: the table.
        throws ValueError: a missing column, not exactly two groups, or an
            unknown method.
        """
        var g = __df_col(self, group).texts()
        var lv = __df_levels(g)
        if lv.len() != 2:
            raise ValueError(
                "test_features: the group column needs exactly two groups, got " + str(lv.len()),
            )
        if method != "wilcoxon" and method != "t":
            raise ValueError("test_features: unknown method " + method)
        var cols: list[list[float]] = []
        for k in range(11):
            cols.append([])
        var ps: list[float] = []
        var fc = __df_cols(self, features)
        for fi in range(features.len()):
            var v = fc[fi].floats()
            var xa = __df_where(v, g, lv[0])
            var xb = __df_where(v, g, lv[1])
            var r = TestResult()
            if method == "wilcoxon":
                r = wilcoxon_test(xa, xb)
            else:
                r = t_test(xa, xb)
            var m1 = mean(xa)
            var m2 = mean(xb)
            var lfc = nan
            if m1 > 0.0 and m2 > 0.0:
                lfc = log2(m1 / m2)
            cols[0].append(float(xa.len()))
            cols[1].append(float(xb.len()))
            cols[2].append(m1)
            cols[3].append(m2)
            cols[4].append(median(xa))
            cols[5].append(median(xb))
            cols[6].append(lfc)
            cols[7].append(r.statistic)
            ps.append(r.p)
        var adj = p_adjust(ps, method = adjust)
        var order = __df_order(ps)
        var feat: list[str] = []
        var outs: list[list[float]] = []
        for k in range(10):
            outs.append([])
        for i in order:
            feat.append(features[i])
            for k in range(8):
                outs[k].append(cols[k][i])
            outs[8].append(ps[i])
            outs[9].append(adj[i])
        var names = [
            "feature",
            "n1",
            "n2",
            "mean1",
            "mean2",
            "median1",
            "median2",
            "log2fc",
            "statistic",
            "p",
            "p_adj",
        ]
        var out = [__df_str_col(feat)]
        for k in range(10):
            out.append(__df_float_col(outs[k]))
        var fr_ = DataFrame(names, out, feat.len())
        __df_attach(fr_)
        return fr_

    def fisher(self, a: str, b: str) -> DataFrame throws ValueError:
        """Fisher's exact test of two categorical columns (their
        contingency table, levels in order of appearance): one row with
        the p, and for a 2 x 2 table the odds ratio and its interval.

        a, b: the columns.
        returns: p, odds_ratio, lo, hi, method.
        throws ValueError: a missing column or a table smaller than 2 x 2.
        """
        var r = fisher_test(__df_table(self, a, b))
        return __df_test_row(r, "odds_ratio")

    def chisq(self, a: str, b: str, correct: bool = true) -> DataFrame throws ValueError:
        """Pearson's chi-square test of two categorical columns (Yates's
        correction on a 2 x 2 table when correct): one row.

        a, b: the columns.
        correct: Yates's correction.
        returns: statistic, df, p, method.
        throws ValueError: a missing column or a table smaller than 2 x 2.
        """
        var r = chisq_test(__df_table(self, a, b), correct = correct)
        var names = ["statistic", "df", "p", "method"]
        var out = [
            __df_float_col([r.statistic]),
            __df_float_col([r.df]),
            __df_float_col([r.p]),
            __df_str_col([r.method]),
        ]
        var fr_ = DataFrame(names, out, 1)
        __df_attach(fr_)
        return fr_

    def cor(
        self,
        cols: list[str],
        method: str = "pearson",
        adjust: str = "BH",
    ) -> DataFrame throws ValueError:
        """Every pair of columns' correlation test (R's cor.test), as a
        long table: var1, var2, r, p, p_adj.

        cols: the numeric columns.
        method: "pearson", "spearman" or "kendall".
        adjust: the p-value adjustment (see std.stats p_adjust).
        returns: the table, one row per pair.
        throws ValueError: a missing column or an unknown method.
        """
        var vs: list[list[float]] = []
        for c in __df_cols(self, cols):
            vs.append(c.floats())
        var v1: list[str] = []
        var v2: list[str] = []
        var rs: list[float] = []
        var ps: list[float] = []
        for i in range(cols.len()):
            for j in range(i + 1, cols.len()):
                var r = cor_test(vs[i], vs[j], method = method)
                v1.append(cols[i])
                v2.append(cols[j])
                rs.append(r.estimate)
                ps.append(r.p)
        var adj = p_adjust(ps, method = adjust)
        var names = ["var1", "var2", "r", "p", "p_adj"]
        var out = [
            __df_str_col(v1),
            __df_str_col(v2),
            __df_float_col(rs),
            __df_float_col(ps),
            __df_float_col(adj),
        ]
        var fr_ = DataFrame(names, out, v1.len())
        __df_attach(fr_)
        return fr_

    def p_adjust(
        self,
        col: str,
        method: str = "BH",
        into: str = "p_adj",
    ) -> DataFrame throws ValueError:
        """The frame with a column of adjusted p-values added (R's
        p.adjust).

        col: the p-value column.
        method: the adjustment method (see std.stats p_adjust).
        into: the new column's name.
        returns: the frame plus the column.
        throws ValueError: a missing column or an unknown method.
        """
        var adj = p_adjust(__df_col(self, col).floats(), method = method)
        return __df_with_all(self, [into], [__df_float_col(adj)])

    def transform(
        self,
        cols: list[str],
        how: str = "clr",
        pseudocount: float = 0.5,
    ) -> DataFrame throws ValueError:
        """The frame with feature columns transformed row by row (a row
        is a sample, a column a taxon or a gene). "clr" is the
        centered log-ratio, zeros replaced by the pseudocount; "closure"
        gives the proportions and "hellinger" their square roots. The
        columns are read whole and each row's sum accumulates across
        them in column order, the order std.stats clr and closure add in.

        cols: the feature columns.
        how: the transform.
        pseudocount: the zeros' replacement (clr).
        returns: the frame with those columns replaced by float columns.
        throws ValueError: a missing column or an unknown transform.
        """
        if how != "clr" and how != "closure" and how != "hellinger":
            raise ValueError("transform: unknown transform " + how)
        var xs: list[list[float]] = []
        for c in __df_cols(self, cols):
            xs.append(c.floats())
        var n = self.height
        var acc: list[float] = []
        for i in range(n):
            acc.append(0.0)
        var outc: list[list[float]] = []
        if how == "clr":
            var lgs: list[list[float]] = []
            for x in xs:
                var lg: list[float] = []
                for i in range(n):
                    var v = x[i]
                    if v <= 0.0:
                        v = pseudocount
                    var l = log(v)
                    lg.append(l)
                    acc[i] = acc[i] + l
                lgs.append(lg)
            for i in range(n):
                acc[i] = acc[i] / float(xs.len())
            for lg in lgs:
                var t: list[float] = []
                for i in range(n):
                    t.append(lg[i] - acc[i])
                outc.append(t)
        else:
            for x in xs:
                for i in range(n):
                    acc[i] = acc[i] + x[i]
            for x in xs:
                var t: list[float] = []
                for i in range(n):
                    var v = 0.0
                    if acc[i] > 0.0:
                        v = x[i] / acc[i]
                    if how == "hellinger":
                        v = sqrt(v)
                    t.append(v)
                outc.append(t)
        var names: list[str] = []
        var newc: list[Column] = []
        for j in range(cols.len()):
            names.append(cols[j])
            newc.append(__df_float_col(outc[j]))
        return __df_with_all(self, names, newc)

    def dist(
        self,
        cols: list[str],
        metric: str = "bray_curtis",
    ) -> list[list[float]] throws ValueError:
        """The distance between every two rows over feature columns (see
        std.stats distance): the matrix for pcoa, hclust or permanova.

        cols: the feature columns.
        metric: the metric.
        returns: the rows x rows matrix.
        throws ValueError: a missing column or an unknown metric.
        """
        return dist_matrix(__df_rows(self, cols), metric)

    def alpha(self, cols: list[str], index: str = "shannon") -> DataFrame throws ValueError:
        """The frame with a diversity column per row over feature columns:
        "shannon", "simpson", "inv_simpson", "observed", "chao1" or
        "pielou" (vegan's definitions); the column is named after the
        index.

        cols: the feature columns (counts).
        index: the index.
        returns: the frame plus the column.
        throws ValueError: a missing column or an unknown index.
        """
        var vals: list[float] = []
        for row in __df_rows(self, cols):
            match index:
                case "shannon":
                    vals.append(shannon(row))
                case "simpson":
                    vals.append(simpson(row))
                case "inv_simpson":
                    vals.append(inv_simpson(row))
                case "observed":
                    vals.append(observed(row))
                case "chao1":
                    vals.append(chao1(row))
                case "pielou":
                    vals.append(pielou(row))
                case _:
                    raise ValueError("alpha: unknown index " + index)
        return __df_with_all(self, [index], [__df_float_col(vals)])

# ---------------------------------------------------------------- statistics helpers

def __df_scan(names: list[str], name: str) -> int:
    """The position of the first name equal to a name, by a scan.

    names: the column names.
    name: the name looked for.
    returns: its position, or -1.
    """
    var i = 0
    while i < names.len():
        if names[i] == name:
            return i
        i += 1
    return -1

def __df_ix(ix: Option[dict[str, int]]) -> Option[dict[str, int]]:
    """A frame's lookup table, for a frame with the same names: the table
    is shared, not copied (one retain of its box); tables are never
    changed once built.

    ix: the table, if any.
    returns: the table again.
    """
    match ix:
        case Some(at):
            unsafe:
                var ow = __c_pat_retain(__addr(at))
                var out: dict[str, int] = __from_addr(ow)
                return Some(out)
        case None:
            return None

def __df_attach_slow(f: var DataFrame):
    """Give a wide frame its lookup table: each name's first position.

    f: the frame.
    """
    var at: dict[str, int] = {}
    for i in range(f.names.len()):
        if not at.contains(f.names[i]):
            at[f.names[i]] = i
    f.index = Some(at)

def __df_attach(f: var DataFrame):
    """A frame of 64 columns or more without a lookup table gets one
    (compiled modes: the interpreter scans).

    f: the frame.
    """
    if f.names.len() >= 64 and f.index.is_none() and __native():
        __df_attach_slow(f)

def __df_find_slow(df: DataFrame, name: str) -> int:
    """The position of a name in a wide frame, through its lookup table.
    A hit is checked against the names and a miss is scanned for, so a
    name a program edited in `names` is found; a frame without a table is
    scanned.

    df: the frame.
    name: the name looked for.
    returns: the position of the first column of that name, or -1.
    """
    match df.index:
        case Some(at):
            match at.get(name):
                case Some(i):
                    if i < df.names.len() and df.names[i] == name:
                        return i
                case None:
                    pass
        case None:
            pass
    return __df_scan(df.names, name)

def __df_find(df: DataFrame, name: str) -> int:
    """The position of the first column of a name, or -1: a scan for a
    frame of fewer than 64 columns, the lookup table for a wider one.

    df: the frame.
    name: the name looked for.
    returns: the position, or -1.
    """
    if df.names.len() < 64:
        return __df_scan(df.names, name)
    return __df_find_slow(df, name)

def __df_col(df: DataFrame, name: str) -> Column throws ValueError:
    """A column by name, at the view's rows.

    df: the frame.
    name: the column.
    returns: the column.
    throws ValueError: no such column.
    """
    match df.column(name):
        case Some(c):
            return c
        case None:
            raise ValueError("no column " + name)

def __df_cols(df: DataFrame, names: list[str]) -> list[Column] throws ValueError:
    """Columns by name, at the view's rows (one name lookup table for
    them all).

    df: the frame.
    names: the columns.
    returns: the columns, in order.
    throws ValueError: no such column.
    """
    var at: dict[str, int] = {}
    for i in range(df.names.len()):
        if not at.contains(df.names[i]):
            at[df.names[i]] = i
    var out: list[Column] = []
    for n in names:
        match at.get(n):
            case Some(i):
                out.append(__vcol(df, i))
            case None:
                raise ValueError("no column " + n)
    return out

def __df_levels(xs: list[str]) -> list[str]:
    """The distinct values in order of appearance.

    xs: the values.
    returns: the levels.
    """
    var seen: set[str] = set()
    var out: list[str] = []
    for x in xs:
        if not seen.contains(x):
            seen.add(x)
            out.append(x)
    return out

def __df_where(v: list[float], g: list[str], level: str) -> list[float]:
    """The values of one group.

    v: the values.
    g: each value's group.
    level: the group.
    returns: its values, in order.
    """
    var out: list[float] = []
    for i in range(v.len()):
        if g[i] == level:
            out.append(v[i])
    return out

def __df_str_col(xs: list[str]) -> Column:
    """A str column.

    xs: the cells.
    returns: the column.
    """
    return Column("str", [], [], xs.clone(), [])

def __df_float_col(xs: list[float]) -> Column:
    """A float column.

    xs: the cells.
    returns: the column.
    """
    return Column("float", [], xs.clone(), [], [])

def __df_int_col(xs: list[int]) -> Column:
    """An int column.

    xs: the cells.
    returns: the column.
    """
    return Column("int", xs.clone(), [], [], [])

def __df_order(ps: list[float]) -> list[int]:
    """The indices ordering values ascending, NaN last (stable).

    ps: the values.
    returns: the permutation.
    """
    var key: list[float] = []
    for p in ps:
        if isnan(p):
            key.append(inf)
        else:
            key.append(p)
    var idx: list[int] = []
    for i in range(key.len()):
        idx.append(i)
    # insertion sort: tables of features are modest
    for i in range(1, idx.len()):
        var j = i
        while j > 0 and key[idx[j - 1]] > key[idx[j]]:
            var t = idx[j]
            idx[j] = idx[j - 1]
            idx[j - 1] = t
            j = j - 1
    return idx

def __df_table(df: DataFrame, a: str, b: str) -> list[list[int]] throws ValueError:
    """The contingency table of two categorical columns (levels in order
    of appearance; rows: a, columns: b).

    df: the frame.
    a, b: the columns.
    returns: the counts.
    throws ValueError: a missing column.
    """
    var xa = __df_col(df, a).texts()
    var xb = __df_col(df, b).texts()
    var la = __df_levels(xa)
    var lb = __df_levels(xb)
    var ia: dict[str, int] = {}
    for k in range(la.len()):
        ia[la[k]] = k
    var ib: dict[str, int] = {}
    for k in range(lb.len()):
        ib[lb[k]] = k
    var t: list[list[int]] = []
    for i in range(la.len()):
        var row: list[int] = []
        for j in range(lb.len()):
            row.append(0)
        t.append(row)
    for i in range(xa.len()):
        t[ia[xa[i]]][ib[xb[i]]] = t[ia[xa[i]]][ib[xb[i]]] + 1
    return t

def __df_test_row(r: TestResult, est: str) -> DataFrame:
    """A test's result as a one-row frame.

    r: the result.
    est: the estimate column's name.
    returns: p, the estimate, lo, hi, method.
    """
    var names = ["p", est, "lo", "hi", "method"]
    var out = [
        __df_float_col([r.p]),
        __df_float_col([r.estimate]),
        __df_float_col([r.lo]),
        __df_float_col([r.hi]),
        __df_str_col([r.method]),
    ]
    var fr_ = DataFrame(names, out, 1)
    __df_attach(fr_)
    return fr_

def __df_rows(df: DataFrame, cols: list[str]) -> list[list[float]] throws ValueError:
    """The rows of some numeric columns (samples x features).

    df: the frame.
    cols: the columns.
    returns: one list per row.
    throws ValueError: a missing or non-numeric column.
    """
    var vs: list[list[float]] = []
    for c in __df_cols(df, cols):
        vs.append(c.floats())
    var out: list[list[float]] = []
    for i in range(df.height):
        var row: list[float] = []
        for v in vs:
            row.append(v[i])
        out.append(row)
    return out

def __df_with_all(
    df: DataFrame,
    names: list[str],
    cols: list[Column],
) -> DataFrame throws ValueError:
    """The frame (materialized at its view) with columns replaced by name,
    or appended when new.

    df: the frame.
    names: the columns' names.
    cols: the columns.
    returns: the new frame.
    throws ValueError: a column of the frame unreadable.
    """
    var outn: list[str] = []
    var outc: list[Column] = []
    var repl: dict[str, int] = {}
    for k in range(names.len()):
        repl[names[k]] = k
    var have: set[str] = set()
    for i in range(df.names.len()):
        var n = df.names[i]
        have.add(n)
        match repl.get(n):
            case Some(k):
                outc.append(cols[k].clone())
            case None:
                outc.append(__vcol(df, i))
        outn.append(n)
    for k in range(names.len()):
        if not have.contains(names[k]):
            outn.append(names[k])
            outc.append(cols[k].clone())
    var fr_ = DataFrame(outn, outc, df.height)
    __df_attach(fr_)
    return fr_

def read_df(
    path: str,
    only: list[str] = [],
    sep: str = ",",
    na_values: list[str] = NA_VALUES,
    header: bool = true,
) -> DataFrame throws IoError, ValueError:
    """Read a delimited file as pandas' `read_csv` does at its defaults:
    a header row, quoted fields (RFC 4180), each column's type inferred
    (int, float, bool, else str), the NA words missing. In the compiled
    modes the file is read in 8 MB blocks by tasks (pread) and parsed in
    chunks over the task pool, each chunk starting at a record.

    path: the file.
    only: the columns to read, in this order (empty: all, in file order).
    sep: the field separator, one ASCII character other than a quote or a line break ("\\t": pandas' read_table).
    na_values: the fields read as missing (pandas' default set; `[]`: none).
    header: whether the first record names the columns (false: they are "0", "1", ...).
    returns: the frame.
    throws IoError: the file cannot be read, or a str cell is not UTF-8.
    throws ValueError: a record has more fields than the header, a quote is left open at the end, `only` names no such column, or `sep` is not one such character.
    """
    var sb = __tab_sep(sep)
    if __native():
        return __read_df_native(path, only, sb, na_values, header)
    return __read_df_ref(read_file(path)?, only, sb, na_values, header)

def read_table(
    path: str,
    only: list[str] = [],
    na_values: list[str] = NA_VALUES,
    header: bool = true,
) -> DataFrame throws IoError, ValueError:
    """A tab-separated file: `read_df(path, sep="\\t")` (pandas' read_table).

    path: the file.
    only: the columns to read, in this order (empty: all).
    na_values: the fields read as missing.
    header: whether the first record names the columns.
    returns: the frame.
    throws IoError: as read_df.
    throws ValueError: as read_df.
    """
    return read_df(path, only, "\t", na_values, header)

def __tab_sep(sep: str) -> int throws ValueError:
    """A separator's byte.

    sep: the separator.
    returns: its byte.
    throws ValueError: not one ASCII character, or a quote or a line break.
    """
    if sep.byte_len() != 1:
        raise ValueError("read_df: sep is one ASCII character")
    var b = int(sep.byte(0))
    if b == 0 or b >= 128 or b == 34 or b == 10 or b == 13:
        raise ValueError("read_df: sep is one ASCII character other than a quote or a line break")
    return b

def __tab_names(first: list[str], header: bool) -> list[str]:
    """The column names: the header's fields, an empty one `Unnamed: i`,
    a repeated one `a.1`, `a.2`, a suffix taken by a name of the header
    passed over (pandas' rules); without a header "0", "1", ...

    first: the first record's fields.
    header: whether it is the header.
    returns: the names.
    """
    var names: list[str] = []
    if not header:
        for i in range(len(first)):
            names.append(str(i))
        return names
    for i in range(len(first)):
        names.append(first[i] if first[i] != "" else f"Unnamed: {i}")
    var counts: dict[str, int] = {}
    for i in range(len(names)):
        var old = names[i].clone()
        var col = old.clone()
        var cur = counts.get(col).unwrap_or(0)
        while cur > 0:
            counts[old] = cur + 1
            col = f"{old}.{cur}"
            if col in names:
                cur += 1
            else:
                cur = counts.get(col).unwrap_or(0)
        names[i] = col.clone()
        counts[col] = cur + 1
    return names

def __tab_keep(names: list[str], only: list[str]) -> list[int] throws ValueError:
    """The field numbers of the columns to read.

    names: the column names.
    only: the names asked for (empty: all).
    returns: their field numbers, in only's order (empty: all).
    throws ValueError: a name is not a column.
    """
    var keep: list[int] = []
    for name in only:
        var at = -1
        for i in range(len(names)):
            if at < 0 and names[i] == name:
                at = i
        if at < 0:
            raise ValueError("read_df: no column " + name)
        keep.append(at)
    return keep

# a column's fields so far (the flags of runtime.c's pat_df_tab_scan): every
# value an int, a number, a bool; some field missing; some field a value
TAB_INT = 1
TAB_FLOAT = 2
TAB_BOOL = 4
TAB_NA = 8
TAB_VAL = 16

def __tab_kind(fl: int, rows: int) -> str:
    """A column's type from its fields' flags: int (float when a field is
    missing), float, bool (str when a field is missing), str; float for
    a column of missing fields only, str for one without rows.

    fl: the flags.
    rows: the column's rows.
    returns: "int", "float", "bool" or "str".
    """
    if (fl & TAB_VAL) == 0:
        return "float" if rows > 0 else "str"
    var na = (fl & TAB_NA) != 0
    if (fl & TAB_INT) != 0:
        return "float" if na else "int"
    if (fl & TAB_FLOAT) != 0:
        return "float"
    if (fl & TAB_BOOL) != 0 and not na:
        return "bool"
    return "str"

def __tab_frame(names: list[str], keep: list[int], cols: own list[Column], h: int) -> DataFrame:
    """The frame of the columns read.

    names: every column's name.
    keep: the field numbers read (empty: all).
    cols: the columns, in keep's order.
    h: the rows.
    returns: the frame.
    """
    var out: list[str] = []
    if len(keep) > 0:
        for k in keep:
            out.append(names[k].clone())
    else:
        out = names.clone()
    var fr_ = DataFrame(out, move cols, h)
    __df_attach(fr_)
    return fr_

# the bytes a task reads at a time
TAB_READ_BLOCK = 8388608

def __tab_read_block(path: str, addr: int, b: (int, int)) -> int:
    """Read a block of the file into its place in the buffer.

    path: the file.
    addr: the buffer's address.
    b: the block's byte range.
    returns: 1 when the block holds a quote, 0 when not, -1 when it cannot be read whole.
    """
    unsafe:
        if __c_pat_df_tab_pread(path, addr + b[0], b[0], b[1] - b[0]) != b[1] - b[0]:
            return -1
        return __c_pat_df_tab_has_quote(addr, b[0], b[1])

def __tab_scan(cfg: int, addr: int, c: (int, int)) -> int:
    """Pass 1 over a chunk (C kernel).

    cfg: the settings' word.
    addr: the text's address.
    c: the chunk's byte range.
    returns: the chunk's word.
    """
    unsafe:
        return __c_pat_df_tab_scan(cfg, addr, c[0], c[1])

def __tab_build(cfg: int, part: int, addr: int, c: (int, int), base: int) -> int:
    """Pass 2 over a chunk: its cells into the columns (C kernel).

    cfg: the settings' word (its columns set).
    part: the chunk's word.
    addr: the text's address.
    c: the chunk's byte range.
    base: the chunk's first row.
    returns: base.
    """
    unsafe:
        __c_pat_df_tab_build(cfg, part, addr, c[0], c[1], base)
    return base

def __read_df_native(
    path: str,
    only: list[str],
    sep: int,
    na: list[str],
    header: bool,
) -> DataFrame throws IoError, ValueError:
    """read_df's compiled path: the file read into one buffer by tasks in
    8 MB blocks, cut into chunks at record starts (past a line break, or
    following the records from the start when the file holds a quote),
    each chunk tokenized twice by the C kernels (classify, then build).

    path: the file.
    only: the columns to read.
    sep: the separator's byte.
    na: the NA words.
    header: whether the first record is the header.
    returns: the frame.
    throws IoError: the file cannot be read, or a str cell is not UTF-8.
    throws ValueError: as read_df.
    """
    var size = file_size(path)?
    var buf: ptr[uint8] = null()
    var addr = 0
    unsafe:
        buf = alloc(size + 8)
        addr = buf.addr()
    var blocks: list[(int, int)] = []
    var at = 0
    while at < size or len(blocks) == 0:
        var stop = at + TAB_READ_BLOCK
        if stop > size:
            stop = size
        blocks.append((at, stop))
        at = stop
    var got = par_map(blocks, lambda b: __tab_read_block(path, addr, b))
    var quoted = 0
    for g in got:
        if g < 0:
            unsafe:
                buf.free()
            raise IoError(f"cannot read {path}")
        quoted = quoted | g
    var start = 0
    unsafe:
        if size >= 3 and buf[0] == uint8(239) and buf[1] == uint8(187) and buf[2] == uint8(191):
            start = 3
    var endp: ptr[int] = null()
    var hw = 0
    var end = 0
    unsafe:
        endp = alloc(1)
        hw = __c_pat_df_tab_first(sep, addr, start, size, endp)
        end = endp[0]
        endp.free()
    if end < 0:
        unsafe:
            buf.free()
        if end == -2:
            raise ValueError("read_df: a quote is left open at the end of the file")
        if end == -3:
            raise IoError(f"{path}: a field is not UTF-8")
        var fr_ = DataFrame([], [], 0)
        __df_attach(fr_)
        return fr_
    var first: list[str] = []
    unsafe:
        first = __from_addr(hw)
    var names = __tab_names(first, header)
    var lo = end if header else start
    var keep: list[int] = []
    try:
        keep = __tab_keep(names, only)
    except ValueError as e:
        unsafe:
            buf.free()
        raise e
    var keepw = 0
    if len(keep) > 0:
        keepw = dfc_box(keep)
    var cfg = 0
    var bw = 0
    unsafe:
        cfg = __c_pat_df_tab_cfg(sep, dfc_box(na), len(first), keepw)
        bw = __c_pat_df_list_new(105, 0)
        var approx = (size - lo) / 48
        if approx < 65536:
            approx = 65536
        __c_pat_df_tab_bounds(sep + 256 * quoted, addr, lo, size, approx, bw)
    var bounds: list[int] = []
    unsafe:
        bounds = __from_addr(bw)
    var chunks: list[(int, int)] = []
    for k in range(len(bounds) - 1):
        if bounds[k + 1] > bounds[k]:
            chunks.append((bounds[k], bounds[k + 1]))
    var parts = par_map(chunks, lambda c: __tab_scan(cfg, addr, c))
    var ncols = len(keep) if len(keep) > 0 else len(first)
    var h = 0
    var problem = ""
    for p in parts:
        var e = 0
        unsafe:
            e = __c_pat_df_tab_err(p)
            if e > 0 and problem == "":
                problem = f"read_df: record {h + __c_pat_df_tab_err_row(p) + 1} has {e} fields, the header has {len(first)}"
            if e == -2 and problem == "":
                problem = "read_df: a quote is left open at the end of the file"
            h += __c_pat_df_tab_nrows(p)
    if problem != "":
        unsafe:
            for p in parts:
                __c_pat_df_tab_free(p)
            __c_pat_df_tab_cfg_free(cfg)
            buf.free()
        raise ValueError(problem)
    var kinds: list[str] = []
    var codes: list[int] = []
    for j in range(ncols):
        var all7 = 7
        var anyf = 0
        for p in parts:
            unsafe:
                var f = __c_pat_df_tab_flags(p, j)
                all7 = all7 & f
                anyf = anyf | f
        var kind = __tab_kind((all7 & 7) | (anyf & 24), h)
        kinds.append(kind)
        codes.append(dfc_kind(kind))
    # a table whose cells pass 1 kept (numbers, bools) needs its text no more
    var codesw = dfc_box(codes)
    var text = false
    for p in parts:
        unsafe:
            text = text or __c_pat_df_tab_needs_text(cfg, p, codesw) != 0
    if not text:
        unsafe:
            buf.free()
    var outs: list[int] = []
    for j in range(ncols):
        unsafe:
            outs.append(__c_pat_df_list_new_nz(codes[j], h))
    var bases: list[int] = []
    var acc = 0
    for p in parts:
        bases.append(acc)
        unsafe:
            acc += __c_pat_df_tab_nrows(p)
    unsafe:
        __c_pat_df_tab_cfg_cols(cfg, codesw, dfc_box(outs))
    var idx: list[int] = []
    for k in range(len(parts)):
        idx.append(k)
    par_map(idx, lambda k: __tab_build(cfg, parts[k], addr, chunks[k], bases[k]))
    var bad = false
    unsafe:
        for p in parts:
            bad = bad or __c_pat_df_tab_err(p) == -3
            __c_pat_df_tab_free(p)
        __c_pat_df_tab_cfg_free(cfg)
        if text:
            buf.free()
    var cols: list[Column] = []
    for j in range(ncols):
        cols.append(dfc_col_from_box(kinds[j], outs[j]))
    if bad:
        raise IoError(f"{path}: a field is not UTF-8")
    return __tab_frame(names, keep, move cols, h)

# ----- read_df's reference path (the interpreter's) -----

def __tab_field_end(text: str, p: int, hi: int, sep: int) -> int:
    """The end of an unquoted field: the first separator, \\n or \\r from p, or hi.

    text: the text.
    p: the field's first byte.
    hi: the end of the text read.
    sep: the separator's byte.
    returns: the end.
    """
    var q = p
    while q < hi:
        var c = int(text.byte(q))
        if c == sep or c == 10 or c == 13:
            return q
        q += 1
    return hi

def __tab_blank(c: int, sep: int) -> bool:
    """Whether a byte is a blank of a blank line (a space or a tab other than the separator).

    c: the byte.
    sep: the separator's byte.
    returns: whether it is.
    """
    return (c == 32 or c == 9) and c != sep

def __tab_records(text: str, lo: int, hi: int, sep: int) -> list[list[str]] throws ValueError:
    """The records of text[lo:hi], as runtime.c's tab_record splits them
    (pandas' tokenizer): blank lines passed over, quoted fields unquoted.

    text: the text.
    lo: the first byte.
    hi: past the last.
    sep: the separator's byte.
    returns: the records' fields.
    throws ValueError: a quote is left open at the end.
    """
    var out: list[list[str]] = []
    var p = lo
    while p < hi:
        var c = int(text.byte(p))
        if c == 10:
            p += 1
            continue
        if c == 13:
            p += 1
            if p < hi and text.byte(p) == uint8(10):
                p += 1
            continue
        if __tab_blank(c, sep):
            var q = p
            while q < hi and __tab_blank(int(text.byte(q)), sep):
                q += 1
            if q == hi or text.byte(q) == uint8(10) or text.byte(q) == uint8(13):
                if q < hi and text.byte(q) == uint8(13):
                    q += 1
                    if q < hi and text.byte(q) == uint8(10):
                        q += 1
                elif q < hi:
                    q += 1
                p = q
                continue
        var rec: list[str] = []
        while true:
            var q = p
            var f = ""
            if p < hi and text.byte(p) == uint8(34):
                p += 1
                while true:
                    var at = text.find_from("\"", p)
                    if at < 0 or at >= hi:
                        raise ValueError("read_df: a quote is left open at the end of the file")
                    f += text.byte_slice(p, at)
                    if at + 1 < hi and text.byte(at + 1) == uint8(34):
                        f += "\""
                        p = at + 2
                        continue
                    p = at + 1
                    break
                q = __tab_field_end(text, p, hi, sep)
                f += text.byte_slice(p, q)
            else:
                q = __tab_field_end(text, p, hi, sep)
                f = text.byte_slice(p, q)
            rec.append(f)
            if q >= hi:
                p = hi
                break
            var d = int(text.byte(q))
            if d == sep:
                p = q + 1
                if p >= hi:
                    rec.append("")
                    break
                continue
            q += 1
            if d == 13 and q < hi and text.byte(q) == uint8(10):
                q += 1
            p = q
            break
        out.append(rec)
    return out

def __tab_trim(s: str) -> str:
    """A field without the blanks around it (space, \\t, \\n, \\r, \\f, \\v).

    s: the field.
    returns: the trimmed field.
    """
    var a = 0
    var b = s.byte_len()
    while a < b and __tab_space(int(s.byte(a))):
        a += 1
    while b > a and __tab_space(int(s.byte(b - 1))):
        b -= 1
    return s.byte_slice(a, b)

def __tab_space(c: int) -> bool:
    """Whether a byte is a blank a number may have around it.

    c: the byte.
    returns: whether it is.
    """
    return c == 32 or c == 9 or c == 10 or c == 13 or c == 12 or c == 11

def __tab_int(s: str) -> int:
    """Whether a trimmed field is an int: 1 within int's range, 2 beyond it, 0 not digits.

    s: the field, trimmed.
    returns: 0, 1 or 2.
    """
    var n = s.byte_len()
    var i = 0
    var neg = false
    if n > 0 and (s.byte(0) == uint8(43) or s.byte(0) == uint8(45)):
        neg = s.byte(0) == uint8(45)
        i = 1
    if i == n:
        return 0
    for k in range(i, n):
        if s.byte(k) < uint8(48) or s.byte(k) > uint8(57):
            return 0
    while i < n - 1 and s.byte(i) == uint8(48):
        i += 1
    var digits = s.byte_slice(i, n)
    if digits.byte_len() < 19:
        return 1
    if digits.byte_len() > 19:
        return 2
    var top = "9223372036854775808" if neg else "9223372036854775807"
    return 1 if digits <= top else 2

def __tab_int_value(s: str) -> int:
    """The value of a trimmed field __tab_int finds an int.

    s: the field, trimmed.
    returns: its value.
    """
    if s.byte_len() > 0 and s.byte(0) == uint8(45):
        var v = 0
        for k in range(1, s.byte_len()):
            v = v * 10 - (int(s.byte(k)) - 48)
        return v
    var v = 0
    for k in range(s.byte_len()):
        var c = int(s.byte(k))
        if c != 43:
            v = v * 10 + (c - 48)
    return v

def __tab_bool(s: str) -> int:
    """A bool field: 1 for true, 0 for false in any case (no blank around), -1 for another.

    s: the field.
    returns: 1, 0 or -1.
    """
    var l = s.lower()
    if l == "true":
        return 1
    if l == "false":
        return 0
    return -1

def __tab_classify(fl: int, v: str, na: dict[str, bool]) -> int:
    """A column's flags after one more field (runtime.c's tab_classify).

    fl: the flags so far.
    v: the field.
    na: the NA words.
    returns: the flags.
    """
    if na.get(v).is_some():
        return fl | TAB_NA
    var f = fl | TAB_VAL
    if (f & 7) == 0:
        return f
    var w = __tab_trim(v)
    var r = __tab_int(w)
    if r == 1:
        return f & ~TAB_BOOL
    if r == 2:
        return f & ~7
    if __parse_float(w).is_some():
        return f & ~(TAB_INT | TAB_BOOL)
    if __tab_bool(v) >= 0:
        return f & ~(TAB_INT | TAB_FLOAT)
    return f & ~7

def __read_df_ref(
    text: str,
    only: list[str],
    sep: int,
    na: list[str],
    header: bool,
) -> DataFrame throws ValueError:
    """read_df's reference path: the records, then each column's type and cells.

    text: the file's text.
    only: the columns to read.
    sep: the separator's byte.
    na: the NA words.
    header: whether the first record is the header.
    returns: the frame.
    throws ValueError: as read_df.
    """
    var n = text.byte_len()
    var start = 0
    if (
        n >= 3
        and text.byte(0) == uint8(239)
        and text.byte(1) == uint8(187)
        and text.byte(2) == uint8(191)
    ):
        start = 3
    var recs = __tab_records(text, start, n, sep)
    if len(recs) == 0:
        var fr_ = DataFrame([], [], 0)
        __df_attach(fr_)
        return fr_
    var first = recs[0].clone()
    var names = __tab_names(first, header)
    var keep = __tab_keep(names, only)
    var r0 = 1 if header else 0
    var ncols = len(first)
    for r in range(r0, len(recs)):
        if len(recs[r]) > ncols:
            raise ValueError(
                f"read_df: record {r - r0 + 1} has {len(recs[r])} fields, the header has {ncols}",
            )
    var nas: dict[str, bool] = {}
    for w in na:
        nas[w] = true
    var src = keep.clone()
    if len(src) == 0:
        for j in range(ncols):
            src.append(j)
    var h = len(recs) - r0
    var cols: list[Column] = []
    for j in src:
        var fl = 7
        for r in range(r0, len(recs)):
            if j < len(recs[r]):
                fl = __tab_classify(fl, recs[r][j], nas)
            else:
                fl = fl | TAB_NA
        var kind = __tab_kind(fl, h)
        var xi: list[int] = []
        var xf: list[float] = []
        var xs: list[str] = []
        var xb: list[bool] = []
        for r in range(r0, len(recs)):
            var v = ""
            var miss = true
            if j < len(recs[r]):
                v = recs[r][j]
                miss = nas.get(v).is_some()
            if kind == "int":
                xi.append(__tab_int_value(__tab_trim(v)))
            elif kind == "float":
                xf.append(float("nan") if miss else __parse_float(__tab_trim(v)).unwrap())
            elif kind == "bool":
                xb.append(__tab_bool(v) == 1)
            else:
                xs.append("" if miss else v.clone())
        cols.append(Column(kind, xi, xf, xs, xb))
    return __tab_frame(names, keep, move cols, h)

def dfc_col_from_box(kind: str, ow: int) -> Column:
    """A kernel output box word as a column of the given kind.

    kind: "int", "float", "str" or "bool".
    ow: the output list's box word.
    returns: the column.
    """
    var xi: list[int] = []
    var xf: list[float] = []
    var xs: list[str] = []
    var xb: list[bool] = []
    unsafe:
        if kind == "int":
            xi = __from_addr(ow)
        elif kind == "float":
            xf = __from_addr(ow)
        elif kind == "str":
            xs = __from_addr(ow)
        else:
            xb = __from_addr(ow)
    if kind == "int":
        return Column("int", xi, [], [], [])
    if kind == "float":
        return Column("float", [], xf, [], [])
    if kind == "str":
        return Column("str", [], [], xs, [])
    return Column("bool", [], [], [], xb)

def write_df(df: DataFrame, path: str) -> none throws IoError:
    """Write the frame as a CSV file with a header row: separated by
    tabs when the path ends in `.tsv` or `.tab`, by commas otherwise; a
    NaN cell as an empty field (pandas' `to_csv`, which read_df reads
    back as NaN).

    df: the frame.
    path: the file.
    throws IoError: the file cannot be written.
    """
    var rows: list[list[str]] = []
    rows.append(df.names.clone())
    var sv = __sorted_view(df)
    var vcs: list[Column] = []
    for i in range(sv.names.len()):
        if __native():
            vcs.append(__vcol_raw(sv, i))
        else:
            vcs.append(sv.cols[i].clone())
    for r in range(df.height):
        var row: list[str] = []
        for i in range(vcs.len()):
            if vcs[i].kind == "float" and isnan(vcs[i].flts[r]):
                row.append("")
            else:
                row.append(vcs[i].cell(r))
        rows.append(row)
    var sep = ','
    if path.ends_with(".tsv") or path.ends_with(".tab"):
        sep = '\t'
    write_csv(path, rows, sep)?

# ----- evaluation -----

def __eval(df: DataFrame, e: DfExpr) -> Column throws ValueError:
    """Evaluate an expression against a frame, in row context.

    df: the frame.
    e: the expression.
    returns: the resulting column.
    throws ValueError: no such column, a type mismatch, or an aggregation
        outside agg.
    """
    if e.kind == "col":
        var c = df.column(e.name)
        match c:
            case Some(col):
                return col.clone()
            case None:
                raise ValueError("no column " + e.name)
    if e.kind == "lit":
        return __lit_col(df.height, e.lit.unwrap())
    if e.kind == "alias":
        return __eval(df, e.left.unwrap())
    if e.kind == "agg":
        raise ValueError("an aggregation needs agg(): " + e.name)
    return __eval_bin(df, e)

def __eval_bin(df: DataFrame, e: DfExpr) -> Column throws ValueError:
    """Evaluate a binary node; a literal side stays scalar.

    df: the frame.
    e: the "bin" node.
    returns: the resulting column.
    throws ValueError: a type mismatch.
    """
    var l = e.left.unwrap()
    var r = e.right.unwrap()
    if l.kind == "lit":
        return __scalar_bin(e.name, l.lit.unwrap(), __eval(df, r), true)
    if r.kind == "lit":
        return __scalar_bin(e.name, r.lit.unwrap(), __eval(df, l), false)
    return __col_bin(e.name, __eval(df, l), __eval(df, r))

def __eval_r(df: DataFrame, e: DfExpr, lo: int, hi: int) -> Column throws ValueError:
    """Evaluate an expression over the rows [lo, hi) without copying the
    whole frame; only the referenced columns are sliced.

    df: the frame.
    e: the expression.
    lo: the first row.
    hi: one past the last row.
    returns: the resulting column of length hi - lo.
    throws ValueError: no such column, a type mismatch, or an aggregation
        outside agg.
    """
    if e.kind == "col":
        # df.cols[i] shares the column box (no deep clone, unlike
        # df.column()); only the chunk is copied by slice
        var i = 0
        while i < df.names.len():
            if df.names[i] == e.name:
                return df.cols[i].slice(lo, hi)
            i += 1
        raise ValueError("no column " + e.name)
    if e.kind == "lit":
        return __lit_col(hi - lo, e.lit.unwrap())
    if e.kind == "alias":
        return __eval_r(df, e.left.unwrap(), lo, hi)
    if e.kind == "agg":
        raise ValueError("an aggregation needs agg(): " + e.name)
    return __eval_bin_r(df, e, lo, hi)

def __eval_bin_r(df: DataFrame, e: DfExpr, lo: int, hi: int) -> Column throws ValueError:
    """Evaluate a binary node over [lo, hi); a literal side stays scalar.

    df: the frame.
    e: the "bin" node.
    lo: the first row.
    hi: one past the last row.
    returns: the resulting column.
    throws ValueError: a type mismatch.
    """
    var l = e.left.unwrap()
    var r = e.right.unwrap()
    if l.kind == "lit":
        return __scalar_bin(e.name, l.lit.unwrap(), __eval_r(df, r, lo, hi), true)
    if r.kind == "lit":
        return __scalar_bin(e.name, r.lit.unwrap(), __eval_r(df, l, lo, hi), false)
    return __col_bin(e.name, __eval_r(df, l, lo, hi), __eval_r(df, r, lo, hi))

def __eval_r_list(
    df: DataFrame,
    exprs: list[DfExpr],
    lo: int,
    hi: int,
) -> list[Column] throws ValueError:
    """Evaluate each expression over the rows [lo, hi).

    df: the frame.
    exprs: the expressions.
    lo: the first row.
    hi: one past the last row.
    returns: one column per expression, each of length hi - lo.
    throws ValueError: an expression fails.
    """
    var out: list[Column] = []
    for e in exprs:
        out.append(__eval_r(df, e, lo, hi))
    return out

extern "C":
    fn __c_pat_df_list_new(kind: int, n: int) -> int
    fn __c_pat_df_binop(pk: int, la: int, lb: int, ow: int, n: int)
    fn __c_pat_df_scalar(pk: int, la: int, si: int, sf: float, ow: int, n: int)
    fn __c_pat_df_select(mw: int, ow: int, n: int, base: int) -> int
    fn __c_pat_df_gather(k: int, sw: int, iw: int, ow: int, n: int)
    fn __c_pat_df_gather_into(k: int, sw: int, iw: int, ow: int, lo: int, hi: int) -> int
    fn __c_pat_df_sort_idx(k: int, kw: int, ow: int, n: int, desc: int)
    fn __c_pat_df_tab_cfg(sep: int, naw: int, ncols_all: int, keepw: int) -> int
    fn __c_pat_df_tab_cfg_free(cw: int)
    fn __c_pat_df_tab_first(sep: int, tp: int, lo: int, hi: int, end: ptr[int]) -> int
    fn __c_pat_df_tab_bounds(sepq: int, tp: int, lo: int, hi: int, approx: int, ow: int)
    fn __c_pat_df_tab_scan(cw: int, tp: int, lo: int, hi: int) -> int
    fn __c_pat_df_tab_nrows(kw: int) -> int
    fn __c_pat_df_tab_flags(kw: int, j: int) -> int
    fn __c_pat_df_tab_err(kw: int) -> int
    fn __c_pat_df_tab_err_row(kw: int) -> int
    fn __c_pat_df_tab_free(kw: int)
    fn __c_pat_df_tab_build(cw: int, kw: int, tp: int, lo: int, hi: int, base: int)
    fn __c_pat_df_tab_cfg_cols(cw: int, kindsw: int, outsw: int)
    fn __c_pat_df_tab_needs_text(cw: int, kw: int, kindsw: int) -> int
    fn __c_pat_df_tab_pread(path: str, buf: int, at: int, n: int) -> int
    fn __c_pat_df_tab_has_quote(tp: int, lo: int, hi: int) -> int
    fn __c_pat_df_concat(ow: int, partsw: int, nparts: int)
    fn __c_pat_df_gids(k: int, kw: int, gw: int) -> int
    fn __c_pat_df_gids_local(k: int, kw: int, selw: int, lo: int, hi: int, gw: int) -> int
    fn __c_pat_df_gids_merge(hw: int, cw: int, gw: int, selw: int) -> int
    fn __c_pat_df_group_flat(gw: int, ng: int, selw: int) -> int
    fn __c_pat_df_firsts(bw: int, ng: int) -> int
    fn __c_pat_df_agg_groups(aw: int, bw: int, ng: int, packed: int, glo: int, ghi: int) -> int
    fn __c_pat_df_list_concat(pw: int) -> int
    fn __c_pat_df_sort_range(k: int, kw: int, lo: int, n: int, desc: int) -> int
    fn __c_pat_df_merge(pk: int, partsw: int, kw: int, ow: int, n: int, desc: int)
    fn __c_pat_df_join_build(k: int, rw: int) -> int
    fn __c_pat_df_join_probe(hpack: int, lw: int, lo: int, hi: int) -> int
    fn __c_pat_df_join_free(h: int)
    fn __c_pat_df_merge2(pk: int, aw: int, bw: int, kw: int, desc: int) -> int
    fn __c_pat_df_share_col(w: int) -> int
    fn __c_pat_df_share_cols(cw: int) -> int
    fn __c_pat_df_compose(sw: int, iw: int) -> int
    fn __c_pat_df_compose_into(sw: int, iw: int, ow: int, lo: int, hi: int) -> int
    fn __c_pat_df_list_new_nz(kind: int, n: int) -> int
    fn __c_pat_df_topk(k: int, kw: int, kk: int, desc: int) -> int
    fn __c_pat_df_reverse(iw: int) -> int
    fn __c_pat_retain(w: int) -> int

def dfc_box[T](xs: list[T]) -> int:
    """A list's box word, for the C kernels (compiled modes only).

    xs: the list.
    returns: its box address as an int.
    """
    unsafe:
        return __addr(xs)

def dfc_kind(k: str) -> int:
    """A column kind as the runtime's storage-kind byte.

    k: "int", "float", "str" or "bool".
    returns: 'i' (105), 'f' (102), 'b' (98) or 'o' (111).
    """
    return match k:
        case "int": 105
        case "float": 102
        case "bool": 111
        case _: 98

def dfc_op(op: str) -> int:
    """An operator name as the C kernels' op code.

    op: one of + - * / % < <= > >= == != & |.
    returns: 1..13 (DF_ADD..DF_OR in runtime.c).
    """
    return match op:
        case "+": 1
        case "-": 2
        case "*": 3
        case "/": 4
        case "%": 5
        case "<": 6
        case "<=": 7
        case ">": 8
        case ">=": 9
        case "==": 10
        case "!=": 11
        case "&": 12
        case _: 13

def dfc_col_box(c: Column) -> int:
    """The box word of a column's active list (compiled modes only).

    c: the column.
    returns: the box word of its ints, flts, strs or bools list.
    """
    if c.kind == "int":
        return dfc_box(c.ints)
    if c.kind == "float":
        return dfc_box(c.flts)
    if c.kind == "str":
        return dfc_box(c.strs)
    return dfc_box(c.bools)

def dfc_from_box(ko: str, ow: int) -> Column:
    """A kernel output box word as a column of the result kind.

    ko: the result kind ("int", "float" or "bool").
    ow: the output list's box word.
    returns: the column.
    """
    if ko == "int":
        var xs: list[int] = __from_addr(ow)
        return Column("int", xs, [], [], [])
    if ko == "float":
        var xs: list[float] = __from_addr(ow)
        return Column("float", [], xs, [], [])
    var xs: list[bool] = __from_addr(ow)
    return Column("bool", [], [], [], xs)

def dfc_bool_op(op: str) -> bool:
    """Is the operator one a bool column accepts (& | == !=)?

    op: the operator.
    returns: true for the bool operators.
    """
    return op == "&" or op == "|" or op == "==" or op == "!="

def dfc_col_bin(op: str, l: Column, r: Column) -> Column:
    """The C-kernel path of __col_bin (numeric and bool columns).

    op: the operator.
    l: the left column.
    r: the right column.
    returns: the result column.
    """
    var n = l.len()
    var ko = "bool"
    if l.kind != "bool" and not __is_cmp(op):
        if l.kind == "int" and r.kind == "int" and op != "/":
            ko = "int"
        else:
            ko = "float"
    var oc = dfc_kind(ko)
    var ow = 0
    unsafe:
        ow = __c_pat_df_list_new(oc, n)
        __c_pat_df_binop(
            dfc_op(op) + dfc_kind(l.kind) * 256 + dfc_kind(r.kind) * 65536 + oc * 16777216,
            dfc_col_box(l),
            dfc_col_box(r),
            ow,
            n,
        )
    return dfc_from_box(ko, ow)

def dfc_scalar_num(op: str, l: Lit, c: Column, lit_on_left: bool) -> Column:
    """The C-kernel path of a numeric scalar op.

    op: the operator.
    l: the literal (int or float).
    c: the column side.
    lit_on_left: the literal is the left side when true.
    returns: the result column.
    """
    var n = c.len()
    var int_result = l.kind == "int" and c.kind == "int"
    var ko = "bool"
    if not __is_cmp(op):
        if int_result and op != "/":
            ko = "int"
        else:
            ko = "float"
    var oc = dfc_kind(ko)
    var sf = l.f
    var sflt = 1
    if l.kind == "int":
        sf = float(l.i)
        sflt = 0
    var left = 0
    if lit_on_left:
        left = 1
    var ow = 0
    unsafe:
        ow = __c_pat_df_list_new(oc, n)
        __c_pat_df_scalar(
            dfc_op(op) + dfc_kind(c.kind) * 256 + oc * 65536 + left * 16777216 + sflt * 4294967296,
            dfc_col_box(c),
            l.i,
            sf,
            ow,
            n,
        )
    return dfc_from_box(ko, ow)

def dfc_scalar_bool(op: str, v: bool, c: Column, lit_on_left: bool) -> Column:
    """The C-kernel path of a bool scalar op.

    op: the operator (& | == !=).
    v: the literal.
    c: the bool column.
    lit_on_left: the literal is the left side when true.
    returns: the bool result column.
    """
    var n = c.len()
    var si = 0
    if v:
        si = 1
    var left = 0
    if lit_on_left:
        left = 1
    var ow = 0
    unsafe:
        ow = __c_pat_df_list_new(111, n)
        __c_pat_df_scalar(
            dfc_op(op) + 111 * 256 + 111 * 65536 + left * 16777216,
            dfc_col_box(c),
            si,
            0.0,
            ow,
            n,
        )
    var xs: list[bool] = __from_addr(ow)
    return Column("bool", [], [], [], xs)

def dfc_gather_into(c: Column, idx: list[int], ow: int, lo: int, hi: int) -> int:
    """Gather c's rows idx[lo..hi) into the preallocated list ow (C).

    c: the column.
    idx: the row indices.
    ow: the output list's box word, preallocated to idx.len().
    lo: the first position.
    hi: one past the last position.
    returns: 0.
    """
    unsafe:
        return __c_pat_df_gather_into(dfc_kind(c.kind), dfc_col_box(c), dfc_box(idx), ow, lo, hi)

def dfc_take(c: Column, idx: list[int]) -> Column:
    """The C-kernel gather path of Column.take.

    c: the column.
    idx: the row indices.
    returns: the gathered column.
    """
    var n = idx.len()
    var k = dfc_kind(c.kind)
    var ow = 0
    unsafe:
        ow = __c_pat_df_list_new_nz(k, n)
        if n >= 32768:
            # big gathers run chunked over the task pool
            var chunks = __chunk_ranges(n, __nchunks(n))
            if chunks.len() > 1:
                par_map(chunks, lambda ch: dfc_gather_into(c, idx, ow, ch[0], ch[1]))
            else:
                dfc_gather_into(c, idx, ow, 0, n)
        else:
            __c_pat_df_gather(k, dfc_col_box(c), dfc_box(idx), ow, n)
    if c.kind == "int":
        var xs: list[int] = __from_addr(ow)
        return Column("int", xs, [], [], [])
    if c.kind == "float":
        var xs: list[float] = __from_addr(ow)
        return Column("float", [], xs, [], [])
    if c.kind == "str":
        var xs: list[str] = __from_addr(ow)
        return Column("str", [], [], xs, [])
    var xs: list[bool] = __from_addr(ow)
    return Column("bool", [], [], [], xs)

def dfc_share(c: Column) -> Column:
    """A column shared, not copied (the C kernel retains the box), so
    two frames can hold the same column in O(1). Columns are never
    mutated in place after construction, so sharing is safe.

    c: the column.
    returns: the same column.
    """
    unsafe:
        var ow = __c_pat_df_share_col(__addr(c))
        var cc: Column = __from_addr(ow)
        return cc

def dfc_share_cols(cols: list[Column]) -> list[Column]:
    """A column list shared, not copied (one C call retaining each box).

    cols: the columns.
    returns: the same columns in a new list.
    """
    unsafe:
        var ow = __c_pat_df_share_cols(dfc_box(cols))
        var xs: list[Column] = __from_addr(ow)
        return xs

def dfc_share_i(xs: list[int]) -> list[int]:
    """An int list shared, not copied (one C retain of the box).

    xs: the list.
    returns: the same list, retained.
    """
    unsafe:
        var ow = __c_pat_retain(dfc_box(xs))
        var out: list[int] = __from_addr(ow)
        return out

def dfc_topk(key: Column, k: int, descending: bool) -> list[int]:
    """The k best key indices in sorted-head order (top-k, one C pass).

    key: the key column (int, float or bool).
    k: the count.
    descending: take the k largest when true.
    returns: the view-local indices.
    """
    var desc = 0
    if descending:
        desc = 1
    unsafe:
        var ow = __c_pat_df_topk(dfc_kind(key.kind), dfc_col_box(key), k, desc)
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_reverse(xs: list[int]) -> list[int]:
    """The reversed index list (descending sort = ascending + reversed).

    xs: the list.
    returns: the reversed list.
    """
    if __native():
        unsafe:
            var ow = __c_pat_df_reverse(dfc_box(xs))
            var out: list[int] = __from_addr(ow)
            return out
    return __reverse_i(xs)

def __reverse_i(xs: list[int]) -> list[int]:
    """The reversed list, in pat.

    xs: the list.
    returns: the reversed list.
    """
    var out: list[int] = []
    var i = xs.len()
    while i > 0:
        i -= 1
        out.append(xs[i])
    return out

def dfc_compose(sel: list[int], idx: list[int]) -> list[int]:
    """Compose two row selections (out[p] = sel[idx[p]]) in C.

    sel: the base selection.
    idx: the view-local indices.
    returns: the composed selection.
    """
    unsafe:
        var ow = __c_pat_df_compose(dfc_box(sel), dfc_box(idx))
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_compose_into(sel: list[int], idx: list[int], out: list[int], lo: int, hi: int) -> int:
    """Write out[lo..hi) = sel[idx[lo..hi)] in C (a compose's chunk).

    sel: the base selection.
    idx: the view-local indices.
    out: the output list, preallocated to idx.len().
    lo: the first position.
    hi: one past the last position.
    returns: 0.
    """
    unsafe:
        return __c_pat_df_compose_into(dfc_box(sel), dfc_box(idx), dfc_box(out), lo, hi)

def dfc_list_new_i_nz(n: int) -> list[int]:
    """An int list of length n whose items the kernels fully overwrite.

    n: the length.
    returns: the list (not zeroed — unlike dfc_list_new_i).
    """
    unsafe:
        var ow = __c_pat_df_list_new_nz(105, n)
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_list_new_i(n: int) -> list[int]:
    """An int list of length n, not zeroed, for the C kernels.

    The only caller is the group-id list, which the per-chunk gid kernels
    fully overwrite, so the zeroing of dfc_list_new_i_nz's calloc twin
    is skipped.

    n: the length.
    returns: the list.
    """
    unsafe:
        var ow = __c_pat_df_list_new_nz(105, n)
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_agg_op(op: str) -> int:
    """An aggregation name as the C kernels' op code.

    op: "sum", "mean", "count", "min" or "max".
    returns: 0..4 (AGG_SUM..AGG_MAX in runtime.c).
    """
    return match op:
        case "sum": 0
        case "mean": 1
        case "count": 2
        case "min": 3
        case _: 4

def dfc_gids(key: Column, row_gid: list[int]) -> int:
    """The C-kernel gid assignment: fill row_gid with a group id per row.

    key: the single key column.
    row_gid: the preallocated int list of the frame's height.
    returns: the group count.
    """
    unsafe:
        return __c_pat_df_gids(dfc_kind(key.kind), dfc_col_box(key), dfc_box(row_gid))

def dfc_group_flat(row_gid: list[int], ng: int, sel: list[int]) -> list[int]:
    """The group buffer from per-row gids (C kernel; the high-cardinality
    merge path). With a selection, the buffer stores storage rows.

    row_gid: the per-row group ids.
    ng: the group count.
    sel: the view's row selection, or empty for identity.
    returns: one int list of length ng+1+n: items[0..ng] are the group
        offsets, items[ng+1..] the row indices.
    """
    unsafe:
        var selw = 0
        if sel.len() > 0:
            selw = dfc_box(sel)
        var ow = __c_pat_df_group_flat(dfc_box(row_gid), ng, selw)
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_firsts(buf: list[int], ng: int) -> list[int]:
    """Each group's first row, from the group buffer.

    buf: the group buffer.
    ng: the group count.
    returns: ng row indices.
    """
    unsafe:
        var ow = __c_pat_df_firsts(dfc_box(buf), ng)
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_agg_groups(arg: Column, buf: list[int], ng: int, op: str, glo: int, ghi: int) -> int:
    """The C kernel aggregating arg over the groups [glo, ghi).

    arg: the argument column.
    buf: the group buffer.
    ng: the group count.
    op: the aggregation name.
    glo: the first group.
    ghi: one past the last group.
    returns: the result list's box word.
    """
    unsafe:
        return __c_pat_df_agg_groups(
            dfc_col_box(arg),
            dfc_box(buf),
            ng,
            dfc_kind(arg.kind) + dfc_agg_op(op) * 256,
            glo,
            ghi,
        )

def dfc_list_concat_i(parts: list[list[int]]) -> list[int]:
    """Concatenate int lists with the C kernel.

    parts: the lists, in order.
    returns: the concatenation.
    """
    unsafe:
        var ow = __c_pat_df_list_concat(dfc_box(parts))
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_list_concat_f(parts: list[list[float]]) -> list[float]:
    """Concatenate float lists with the C kernel.

    parts: the lists, in order.
    returns: the concatenation.
    """
    unsafe:
        var ow = __c_pat_df_list_concat(dfc_box(parts))
        var xs: list[float] = __from_addr(ow)
        return xs

def dfc_list_concat_s(parts: list[list[str]]) -> list[str]:
    """Concatenate str lists with the C kernel.

    parts: the lists, in order.
    returns: the concatenation.
    """
    unsafe:
        var ow = __c_pat_df_list_concat(dfc_box(parts))
        var xs: list[str] = __from_addr(ow)
        return xs

def dfc_sort_range(key: Column, lo: int, len: int, descending: bool) -> int:
    """The C kernel sorting key[lo..lo+len): global sorted indices.

    key: the key column (non-str).
    lo: the first row.
    len: the row count.
    descending: sort descending when true.
    returns: the result list's box word.
    """
    var d = 0
    if descending:
        d = 1
    unsafe:
        return __c_pat_df_sort_range(dfc_kind(key.kind), dfc_col_box(key), lo, len, d)

def dfc_merge(key: Column, parts: list[list[int]], n: int, descending: bool) -> list[int]:
    """The C k-way merge of sorted partial index lists.

    key: the key column (non-str).
    parts: the sorted global-index lists, in row order.
    n: the total row count.
    descending: merge descending when true.
    returns: the merged indices.
    """
    var d = 0
    if descending:
        d = 1
    var ow = 0
    unsafe:
        ow = __c_pat_df_list_new(105, n)
        __c_pat_df_merge(dfc_kind(key.kind) + d * 256, dfc_box(parts), dfc_col_box(key), ow, n, d)
        var xs: list[int] = __from_addr(ow)
        return xs

def dfc_join_build(rk: Column) -> int:
    """The C kernel building the right side's hash table.

    rk: the right key column.
    returns: the table's handle.
    """
    unsafe:
        return __c_pat_df_join_build(dfc_kind(rk.kind), dfc_col_box(rk))

def dfc_join_probe(h: int, lk: Column, lo: int, hi: int) -> int:
    """The C kernel probing the left rows [lo, hi) against the table.

    h: the table's handle.
    lk: the left key column.
    lo: the first left row.
    hi: one past the last left row.
    returns: a 2-element list's box word [lp, rp].
    """
    unsafe:
        return __c_pat_df_join_probe(h + dfc_kind(lk.kind) * 4294967296, dfc_col_box(lk), lo, hi)

def dfc_join_free(h: int):
    """Free the C join table.

    h: the table's handle.
    """
    unsafe:
        __c_pat_df_join_free(h)

def dfc_list_concat_b(parts: list[list[bool]]) -> list[bool]:
    """Concatenate bool lists with the C kernel.

    parts: the lists, in order.
    returns: the concatenation.
    """
    unsafe:
        var ow = __c_pat_df_list_concat(dfc_box(parts))
        var xs: list[bool] = __from_addr(ow)
        return xs

def dfc_col_concat(parts: list[Column]) -> Column:
    """Concatenate columns with the C list-concat kernel, one memcpy.

    parts: the columns, in order, same kind, non-empty.
    returns: the concatenation.
    """
    var kind = parts[0].kind
    if kind == "int":
        var ls: list[list[int]] = []
        for p in parts:
            unsafe:
                var xs: list[int] = __from_addr(__c_pat_df_share_col(dfc_col_box(p)))
                ls.append(xs)
        return Column("int", dfc_list_concat_i(ls), [], [], [])
    if kind == "float":
        var ls: list[list[float]] = []
        for p in parts:
            unsafe:
                var xs: list[float] = __from_addr(__c_pat_df_share_col(dfc_col_box(p)))
                ls.append(xs)
        return Column("float", [], dfc_list_concat_f(ls), [], [])
    if kind == "str":
        var ls: list[list[str]] = []
        for p in parts:
            unsafe:
                var xs: list[str] = __from_addr(__c_pat_df_share_col(dfc_col_box(p)))
                ls.append(xs)
        return Column("str", [], [], dfc_list_concat_s(ls), [])
    var ls: list[list[bool]] = []
    for p in parts:
        unsafe:
            var xs: list[bool] = __from_addr(__c_pat_df_share_col(dfc_col_box(p)))
            ls.append(xs)
    return Column("bool", [], [], [], dfc_list_concat_b(ls))

def dfc_merge2(key: Column, a: list[int], b: list[int], descending: bool) -> int:
    """The C kernel merging two sorted index lists.

    key: the key column (non-str).
    a: the first sorted global indices (earlier rows).
    b: the second.
    descending: merge descending when true.
    returns: the merged list's box word.
    """
    var d = 0
    if descending:
        d = 1
    unsafe:
        return __c_pat_df_merge2(
            dfc_kind(key.kind) + d * 256,
            dfc_box(a),
            dfc_box(b),
            dfc_col_box(key),
            d,
        )

def dfc_gids_local(key: Column, sel: list[int], lo: int, hi: int, row_gid: list[int]) -> int:
    """Per-chunk local gid assignment (C kernel, parallel over chunks).

    key: the single key column (full storage; sel maps view rows to it).
    sel: the view's row selection, or empty for identity.
    lo: the first view row.
    hi: one past the last view row.
    row_gid: the per-view-row gid list, filled at [lo, hi).
    returns: the local table's handle.
    """
    unsafe:
        var selw = 0
        if sel.len() > 0:
            selw = dfc_box(sel)
        return __c_pat_df_gids_local(
            dfc_kind(key.kind),
            dfc_col_box(key),
            selw,
            lo,
            hi,
            dfc_box(row_gid),
        )

def dfc_gids_merge(
    handles: list[int],
    chflat: list[int],
    row_gid: list[int],
    sel: list[int],
) -> list[list[int]]:
    """Merge the per-chunk tables and build the group buffer (C kernel).

    The kernel remaps nothing in place: pass 1 merges the chunk tables
    into global first-seen gids and counts rows per global group, pass 2
    scatters the rows into the group buffer - one read of row_gid instead
    of a remap plus a separate group_flat pass. With a selection, the
    buffer stores storage rows.

    handles: the chunk tables' handles, in row order.
    chflat: the interleaved (lo, hi) chunk ranges.
    row_gid: the per-row local gids, read by the kernel.
    sel: the view's row selection, or empty for identity.
    returns: [ [ngroups], buf ] where buf[0..ng] are the groups' start
        offsets and buf[ng+1 + t] the rows.
    """
    unsafe:
        var selw = 0
        if sel.len() > 0:
            selw = dfc_box(sel)
        var ow = __c_pat_df_gids_merge(dfc_box(handles), dfc_box(chflat), dfc_box(row_gid), selw)
        var xs: list[list[int]] = __from_addr(ow)
        return xs

def __col_bin(op: str, l: Column, r: Column) -> Column throws ValueError:
    """Elementwise binary op on two columns of the same length.

    op: the operator.
    l: the left column.
    r: the right column.
    returns: the result column.
    throws ValueError: the kinds do not combine, or the lengths differ.
    """
    var n = l.len()
    if r.len() != n:
        raise ValueError("columns of different lengths: " + str(n) + " and " + str(r.len()))
    if __native() and l.kind != "str" and r.kind != "str":
        if l.kind != "bool" or dfc_bool_op(op):
            return dfc_col_bin(op, l, r)
    if l.kind == "int" and r.kind == "int":
        return __int_int(op, l.ints, r.ints)
    if l.kind == "float" or r.kind == "float":
        if l.kind != "int" and l.kind != "float":
            raise ValueError("cannot apply " + op + " to " + l.kind + " and " + r.kind)
        if r.kind != "int" and r.kind != "float":
            raise ValueError("cannot apply " + op + " to " + l.kind + " and " + r.kind)
        return __num_flt(op, __as_floats(l), __as_floats(r))
    if l.kind == "str" and r.kind == "str":
        return __str_str(op, l.strs, r.strs)
    if l.kind == "bool" and r.kind == "bool":
        return __bool_bool(op, l.bools, r.bools)
    raise ValueError("cannot apply " + op + " to " + l.kind + " and " + r.kind)

def __scalar_bin(op: str, l: Lit, c: Column, lit_on_left: bool) -> Column throws ValueError:
    """A binary op with one literal side (broadcast, never materialized).

    op: the operator.
    l: the literal.
    c: the column side.
    lit_on_left: the literal is the left side when true.
    returns: the result column.
    throws ValueError: the kinds do not combine.
    """
    if __native():
        if l.kind == "int" and (c.kind == "int" or c.kind == "float"):
            return dfc_scalar_num(op, l, c, lit_on_left)
        if l.kind == "float" and (c.kind == "int" or c.kind == "float"):
            return dfc_scalar_num(op, l, c, lit_on_left)
        if l.kind == "bool" and c.kind == "bool" and dfc_bool_op(op):
            return dfc_scalar_bool(op, l.b, c, lit_on_left)
    if l.kind == "int" and (c.kind == "int" or c.kind == "float"):
        return __num_lit(op, float(l.i), c, lit_on_left, c.kind == "int")
    if l.kind == "float" and (c.kind == "int" or c.kind == "float"):
        return __num_lit(op, l.f, c, lit_on_left, c.kind == "int")
    if l.kind == "str" and c.kind == "str":
        return __str_lit(op, l.s, c.strs, lit_on_left)
    if l.kind == "bool" and c.kind == "bool":
        return __bool_lit(op, l.b, c.bools, lit_on_left)
    raise ValueError("cannot apply " + op + " to " + l.kind + " and " + c.kind)

def __as_floats(c: Column) -> list[float]:
    """A numeric column as floats.

    c: the column (int or float).
    returns: the floats.
    """
    if c.kind == "float":
        return c.flts.clone()
    return c.ints.map(lambda x: float(x))

def __is_cmp(op: str) -> bool:
    """Is the operator a comparison?

    op: the operator.
    returns: true for == != < <= > >=.
    """
    return op == "==" or op == "!=" or op == "<" or op == "<=" or op == ">" or op == ">="

def __int_int(op: str, a: list[int], b: list[int]) -> Column:
    """int op int, elementwise (float division, bool comparisons).

    op: the operator.
    a: the left.
    b: the right.
    returns: the result column.
    """
    var n = a.len()
    var ints: list[int] = []
    var flts: list[float] = []
    var bools: list[bool] = []
    var is_bool = __is_cmp(op)
    var is_div = op == "/"
    for i in range(n):
        var x = a[i]
        var y = b[i]
        if is_bool:
            bools.append(__cmp_int(op, x, y))
        elif is_div:
            flts.append(float(x) / float(y))
        else:
            ints.append(__int_op(op, x, y))
    if is_bool:
        return Column("bool", [], [], [], bools)
    if is_div:
        return Column("float", [], flts, [], [])
    return Column("int", ints, [], [], [])

def __num_flt(op: str, a: list[float], b: list[float]) -> Column:
    """float op float, elementwise.

    op: the operator.
    a: the left.
    b: the right.
    returns: the result column.
    """
    var n = a.len()
    var flts: list[float] = []
    var bools: list[bool] = []
    var is_bool = __is_cmp(op)
    for i in range(n):
        var x = a[i]
        var y = b[i]
        if is_bool:
            bools.append(__cmp_flt(op, x, y))
        else:
            flts.append(__flt_op(op, x, y))
    if is_bool:
        return Column("bool", [], [], [], bools)
    return Column("float", [], flts, [], [])

def __num_lit(op: str, v: float, c: Column, lit_on_left: bool, col_is_int: bool) -> Column:
    """A numeric column op a numeric literal.

    op: the operator.
    v: the literal as float.
    c: the column (int or float).
    lit_on_left: the literal is the left side when true.
    col_is_int: the column is int when true (int arithmetic unless the
        literal is fractional or the op is division or a comparison).
    returns: the result column.
    """
    var xs = __as_floats(c)
    var n = xs.len()
    var is_bool = __is_cmp(op)
    var keep_int = col_is_int and not is_bool and op != "/" and v == float(int(v))
    var ints: list[int] = []
    var flts: list[float] = []
    var bools: list[bool] = []
    for i in range(n):
        var y = xs[i]
        var x = v
        if not lit_on_left:
            x = y
            y = v
        if is_bool:
            bools.append(__cmp_flt(op, x, y))
        elif keep_int:
            ints.append(__int_op(op, int(x), int(y)))
        else:
            flts.append(__flt_op(op, x, y))
    if is_bool:
        return Column("bool", [], [], [], bools)
    if keep_int:
        return Column("int", ints, [], [], [])
    return Column("float", [], flts, [], [])

def __str_str(op: str, a: list[str], b: list[str]) -> Column:
    """str op str: + concatenates, comparisons compare.

    op: the operator.
    a: the left.
    b: the right.
    returns: the result column.
    """
    var n = a.len()
    if op == "+":
        var strs: list[str] = []
        for i in range(n):
            strs.append(a[i] + b[i])
        return Column("str", [], [], strs, [])
    var bools: list[bool] = []
    for i in range(n):
        bools.append(__cmp_str(op, a[i], b[i]))
    return Column("bool", [], [], [], bools)

def __str_lit(op: str, v: str, xs: list[str], lit_on_left: bool) -> Column:
    """A str column op a str literal.

    op: the operator.
    v: the literal.
    xs: the column.
    lit_on_left: the literal is the left side when true.
    returns: the result column.
    """
    var n = xs.len()
    if op == "+":
        var strs: list[str] = []
        for i in range(n):
            if lit_on_left:
                strs.append(v + xs[i])
            else:
                strs.append(xs[i] + v)
        return Column("str", [], [], strs, [])
    var bools: list[bool] = []
    for i in range(n):
        if lit_on_left:
            bools.append(__cmp_str(op, v, xs[i]))
        else:
            bools.append(__cmp_str(op, xs[i], v))
    return Column("bool", [], [], [], bools)

def __bool_bool(op: str, a: list[bool], b: list[bool]) -> Column:
    """bool op bool: & | == !=.

    op: the operator.
    a: the left.
    b: the right.
    returns: the result column.
    """
    var n = a.len()
    var out: list[bool] = []
    for i in range(n):
        out.append(__bool_op(op, a[i], b[i]))
    return Column("bool", [], [], [], out)

def __bool_lit(op: str, v: bool, xs: list[bool], lit_on_left: bool) -> Column:
    """A bool column op a bool literal.

    op: the operator.
    v: the literal.
    xs: the column.
    lit_on_left: the literal is the left side when true.
    returns: the result column.
    """
    var n = xs.len()
    var out: list[bool] = []
    for i in range(n):
        var x = v
        var y = xs[i]
        if not lit_on_left:
            x = y
            y = v
        out.append(__bool_op(op, x, y))
    return Column("bool", [], [], [], out)

def __bool_op(op: str, x: bool, y: bool) -> bool:
    """A bool binary op.

    op: the operator.
    x: the left.
    y: the right.
    returns: the result.
    """
    if op == "&":
        return x and y
    if op == "|":
        return x or y
    if op == "==":
        return x == y
    return x != y

def __int_op(op: str, x: int, y: int) -> int:
    """An int arithmetic op.

    op: the operator.
    x: the left.
    y: the right.
    returns: the result.
    """
    if op == "+":
        return x + y
    if op == "-":
        return x - y
    if op == "*":
        return x * y
    return x % y

def __flt_op(op: str, x: float, y: float) -> float:
    """A float arithmetic op.

    op: the operator.
    x: the left.
    y: the right.
    returns: the result.
    """
    if op == "+":
        return x + y
    if op == "-":
        return x - y
    if op == "*":
        return x * y
    return x / y

def __cmp_int(op: str, x: int, y: int) -> bool:
    """An int comparison.

    op: the operator.
    x: the left.
    y: the right.
    returns: the result.
    """
    if op == "==":
        return x == y
    if op == "!=":
        return x != y
    if op == "<":
        return x < y
    if op == "<=":
        return x <= y
    if op == ">":
        return x > y
    return x >= y

def __cmp_flt(op: str, x: float, y: float) -> bool:
    """A float comparison.

    op: the operator.
    x: the left.
    y: the right.
    returns: the result.
    """
    if op == "==":
        return x == y
    if op == "!=":
        return x != y
    if op == "<":
        return x < y
    if op == "<=":
        return x <= y
    if op == ">":
        return x > y
    return x >= y

def __cmp_str(op: str, x: str, y: str) -> bool:
    """A string comparison.

    op: the operator.
    x: the left.
    y: the right.
    returns: the result.
    """
    if op == "==":
        return x == y
    if op == "!=":
        return x != y
    if op == "<":
        return x < y
    if op == "<=":
        return x <= y
    if op == ">":
        return x > y
    return x >= y

# ----- frame plumbing -----

def __take_frame(df: DataFrame, idx: list[int]) -> DataFrame:
    """A materialized frame of the view's rows at the indices: each column
    is gathered through its row selection composed with idx.

    df: the frame.
    idx: the row indices, in the view's coordinates.
    returns: the new frame (no selection).
    """
    var sv = __sorted_view(df)
    var cols: list[Column] = []
    if __native() and sv.cols.len() > 1 and idx.len() >= 65536:
        # compose the selections once per column, then gather the columns
        # over the pool (memory-bound: one pass each)
        var sels2: list[list[int]] = []
        for i in range(sv.cols.len()):
            if sv.sels.len() > 0 and sv.sels[i].len() > 0:
                sels2.append(__compose(sv.sels[i], idx))
            else:
                sels2.append(dfc_share_i(idx))
        var idxs: list[int] = []
        for i in range(sv.cols.len()):
            idxs.append(i)
        cols = par_map(idxs, lambda i: sv.cols[i].take(sels2[i]))
    else:
        for i in range(sv.cols.len()):
            if __native() and sv.sels.len() > 0 and sv.sels[i].len() > 0:
                cols.append(sv.cols[i].take(__compose(sv.sels[i], idx)))
            else:
                cols.append(sv.cols[i].take(idx))
    var fr_ = DataFrame(sv.names.clone(), cols, idx.len(), index = __df_ix(sv.index))
    __df_attach(fr_)
    return fr_

def __has_sel(df: DataFrame) -> bool:
    """Whether any column has a row selection.

    df: the frame.
    returns: true when a verb recorded indices (late materialization).
    """
    if df.sels.len() == 0:
        return false
    for s in df.sels:
        if s.len() > 0:
            return true
    return false

def __vcol_raw(df: DataFrame, i: int) -> Column:
    """Column i at the view's rows, ignoring any pending sort: gathered
    through its selection when there is one, shared otherwise.

    df: the frame.
    i: the column index.
    returns: the view column.
    """
    if __native():
        if df.sels.len() > 0 and df.sels[i].len() > 0:
            return df.cols[i].take(df.sels[i])
        return dfc_share(df.cols[i])
    return df.cols[i].clone()

def __vcol(df: DataFrame, i: int) -> Column:
    """Column i at the view's rows: a pending sort is applied first, then
    the row selection gathers the column when there is one.

    df: the frame.
    i: the column index.
    returns: the view column.
    """
    if __native():
        if df.sort_by == "":
            return __vcol_raw(df, i)
        var sv = __sorted_view(df)
        return __vcol_raw(sv, i)
    return df.cols[i].clone()

def __share_frame(df: DataFrame) -> DataFrame:
    """A copy of the frame sharing the column and selection boxes.

    df: the frame.
    returns: the shared copy.
    """
    var sels2: list[list[int]] = []
    for s in df.sels:
        sels2.append(dfc_share_i(s))
    if __native():
        var fr_ = DataFrame(
            df.names.clone(),
            dfc_share_cols(df.cols),
            df.height,
            sels2,
            df.sort_by,
            df.sort_desc,
            index = __df_ix(df.index),
        )
        __df_attach(fr_)
        return fr_
    var cols: list[Column] = []
    for c in df.cols:
        cols.append(c.clone())
    var fr_ = DataFrame(
        df.names.clone(),
        cols,
        df.height,
        sels2,
        df.sort_by,
        df.sort_desc,
        index = __df_ix(df.index),
    )
    __df_attach(fr_)
    return fr_

def __sorted_view(df: DataFrame) -> DataFrame:
    """The frame with a pending sort applied: the permutation becomes the
    row selection (the columns are not gathered). Without a pending sort,
    a shared copy of the frame.

    df: the frame.
    returns: the frame in sorted view.
    """
    if df.sort_by == "" or not __native():
        return __share_frame(df)
    var bi = 0
    while bi < df.names.len() and df.names[bi] != df.sort_by:
        bi += 1
    var key = __vcol_raw(df, bi)
    var n = key.len()
    var k16 = __nchunks(n)
    if k16 > 16:
        k16 = 16
    var chunks = __chunk_ranges(n, k16)
    var idx: list[int] = []
    # ascending everywhere (ties by row index), reversed once when
    # descending: one ordering rule for the full sort and the top-k
    if key.kind != "str":
        if chunks.len() > 1:
            var words = par_map(chunks, lambda c: dfc_sort_range(key, c[0], c[1] - c[0], false))
            var cur: list[list[int]] = []
            for w in words:
                unsafe:
                    var xs: list[int] = __from_addr(w)
                    cur.append(xs)
            idx = dfc_merge(key, cur, n, false)
        else:
            var ow = dfc_sort_range(key, 0, n, false)
            unsafe:
                var xs: list[int] = __from_addr(ow)
                idx = xs
    elif chunks.len() > 1:
        var parts = par_map(chunks, lambda c: __sort_range(key, c[0], c[1], false))
        idx = __merge_sorted(parts, key, false)
    else:
        idx = __sort_indices(key, false)
    if df.sort_desc:
        idx = dfc_reverse(idx)
    var sels2 = __sels_after(df, idx)
    var fr_ = DataFrame(
        df.names.clone(),
        dfc_share_cols(df.cols),
        df.height,
        sels2,
        "",
        false,
        index = __df_ix(df.index),
    )
    __df_attach(fr_)
    return fr_

def __expr_cols(e: DfExpr, out: var list[str]) -> list[str]:
    """The column names an expression references, deduplicated.

    e: the expression.
    out: the names collected so far.
    returns: out plus e's column names.
    """
    if e.kind == "col":
        var found = false
        for n in out:
            if n == e.name:
                found = true
        if not found:
            out.append(e.name.clone())
        return out
    if e.kind == "lit":
        return out
    if e.left.is_some():
        out = __expr_cols(e.left.unwrap(), out)
    if e.right.is_some():
        out = __expr_cols(e.right.unwrap(), out)
    return out

def __agg_args_plain(exprs: list[DfExpr]) -> bool:
    """Whether every aggregation's argument is a plain column reference
    (so agg can run on the shared view without evaluating expressions).

    exprs: the aggregation expressions.
    returns: true when all the arguments are column references.
    """
    for e in exprs:
        var inner = e
        if e.kind == "alias":
            inner = e.left.unwrap()
        if inner.kind != "agg":
            return false
        if inner.left.is_none():
            return false
        if inner.left.unwrap().kind != "col":
            return false
    return true

def __view_keep(df: DataFrame, refs: list[str]) -> DataFrame:
    """The referenced columns of the sorted view, shared: nothing is
    gathered, the per-column selections stay on the frame for the agg
    kernels (which store storage rows in the group buffer).

    df: the frame.
    refs: the column names.
    returns: the shared view frame over those columns.
    """
    var sv = __sorted_view(df)
    var names: list[str] = []
    var cols: list[Column] = []
    var sels: list[list[int]] = []
    for r in refs:
        var i = 0
        while i < sv.names.len():
            if sv.names[i] == r:
                names.append(sv.names[i].clone())
                cols.append(dfc_share(sv.cols[i]))
                if sv.sels.len() == sv.cols.len():
                    sels.append(dfc_share_i(sv.sels[i]))
                else:
                    sels.append([])
            i += 1
    var fr_ = DataFrame(names, cols, sv.height, sels, "", false)
    __df_attach(fr_)
    return fr_

def __view_refs(df: DataFrame, refs: list[str]) -> DataFrame:
    """A frame of the referenced columns at the view's rows (the columns
    are gathered through their selections in compiled modes, shared when
    there is none).

    df: the frame.
    refs: the column names.
    returns: the view frame over those columns, without a selection.
    """
    var sv = __sorted_view(df)
    var names: list[str] = []
    var idxs: list[int] = []
    for r in refs:
        var i = 0
        while i < sv.names.len():
            if sv.names[i] == r:
                names.append(sv.names[i].clone())
                idxs.append(i)
            i += 1
    var cols: list[Column] = []
    if __native() and __has_sel(sv) and idxs.len() > 1 and sv.height >= 65536:
        # gather the referenced columns over the pool (one pass each)
        cols = par_map(idxs, lambda i: __vcol_raw(sv, i))
    else:
        for i in idxs:
            cols.append(__vcol_raw(sv, i))
    var fr_ = DataFrame(names, cols, sv.height)
    __df_attach(fr_)
    return fr_

def __eval_frame(df: DataFrame, refs: list[str]) -> DataFrame:
    """The frame an expression evaluates against: in compiled modes the
    referenced columns at the view's rows; in the interpreter a clone of
    the frame (it never carries a selection).

    df: the frame.
    refs: the column names the expression references.
    returns: the frame to evaluate on.
    """
    return __view_refs(df, refs)

def __compose(sel: list[int], idx: list[int]) -> list[int]:
    """Compose two row selections: out[p] = sel[idx[p]].

    sel: the base selection.
    idx: the view-local indices.
    returns: the composed selection.
    """
    if __native():
        if idx.len() >= 32768:
            # big selections compose chunked over the task pool
            var out = dfc_list_new_i_nz(idx.len())
            var chunks = __chunk_ranges(idx.len(), __nchunks(idx.len()))
            if chunks.len() > 1:
                par_map(chunks, lambda c: dfc_compose_into(sel, idx, out, c[0], c[1]))
                return out
            dfc_compose_into(sel, idx, out, 0, idx.len())
            return out
        return dfc_compose(sel, idx)
    var out: list[int] = []
    for p in idx:
        out.append(sel[p])
    return out

def __sels_after(df: DataFrame, idx: list[int]) -> list[list[int]]:
    """The per-column selections after applying view-local indices idx:
    column i keeps its base selection composed with idx, or idx itself
    when it had none (its base rows are the view's rows).

    df: the frame.
    idx: the view-local indices.
    returns: the new per-column selections.
    """
    var out: list[list[int]] = []
    # columns sharing one selection box (a join shares lp/rp across the
    # frame's columns) compose it once and share the result; the memo is
    # word -> position in seen_c (no list values in a dict: storing one
    # would copy the whole selection)
    var seen_w: list[int] = []
    var seen_c: list[list[int]] = []
    for i in range(df.cols.len()):
        if df.sels.len() > 0 and df.sels[i].len() > 0:
            var w = 0
            unsafe:
                w = dfc_box(df.sels[i])
            var ci = -1
            for j in range(seen_w.len()):
                if seen_w[j] == w:
                    ci = j
            if ci >= 0:
                out.append(dfc_share_i(seen_c[ci]))
            else:
                var c = __compose(df.sels[i], idx)
                out.append(dfc_share_i(c))
                seen_w.append(w)
                seen_c.append(c)
        else:
            out.append(dfc_share_i(idx))
    return out

def __lit_col(h: int, l: Lit) -> Column:
    """A literal broadcast to a column of a height.

    h: the height.
    l: the literal.
    returns: the column.
    """
    if l.kind == "int":
        var xs: list[int] = []
        for i in range(h):
            xs.append(l.i)
        return Column("int", xs, [], [], [])
    if l.kind == "float":
        var xs: list[float] = []
        for i in range(h):
            xs.append(l.f)
        return Column("float", [], xs, [], [])
    if l.kind == "str":
        var xs: list[str] = []
        for i in range(h):
            xs.append(l.s.clone())
        return Column("str", [], [], xs, [])
    var xs: list[bool] = []
    for i in range(h):
        xs.append(l.b)
    return Column("bool", [], [], [], xs)

def __expr_name(e: DfExpr) -> str:
    """An expression's default output name.

    e: the expression.
    returns: the alias, column or "expr" name.
    """
    if e.kind == "alias":
        return e.name
    if e.kind == "col":
        return e.name
    return "expr"

def __sort_indices(key: Column, descending: bool) -> list[int]:
    """The row indices sorting a key column.

    key: the key column.
    descending: sort descending when true.
    returns: the indices.
    """
    var n = key.len()
    if __native() and key.kind != "str":
        var d = 0
        if descending:
            d = 1
        var ow = 0
        unsafe:
            ow = __c_pat_df_list_new(105, n)
            __c_pat_df_sort_idx(dfc_kind(key.kind), dfc_col_box(key), ow, n, d)
        var xs: list[int] = __from_addr(ow)
        return xs
    if key.kind == "int":
        var pairs: list[(int, int)] = []
        for i in range(n):
            pairs.append((key.ints[i], i))
        pairs.sort()
        return __pairs_idx(pairs, descending)
    if key.kind == "float":
        var pairs: list[(float, int)] = []
        for i in range(n):
            pairs.append((key.flts[i], i))
        pairs.sort()
        return __pairs_idx(pairs, descending)
    if key.kind == "str":
        var pairs: list[(str, int)] = []
        for i in range(n):
            pairs.append((key.strs[i].clone(), i))
        pairs.sort()
        return __pairs_idx(pairs, descending)
    var pairs: list[(bool, int)] = []
    for i in range(n):
        pairs.append((key.bools[i], i))
    pairs.sort()
    return __pairs_idx(pairs, descending)

def __pairs_idx[T](pairs: list[(T, int)], descending: bool) -> list[int]:
    """The indices of sorted (key, index) pairs.

    pairs: the sorted pairs.
    descending: reverse when true.
    returns: the indices.
    """
    var out: list[int] = []
    for p in pairs:
        out.append(p[1])
    if descending:
        var rev: list[int] = []
        var i = out.len()
        while i > 0:
            i -= 1
            rev.append(out[i])
        return rev
    return out

def __hash_join(
    lk: Column,
    rk: Column,
    lp: var list[int],
    rp: var list[int],
    lo: int,
    hi: int,
) -> none:
    """Fill the left/right row indices of an inner join on a key.

    lk: the left key column.
    rk: the right key column.
    lp: the left row indices, appended.
    rp: the right row indices, appended.
    lo: probe only the left rows [lo, hi).
    hi: one past the last probed left row.
    """
    if rk.kind == "int" and lk.kind == "int":
        var table: dict[int, list[int]] = {}
        for j in range(rk.ints.len()):
            var v = table.get(rk.ints[j])
            match v:
                case Some(js):
                    var js2 = js.clone()
                    js2.append(j)
                    table[rk.ints[j]] = js2
                case None:
                    table[rk.ints[j]] = [j]
        for i in range(lo, hi):
            var hit = table.get(lk.ints[i])
            match hit:
                case Some(js):
                    for j in js:
                        lp.append(i)
                        rp.append(j)
                case None:
                    pass
    elif rk.kind == "float" and lk.kind == "float":
        var table: dict[float, list[int]] = {}
        for j in range(rk.flts.len()):
            var v = table.get(rk.flts[j])
            match v:
                case Some(js):
                    var js2 = js.clone()
                    js2.append(j)
                    table[rk.flts[j]] = js2
                case None:
                    table[rk.flts[j]] = [j]
        for i in range(lo, hi):
            var hit = table.get(lk.flts[i])
            match hit:
                case Some(js):
                    for j in js:
                        lp.append(i)
                        rp.append(j)
                case None:
                    pass
    elif rk.kind == "str" and lk.kind == "str":
        var table: dict[str, list[int]] = {}
        for j in range(rk.strs.len()):
            var v = table.get(rk.strs[j])
            match v:
                case Some(js):
                    var js2 = js.clone()
                    js2.append(j)
                    table[rk.strs[j].clone()] = js2
                case None:
                    table[rk.strs[j].clone()] = [j]
        for i in range(lo, hi):
            var hit = table.get(lk.strs[i])
            match hit:
                case Some(js):
                    for j in js:
                        lp.append(i)
                        rp.append(j)
                case None:
                    pass
    elif rk.kind == "bool" and lk.kind == "bool":
        var table: dict[bool, list[int]] = {}
        for j in range(rk.bools.len()):
            var v = table.get(rk.bools[j])
            match v:
                case Some(js):
                    var js2 = js.clone()
                    js2.append(j)
                    table[rk.bools[j]] = js2
                case None:
                    table[rk.bools[j]] = [j]
        for i in range(lo, hi):
            var hit = table.get(lk.bools[i])
            match hit:
                case Some(js):
                    for j in js:
                        lp.append(i)
                        rp.append(j)
                case None:
                    pass

def __agg_col(arg: Column, op: str, groups: list[list[int]]) -> Column throws ValueError:
    """Aggregate a column over the groups.

    arg: the column, of the frame's height.
    op: "sum", "mean", "count", "min" or "max".
    groups: the row indices of each group.
    returns: the result column, one cell per group.
    throws ValueError: the aggregation does not fit the column's kind.
    """
    var ng = groups.len()
    if op == "count":
        var out: list[int] = []
        for g in range(ng):
            var n = groups[g].len()
            if arg.kind == "float":
                for r in groups[g]:
                    if isnan(arg.flts[r]):
                        n -= 1
            out.append(n)
        return Column("int", out, [], [], [])
    if arg.kind == "float":
        # NaN cells are skipped (pandas): the sum of none is 0, the mean,
        # min and max of none NaN
        var flts: list[float] = []
        for g in range(ng):
            var acc = 0.0
            var k = 0
            for r in groups[g]:
                var x = arg.flts[r]
                if isnan(x):
                    continue
                if op == "sum" or op == "mean":
                    acc += x
                elif k == 0:
                    acc = x
                elif op == "min":
                    if x < acc:
                        acc = x
                elif x > acc:
                    acc = x
                k += 1
            if op == "mean":
                acc = acc / float(k) if k > 0 else nan
            elif op != "sum" and k == 0:
                acc = nan
            flts.append(acc)
        return Column("float", [], flts, [], [])
    if arg.kind == "int":
        var xs = __as_floats(arg)
        var want_int = arg.kind == "int" and op == "sum"
        if op == "sum" or op == "mean":
            var ints: list[int] = []
            var flts: list[float] = []
            for g in range(ng):
                var acc = 0.0
                for r in groups[g]:
                    acc += xs[r]
                var n = groups[g].len()
                if op == "mean" and n > 0:
                    acc = acc / float(n)
                if want_int:
                    ints.append(int(acc))
                else:
                    flts.append(acc)
            if want_int:
                return Column("int", ints, [], [], [])
            return Column("float", [], flts, [], [])
        var ints: list[int] = []
        var flts: list[float] = []
        for g in range(ng):
            var acc = xs[groups[g][0]]
            for r in groups[g]:
                if op == "min":
                    if xs[r] < acc:
                        acc = xs[r]
                else:
                    if xs[r] > acc:
                        acc = xs[r]
            if arg.kind == "int":
                ints.append(int(acc))
            else:
                flts.append(acc)
        if arg.kind == "int":
            return Column("int", ints, [], [], [])
        return Column("float", [], flts, [], [])
    if arg.kind == "str":
        if op == "sum" or op == "mean":
            raise ValueError("cannot " + op + " a str column")
        var out: list[str] = []
        for g in range(ng):
            var acc = arg.strs[groups[g][0]].clone()
            for r in groups[g]:
                if op == "min":
                    if arg.strs[r] < acc:
                        acc = arg.strs[r].clone()
                else:
                    if arg.strs[r] > acc:
                        acc = arg.strs[r].clone()
            out.append(acc)
        return Column("str", [], [], out, [])
    raise ValueError("cannot " + op + " a bool column")

def __pad(s: str, w: int) -> str:
    """A string padded on the right to a width.

    s: the string.
    w: the width.
    returns: the padded string.
    """
    var out = s
    while out.len() < w:
        out += " "
    return out

# ----- parallel passes (phase 2: chunked over the task pool) -----

def __nchunks(n: int) -> int:
    """The chunk count for a parallel pass over n items.

    n: the item count.
    returns: at most 48 chunks, at least 1, at most n.
    """
    var k = 48
    if k > n:
        k = n
    if k < 1:
        k = 1
    return k

def __chunk_ranges(n: int, k: int) -> list[(int, int)]:
    """Split [0, n) into k (lo, hi) ranges, hi exclusive.

    n: the item count.
    k: the chunk count.
    returns: the ranges.
    """
    var out: list[(int, int)] = []
    var size = (n + k - 1) / k
    if size < 1:
        size = 1
    var lo = 0
    while lo < n:
        var hi = lo + size
        if hi > n:
            hi = n
        out.append((lo, hi))
        lo = hi
    return out

def __filter_range(df: DataFrame, e: DfExpr, lo: int, hi: int) -> list[int] throws ValueError:
    """The matching row indices of [lo, hi) for a filter expression.

    df: the frame.
    e: the filter expression.
    lo: the first row.
    hi: one past the last row.
    returns: the matching global indices.
    throws ValueError: the expression is not a bool column.
    """
    var c = __eval_r(df, e, lo, hi)
    if c.kind != "bool":
        raise ValueError("filter needs a bool expression, got " + c.kind)
    if __native():
        var ow = 0
        unsafe:
            ow = __c_pat_df_list_new(105, hi - lo)
            __c_pat_df_select(dfc_box(c.bools), ow, hi - lo, lo)
        var xs: list[int] = __from_addr(ow)
        return xs
    var out: list[int] = []
    for i in range(c.bools.len()):
        if c.bools[i]:
            out.append(lo + i)
    return out

def __sort_range(key: Column, lo: int, hi: int, descending: bool) -> list[int]:
    """The global indices of [lo, hi) sorted by the key.

    key: the key column.
    lo: the first row.
    hi: one past the last row.
    descending: sort descending when true.
    returns: the sorted global indices.
    """
    var local = __sort_indices(key.slice(lo, hi), descending)
    var out: list[int] = []
    for i in local:
        out.append(lo + i)
    return out

def __cell_lt_idx(key: Column, a: int, b: int) -> bool:
    """Is the key cell at row a less than at row b?

    key: the key column.
    a: the first row.
    b: the second row.
    returns: the comparison.
    """
    if key.kind == "int":
        return key.ints[a] < key.ints[b]
    if key.kind == "float":
        return key.flts[a] < key.flts[b]
    if key.kind == "str":
        return key.strs[a] < key.strs[b]
    return key.bools[a] < key.bools[b]

def __merge_two(a: list[int], b: list[int], key: Column, descending: bool) -> list[int]:
    """Merge two sorted index lists; ties keep the left list's row (stable).

    a: the first sorted indices.
    b: the second sorted indices.
    key: the key column.
    descending: merge descending when true.
    returns: the merged indices.
    """
    var out: list[int] = []
    var i = 0
    var j = 0
    while i < a.len() and j < b.len():
        var ai = a[i]
        var bj = b[j]
        var take_a = not __cell_lt_idx(key, bj, ai)
        if descending:
            take_a = not __cell_lt_idx(key, ai, bj)
        if take_a:
            out.append(ai)
            i += 1
        else:
            out.append(bj)
            j += 1
    while i < a.len():
        out.append(a[i])
        i += 1
    while j < b.len():
        out.append(b[j])
        j += 1
    return out

def __merge_sorted(parts: list[list[int]], key: Column, descending: bool) -> list[int]:
    """Merge sorted partial index lists pairwise: O(n log k) comparisons,
    not the O(n*k) of a linear scan over all heads per output row.

    parts: the sorted partial index lists.
    key: the key column.
    descending: merge descending when true.
    returns: the merged indices.
    """
    var cur = parts
    while cur.len() > 1:
        var nxt: list[list[int]] = []
        var i = 0
        while i < cur.len():
            if i + 1 < cur.len():
                nxt.append(__merge_two(cur[i].clone(), cur[i + 1].clone(), key, descending))
            else:
                nxt.append(cur[i].clone())
            i += 2
        cur = nxt
    if cur.len() == 0:
        var empty: list[int] = []
        return empty
    return cur[0].clone()

def __hash_join_range(lk: Column, rk: Column, lo: int, hi: int) -> (list[int], list[int]):
    """The join output rows for the left rows [lo, hi): probe the right
    table (built once per chunk) and keep only this range's pairs.

    lk: the left key column.
    rk: the right key column.
    lo: the first left row.
    hi: one past the last left row.
    returns: the (left, right) index pairs.
    """
    var lp: list[int] = []
    var rp: list[int] = []
    __hash_join(lk, rk, lp, rp, lo, hi)
    return (lp, rp)

def __assign_gids_typed(key: Column, row_gid: var list[int]) -> int:
    """Assign a group id per row for a single key column, with a typed
    dict.

    key: the key column.
    row_gid: the group ids, appended.
    returns: the group count.
    """
    if key.kind == "int":
        var gids: dict[int, int] = {}
        var n = 0
        for r in range(key.ints.len()):
            var g = gids.get(key.ints[r])
            match g:
                case Some(id):
                    row_gid.append(id)
                case None:
                    gids[key.ints[r]] = n
                    row_gid.append(n)
                    n += 1
        return n
    if key.kind == "float":
        var gids: dict[float, int] = {}
        var n = 0
        for r in range(key.flts.len()):
            var g = gids.get(key.flts[r])
            match g:
                case Some(id):
                    row_gid.append(id)
                case None:
                    gids[key.flts[r]] = n
                    row_gid.append(n)
                    n += 1
        return n
    if key.kind == "str":
        var gids: dict[str, int] = {}
        var n = 0
        for r in range(key.strs.len()):
            var g = gids.get(key.strs[r])
            match g:
                case Some(id):
                    row_gid.append(id)
                case None:
                    gids[key.strs[r].clone()] = n
                    row_gid.append(n)
                    n += 1
        return n
    var gids: dict[bool, int] = {}
    var n = 0
    for r in range(key.bools.len()):
        var g = gids.get(key.bools[r])
        match g:
            case Some(id):
                row_gid.append(id)
            case None:
                gids[key.bools[r]] = n
                row_gid.append(n)
                n += 1
    return n

def __agg_one_group(
    arg_cols: list[Column],
    ops: list[str],
    rows: list[int],
) -> list[Column] throws ValueError:
    """Aggregate one group's rows: one 1-cell column per aggregation.

    arg_cols: the argument columns.
    ops: the aggregation names, same order.
    rows: the group's row indices.
    returns: one column per aggregation.
    throws ValueError: an aggregation does not fit.
    """
    var out: list[Column] = []
    for a in range(arg_cols.len()):
        out.append(__agg_col(arg_cols[a], ops[a], [rows.clone()]))
    return out

def __col_concat(parts: list[Column]) -> Column:
    """Concatenate columns of the same kind.

    parts: the columns, in order.
    returns: the concatenation.
    """
    if __native() and parts.len() > 0:
        return dfc_col_concat(parts)
    var kind = parts[0].kind
    if kind == "int":
        var xs: list[int] = []
        for p in parts:
            for x in p.ints:
                xs.append(x)
        return Column("int", xs, [], [], [])
    if kind == "float":
        var xs: list[float] = []
        for p in parts:
            for x in p.flts:
                xs.append(x)
        return Column("float", [], xs, [], [])
    if kind == "str":
        var xs: list[str] = []
        for p in parts:
            for x in p.strs:
                xs.append(x.clone())
        return Column("str", [], [], xs, [])
    var xs: list[bool] = []
    for p in parts:
        for x in p.bools:
            xs.append(x)
    return Column("bool", [], [], [], xs)

# ----- parsing -----

def __nan_inf_word(s: str, i: int) -> bool:
    """Tell whether s from byte i on is nan, inf or infinity, in any case.

    s: the text.
    i: the first byte.
    returns: true for one of the three words.
    """
    var n = s.byte_len() - i
    for w in ["nan", "inf", "infinity"]:
        if w.byte_len() == n:
            var k = 0
            while k < n and (int(s.byte(i + k)) | 32) == int(w.byte(k)):
                k += 1
            if k == n:
                return true
    return false

def __parse_float(s: str) -> Option[float]:
    """Parse a float via float(): an optional sign, then digits with one
    dot and an optional exponent, or nan, inf or infinity in any case.

    s: the text.
    returns: the value, or none.
    """
    var n = s.byte_len()
    if n == 0:
        return None
    var i = 0
    if s.byte(0) == 43 or s.byte(0) == 45:
        i = 1
        if n == 1:
            return None
    var c0 = int(s.byte(i)) | 32
    if c0 == 110 or c0 == 105:
        if __nan_inf_word(s, i):
            return Some(float(s))
        return None
    var digits = 0
    var dot = false
    while i < n:
        var c = int(s.byte(i))
        if c >= 48 and c <= 57:
            digits += 1
        elif c == 46 and not dot:
            dot = true
        elif c == 101 or c == 69:
            # exponent
            i += 1
            if i < n and (s.byte(i) == 43 or s.byte(i) == 45):
                i += 1
            var ed = 0
            while i < n and s.byte(i) >= 48 and s.byte(i) <= 57:
                ed += 1
                i += 1
            if ed == 0 or i != n:
                return None
            if digits == 0:
                return None
            return Some(float(s))
        else:
            return None
        i += 1
    if digits == 0:
        return None
    return Some(float(s))
