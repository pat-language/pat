# names: csv_reader CsvReader
# calls: csv fs builtins
"""std.csv's streaming reader, in every mode: the records of a
delimited file one at a time (`for rec in r`), by the rules of
`read_csv` (a quoted field may span lines, blank lines are skipped,
CRLF line ends are accepted), in constant memory but for one record."""

class CsvReader:
    """A delimited file read record by record.

    path: the file's path.
    line: the line number (from 1) where the last record returned began;
        0 before the first.
    __f: the file.
    __sep: the separator.
    __read: the lines read so far.
    """
    path: str
    line: int
    __f: File
    __sep: char
    __read: int

    def next(var self) -> Option[list[str]]:
        """`for rec in r`: the next record's fields, None at the end (a
        RuntimeError panic when a read fails, as a File's `next`).

        returns: the fields.
        """
        # the record's lines, line ends kept (a quoted field's `\r\n`
        # stays one), and whether a quote is open at the end of the last:
        # each line is scanned once
        var parts: list[str] = []
        var open = false
        while true:
            match self.__f.__next_raw():
                case Some(l):
                    self.__read += 1
                    if len(parts) == 0:
                        if l == "\n" or l == "\r\n" or l == "\r":
                            continue
                        self.line = self.__read
                    # the record's text as read_csv parses it, line ends kept
                    parts.append(l)
                    if not l.ends_with("\n"):
                        parts.append("\n")
                    open = __csvr_open(l, self.__sep, open)
                    if not open:
                        return Some(csv_split("".join(parts), self.__sep))
                case None:
                    if len(parts) > 0:
                        # a quote never closed runs to the end of the text,
                        # its last line end included (csv_split drops one)
                        parts.append("\n")
                        return Some(csv_split("".join(parts), self.__sep))
                    return None

def __csvr_open(line: str, sep: char, open: bool) -> bool:
    """Whether a record's line ends inside a quoted field (its next line
    belongs to it): a field that starts with `"` runs to the quote that
    is not doubled.

    line: the line (a line end in it is neither a quote nor a separator).
    sep: the separator.
    open: whether the line starts inside a quoted field.
    returns: whether a quote is left open.
    """
    var s = int(sep)
    var quoted = open
    var start = not open
    var i = 0
    var n = line.byte_len()
    while i < n:
        if quoted:
            # to the next quote at once: a quoted field may run long
            var q = line.find_from("\"", i)
            if q < 0:
                return true
            if q + 1 < n and int(line.byte(q + 1)) == 34:
                i = q + 2
            else:
                quoted = false
                i = q + 1
            continue
        var c = int(line.byte(i))
        if start and c == 34:
            quoted = true
            start = false
        elif c == s:
            start = true
        else:
            start = false
        i += 1
    return quoted

def csv_reader(path: str, sep: char) -> Result[CsvReader, IoError]:
    """Open a delimited file to read it record by record (`for rec in r`).

    path: the file.
    sep: the separator (one ASCII character, as `csv_split`'s).
    returns: the reader, or an IoError when the file cannot be opened.
    """
    match open(path, "r"):
        case Ok(f):
            return Ok(CsvReader(path, 0, f, sep, 0))
        case Err(e):
            return Err(e)
