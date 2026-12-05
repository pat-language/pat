# names: csv_split csv_join read_csv write_csv
# calls: fs fmt
"""std.csv in Pat (typed MIR, milestone 6) for the compiled modes (the
interpreter keeps its own, the reference): records split at a separator,
a field that starts with a quote running to the closing quote ("" is a
quote; the separator and line breaks are text inside), into the byte
buffers of runtime/std/fmt.pat. The MIR rewrite (src/mir_lib.rs) calls
these for the prelude names."""

def __csv_sep(sep: char) -> int:
    """A field separator: one ASCII character other than a quote or a
    line break.

    sep: the separator.
    returns: its byte.
    """
    var c = __bits(sep)
    if c <= 0 or c >= 128 or c == 34 or c == 10 or c == 13:
        panic("RuntimeError: a CSV separator is one ASCII character other than a quote or a line break")
    return c

def __csv_record(t: ptr[uint8], n: int, at: ptr[int], sep: int, lines: bool) -> list[str]:
    """One record of the text from a position: fields split at the
    separator; what follows a quoted field up to the separator is kept;
    with `lines`, an unquoted line break ends the record (a CR before it
    is dropped).

    t: the text.
    n: its length in bytes.
    at: the position (one word), moved past the record.
    sep: the separator's byte.
    lines: whether a line break ends the record.
    returns: the fields.
    """
    var row: list[str] = []
    unsafe:
        var i = at[0]
        while true:
            var f = __buf_new()
            if i < n and int(t[i]) == 34:
                i += 1
                while i < n:
                    if int(t[i]) == 34:
                        if i + 1 < n and int(t[i + 1]) == 34:
                            __buf_byte(f, 34)
                            i += 2
                            continue
                        i += 1
                        break
                    __buf_byte(f, int(t[i]))
                    i += 1
            while i < n and int(t[i]) != sep and not (lines and int(t[i]) == 10):
                if lines and int(t[i]) == 13 and (i + 1 == n or int(t[i + 1]) == 10):
                    i += 1
                    continue
                __buf_byte(f, int(t[i]))
                i += 1
            row.append(__buf_str(f))
            if i < n and int(t[i]) == sep:
                i += 1
                continue
            break
        if i < n and int(t[i]) == 10:
            i += 1
        at[0] = i
    return row

def __csv_split(line: str, sep: char) -> list[str]:
    """`csv_split(line, sep)`: one record's fields (a trailing line break
    ignored).

    line: the record.
    sep: the separator.
    returns: the fields.
    """
    var c = __csv_sep(sep)
    unsafe:
        var t = __str_text(line)
        var n = __str_bytes(line)
        if n > 0 and int(t[n - 1]) == 10:
            n -= 1
        if n > 0 and int(t[n - 1]) == 13:
            n -= 1
        var at: ptr[int] = alloc(1)
        var row = __csv_record(t, n, at, c, false)
        at.free()
        return row

def __csv_put_field(b: ptr[int], f: str, sep: int):
    """Write a field: quoted when it holds the separator, a quote or a
    line break.

    b: the buffer.
    f: the field.
    sep: the separator's byte.
    """
    unsafe:
        var t = __str_text(f)
        var n = __str_bytes(f)
        var quote = false
        for i in range(n):
            var x = int(t[i])
            if x == sep or x == 34 or x == 10 or x == 13:
                quote = true
        if quote:
            __buf_byte(b, 34)
        for i in range(n):
            if quote and int(t[i]) == 34:
                __buf_byte(b, 34)
            __buf_byte(b, int(t[i]))
        if quote:
            __buf_byte(b, 34)

def __csv_put_row(b: ptr[int], fields: list[str], sep: int):
    """Write a record's fields, separated.

    b: the buffer.
    fields: the fields.
    sep: the separator's byte.
    """
    var first = true
    for f in fields:
        if not first:
            __buf_byte(b, sep)
        first = false
        __csv_put_field(b, f, sep)

def __csv_join(fields: list[str], sep: char) -> str:
    """`csv_join(fields, sep)`: one record as written.

    fields: the fields.
    sep: the separator.
    returns: the record (no line break).
    """
    var c = __csv_sep(sep)
    var b = __buf_new()
    __csv_put_row(b, fields, c)
    return __buf_str(b)

def __read_csv(path: str, sep: char) -> Result[list[list[str]], IoError]:
    """`read_csv(path, sep)`: every record of a file (a quoted field may
    span lines; blank lines are skipped).

    path: the file.
    sep: the separator.
    returns: the records, or an IoError.
    """
    var c = __csv_sep(sep)
    var rows: list[list[str]] = []
    match __fs_read_file(path):
        case Err(e):
            return Err(e)
        case Ok(text):
            unsafe:
                var t = __str_text(text)
                var n = __str_bytes(text)
                var at: ptr[int] = alloc(1)
                while at[0] < n:
                    var i = at[0]
                    if int(t[i]) == 10:
                        at[0] = i + 1
                        continue
                    if int(t[i]) == 13 and i + 1 < n and int(t[i + 1]) == 10:
                        at[0] = i + 2
                        continue
                    rows.append(__csv_record(t, n, at, c, true))
                at.free()
    return Ok(rows)

def __write_csv(path: str, rows: list[list[str]], sep: char) -> Result[none, IoError]:
    """`write_csv(path, rows, sep)`: the records, one a line.

    path: the file.
    rows: the records.
    sep: the separator.
    returns: Ok, or an IoError.
    """
    var c = __csv_sep(sep)
    var b = __buf_new()
    for row in rows:
        __csv_put_row(b, row, c)
        __buf_byte(b, 10)
    return __fs_write_file(path, __buf_str(b))
