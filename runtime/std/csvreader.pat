# names: csv_reader CsvReader
# calls: fs builtins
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
        read error ends the records too).

        returns: the fields.
        """
        var text = ""
        var open = false
        while true:
            match self.__f.next():
                case Some(l):
                    self.__read += 1
                    if not open:
                        if l == "" or l == "\r":
                            continue
                        text = ""
                        self.line = self.__read
                    # the record's text as read_csv parses it, line ends kept
                    text = text + l + "\n"
                    open = __csvr_open(text, self.__sep)
                    if not open:
                        return Some(csv_split(text, self.__sep))
                case None:
                    if open:
                        # a quote never closed runs to the end of the text,
                        # its last line end included (csv_split drops one)
                        return Some(csv_split(text + "\n", self.__sep))
                    return None

def __csvr_open(text: str, sep: char) -> bool:
    """Whether a record's text ends inside a quoted field (its next line
    belongs to it): a field that starts with `"` runs to the quote that
    is not doubled.

    text: the record so far.
    sep: the separator.
    returns: whether a quote is left open.
    """
    var s = int(sep)
    var start = true
    var quoted = false
    var i = 0
    var n = text.byte_len()
    while i < n:
        var c = int(text.byte(i))
        if quoted:
            if c == 34:
                if i + 1 < n and int(text.byte(i + 1)) == 34:
                    i += 1
                else:
                    quoted = false
        elif start and c == 34:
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
