# names: toml_loads
# calls: json
"""std.toml: TOML text read into a `Json` value, as configuration files are read.

`toml_loads(text)` reads a TOML 1.0.0 document into a `JsonObject`. The
value is std.json's `Json`, so TOML, YAML and JSON share their accessors.

The syntax is the whole of TOML 1.0.0: bare, quoted and dotted keys;
tables, inline tables and arrays of tables; basic, literal and
multi-line strings; integers in decimal, hex, octal and binary; floats
with `inf` and `nan`; booleans; offset and local date-times, local
dates and local times. An integer is a `JsonInt`, a float a
`JsonFloat`. A date or a time is a `JsonStr` holding its text exactly as
written (`1979-05-27 07:32:00Z` stays as it is), as `yaml_loads` leaves
a timestamp. A line break inside a multi-line string reads as `\\n`,
whether the text wrote it `\\n` or `\\r\\n`. A byte order mark starting
the text is skipped.

An invalid document raises `ValueError` naming what was found, with the
line and column (from 1): a key or a table defined twice, an inline
table extended, an integer outside 64 bits, a bad escape, a control
character, a key/value pair without its line break, tables and arrays
nested deeper than 512. Linear time in the text's length. Pure pat: the
same results in the interpreter and every compiled mode.
"""

TOML_MAX_DEPTH = 512

TOML_TABLE = 0
TOML_ARRAY = 1
TOML_VALUE = 2

# a node's flags: a table a `[header]` defined, a table or an array
# written as a value (an inline table, an array), an array of tables
TOML_DEFINED = 1
TOML_FROZEN = 2
TOML_AOT = 4

TOML_INT_MAX = 9223372036854775807

def toml_digit(c: int, base: int) -> bool:
    """Whether a byte is a digit of a base.

    c: the byte, -1 past the end.
    base: 2, 8, 10 or 16.
    returns: it.
    """
    if c >= 48 and c <= 57:
        return c - 48 < base
    if base == 16:
        return (c >= 97 and c <= 102) or (c >= 65 and c <= 70)
    return false

def toml_digit_value(c: int) -> int:
    """A hex digit's value.

    c: the byte (a digit of base 16).
    returns: it.
    """
    if c >= 48 and c <= 57:
        return c - 48
    if c >= 97 and c <= 102:
        return c - 87
    return c - 55

def toml_bare(c: int) -> bool:
    """Whether a byte may be in a bare key: `A-Za-z0-9_-`.

    c: the byte.
    returns: it.
    """
    return (
        (c >= 65 and c <= 90)
        or (c >= 97 and c <= 122)
        or (c >= 48 and c <= 57)
        or c == 95
        or c == 45
    )

def toml_scalar_byte(c: int) -> bool:
    """Whether a byte may be in a number, a boolean, a date or a time.

    c: the byte.
    returns: it.
    """
    return toml_bare(c) or c == 43 or c == 46 or c == 58

def toml_control(c: int) -> bool:
    """Whether a byte is a control character TOML refuses outside a line
    break: U+0000 to U+001F but the tab, and U+007F.

    c: the byte.
    returns: it.
    """
    return (c < 32 and c != 9) or c == 127

def toml_run(s: str, i: int, j: int, base: int) -> bool:
    """Whether the bytes from i to j are digits of a base, each `_`
    between two digits (and there is one).

    s: the text.
    i: the first byte.
    j: past the last.
    base: 2, 8, 10 or 16.
    returns: it.
    """
    if j <= i:
        return false
    var after_digit = false
    for k in range(i, j):
        var c = int(s.byte(k))
        if c == 95:
            if not after_digit:
                return false
            after_digit = false
        elif toml_digit(c, base):
            after_digit = true
        else:
            return false
    return after_digit

def toml_run_end(s: str, i: int, base: int) -> int:
    """Where a run of digits of a base and `_` ends.

    s: the text.
    i: its first byte.
    base: 2, 8, 10 or 16.
    returns: the offset past it.
    """
    var n = s.byte_len()
    var k = i
    while k < n:
        var c = int(s.byte(k))
        if c != 95 and not toml_digit(c, base):
            return k
        k += 1
    return k

def toml_two(s: str, i: int) -> int:
    """The number two decimal digits write.

    s: the text.
    i: the first digit.
    returns: it, -1 when they are not two digits.
    """
    if i + 2 > s.byte_len():
        return -1
    var a = int(s.byte(i))
    var b = int(s.byte(i + 1))
    if not toml_digit(a, 10) or not toml_digit(b, 10):
        return -1
    return (a - 48) * 10 + b - 48

def toml_is_date(s: str) -> bool:
    """Whether a text starts with the shape of a date, `DDDD-DD-DD`.

    s: the text.
    returns: it.
    """
    if s.byte_len() < 10:
        return false
    for k in range(10):
        var c = int(s.byte(k))
        if k == 4 or k == 7:
            if c != 45:
                return false
        elif not toml_digit(c, 10):
            return false
    return true

def toml_month_days(y: int, m: int) -> int:
    """The days of a month.

    y: the year.
    m: the month, from 1.
    returns: them.
    """
    if m == 2:
        if y % 4 == 0 and (y % 100 != 0 or y % 400 == 0):
            return 29
        return 28
    if m == 4 or m == 6 or m == 9 or m == 11:
        return 30
    return 31

def toml_time(s: str, i: int) -> int:
    """Where a time `HH:MM:SS(.fraction)?` starting at i ends.

    s: the text.
    i: its first byte.
    returns: the offset past it, -1 when it is not a valid time.
    """
    var h = toml_two(s, i)
    var m = toml_two(s, i + 3)
    var sec = toml_two(s, i + 6)
    if h < 0 or m < 0 or sec < 0 or s.byte(i + 2) != uint8(58) or s.byte(i + 5) != uint8(58):
        return -1
    # 60: a leap second (RFC 3339)
    if h > 23 or m > 59 or sec > 60:
        return -1
    var k = i + 8
    var n = s.byte_len()
    if k < n and s.byte(k) == uint8(46):
        k += 1
        var f = k
        while k < n and toml_digit(int(s.byte(k)), 10):
            k += 1
        if k == f:
            return -1
    return k

def toml_datetime(s: str) -> bool:
    """Whether a text is a TOML date-time (offset or local), local date
    or local time, its fields in their ranges.

    s: the text.
    returns: it.
    """
    var n = s.byte_len()
    var i = 0
    var date = false
    if toml_is_date(s):
        date = true
        var y = (toml_two(s, 0) * 100) + toml_two(s, 2)
        var m = toml_two(s, 5)
        var d = toml_two(s, 8)
        if m < 1 or m > 12 or d < 1 or d > toml_month_days(y, m):
            return false
        if n == 10:
            return true
        var sep = int(s.byte(10))
        if sep != 84 and sep != 116 and sep != 32:
            return false
        i = 11
    if i + 8 > n:
        return false
    i = toml_time(s, i)
    if i < 0:
        return false
    if i == n:
        return true
    if not date:
        return false
    var c = int(s.byte(i))
    if (c == 90 or c == 122) and i + 1 == n:
        return true
    if (c == 43 or c == 45) and i + 6 == n:
        var oh = toml_two(s, i + 1)
        var om = toml_two(s, i + 4)
        return oh >= 0 and om >= 0 and oh <= 23 and om <= 59 and s.byte(i + 3) == uint8(58)
    return false

class TomlReader:
    """A recursive-descent reader over the bytes of the text, building
    its tables as nodes numbered in lists of the same index, then the
    `Json` value from them.

    A node is a table (its keys' nodes), an array (its elements' nodes)
    or a value. Its flags say how it came: a table a `[header]` defined,
    an inline table or an array written as a value (neither extended
    after), an array of tables. A section is the text a header starts
    (the root's before any); `dotted` holds the section whose dotted
    keys made or crossed a table, which no other section may then
    extend or define.

    text: the text.
    n: its length in bytes.
    pos: the byte offset of the cursor.
    kinds: each node's kind.
    tables: a table's keys and their nodes.
    arrays: an array's elements' nodes.
    values: a value's Json.
    depths: the tables and arrays holding the node, itself included.
    flags: its flags.
    dotted: the section whose dotted keys made or crossed it, -1.
    section: the current section.
    sections: the sections and inline tables started so far.
    """
    text: str
    n: int
    pos: int
    kinds: list[int]
    tables: list[dict[str, int]]
    arrays: list[list[int]]
    values: list[Json]
    depths: list[int]
    flags: list[int]
    dotted: list[int]
    section: int
    sections: int

    def at(self, k: int) -> int:
        """The byte k after the cursor.

        k: the distance.
        returns: it, -1 past the end.
        """
        var i = self.pos + k
        if i >= self.n:
            return -1
        return int(self.text.byte(i))

    def fail(self, msg: str, at: int) throws ValueError:
        """Raise the error at a byte offset, with its line and column (from 1).

        msg: what was found.
        at: the offset.
        throws ValueError: always.
        """
        var line = 1
        var col = 1
        var end = at
        if end > self.n:
            end = self.n
        for i in range(end):
            var b = int(self.text.byte(i))
            if b == 10:
                line += 1
                col = 1
            elif b & 192 != 128:
                col += 1
        raise ValueError(f"{msg}: line {line} column {col}")

    def found(self) -> str:
        """What is at the cursor, for an error.

        returns: it.
        """
        var c = self.at(0)
        if c < 0:
            return "the end of the text"
        if c == 10 or c == 13:
            return "a line break"
        if toml_control(c):
            return "a control character"
        var e = self.pos + 1
        while e < self.n and int(self.text.byte(e)) & 192 == 128:
            e += 1
        return "'" + self.text.byte_slice(self.pos, e) + "'"

    def node(var self, kind: int, depth: int, flags: int) -> int throws ValueError:
        """A new node.

        kind: its kind.
        depth: the tables and arrays holding it, itself included.
        flags: its flags.
        returns: its number.
        throws ValueError: deeper than 512.
        """
        if depth > TOML_MAX_DEPTH:
            self.fail(f"tables and arrays nested deeper than {TOML_MAX_DEPTH}", self.pos)
        self.kinds.append(kind)
        self.tables.append({})
        self.arrays.append([])
        self.values.append(JsonNull)
        self.depths.append(depth)
        self.flags.append(flags)
        self.dotted.append(-1)
        return len(self.kinds) - 1

    def what(self, c: int) -> str:
        """What a node is, for an error.

        c: the node.
        returns: it.
        """
        if self.kinds[c] == TOML_VALUE:
            return "a value"
        if self.kinds[c] == TOML_ARRAY:
            if self.flags[c] & TOML_AOT != 0:
                return "an array of tables"
            return "an array"
        if self.flags[c] & TOML_FROZEN != 0:
            return "an inline table"
        return "a table"

    def leaf(var self, v: own Json) -> int:
        """A new value node.

        v: its value.
        returns: its number.
        """
        self.kinds.append(TOML_VALUE)
        self.tables.append({})
        self.arrays.append([])
        self.values.append(v)
        self.depths.append(0)
        self.flags.append(0)
        self.dotted.append(-1)
        return len(self.kinds) - 1

    def skip_ws(var self):
        """Skip spaces and tabs."""
        while true:
            var c = self.at(0)
            if c != 32 and c != 9:
                return
            self.pos += 1

    def comment(var self) throws ValueError:
        """Skip a comment at its `#`, up to its line break.

        throws ValueError: a control character in it.
        """
        self.pos += 1
        while true:
            var c = self.at(0)
            if c < 0 or c == 10 or c == 13:
                return
            if toml_control(c):
                self.fail("a control character in a comment", self.pos)
            self.pos += 1

    def newline(var self) -> bool throws ValueError:
        """Move over a line break (`\\n` or `\\r\\n`) at the cursor.

        returns: whether there was one.
        throws ValueError: a carriage return without its line feed.
        """
        var c = self.at(0)
        if c == 10:
            self.pos += 1
            return true
        if c == 13:
            if self.at(1) != 10:
                self.fail("a carriage return without a line feed", self.pos)
            self.pos += 2
            return true
        return false

    def blank(var self) throws ValueError:
        """Skip whitespace, comments and line breaks (inside an array).

        throws ValueError: a bad comment or line break.
        """
        while true:
            self.skip_ws()
            if self.at(0) == 35:
                self.comment()
            if not self.newline():
                return

    def end_of_line(var self, what: str) throws ValueError:
        """Skip the rest of a line after a key/value pair or a header:
        whitespace, a comment, the line break (or the end).

        what: what the line held, for the error.
        throws ValueError: something else on the line.
        """
        self.skip_ws()
        if self.at(0) == 35:
            self.comment()
        if self.at(0) < 0:
            return
        if not self.newline():
            self.fail(f"expected a line break after {what}, but found {self.found()}", self.pos)

    def document(var self) -> Json throws ValueError:
        """Read the whole text.

        returns: its root table.
        throws ValueError: it is not TOML.
        """
        if self.at(0) == 239 and self.at(1) == 187 and self.at(2) == 191:
            self.pos = 3
        var root = self.node(TOML_TABLE, 1, TOML_DEFINED)
        var cur = root
        while true:
            self.skip_ws()
            var c = self.at(0)
            if c < 0:
                break
            if c == 35:
                self.comment()
                self.end_of_line("a comment")
            elif self.newline():
                pass
            elif c == 91:
                cur = self.header()
                self.end_of_line("a table header")
            else:
                self.keyval(cur)
                self.end_of_line("a key/value pair")
        return self.to_json(root)

    def simple_key(var self) -> str throws ValueError:
        """A bare or quoted key at the cursor.

        returns: its text.
        throws ValueError: no key there.
        """
        var c = self.at(0)
        if c == 34:
            return self.basic(false)
        if c == 39:
            return self.literal(false)
        var start = self.pos
        while toml_bare(self.at(0)):
            self.pos += 1
        if self.pos == start:
            self.fail(f"expected a key, but found {self.found()}", self.pos)
        return self.text.byte_slice(start, self.pos)

    def key(var self, at: var list[int]) -> list[str] throws ValueError:
        """A key, dotted or not, at the cursor (whitespace around its dots).

        at: given each part's offset.
        returns: its parts.
        throws ValueError: no key there.
        """
        var parts: list[str] = []
        while true:
            self.skip_ws()
            at.append(self.pos)
            parts.append(self.simple_key())
            self.skip_ws()
            if self.at(0) != 46:
                return parts
            self.pos += 1

    def keyval(var self, table: int) throws ValueError:
        """A key/value pair at the cursor, into a table.

        table: the table's node.
        throws ValueError: bad syntax, or a key defined twice.
        """
        var at: list[int] = []
        var parts = self.key(at)
        if self.at(0) != 61:
            self.fail(f"expected '=' after a key, but found {self.found()}", self.pos)
        self.pos += 1
        self.skip_ws()
        var t = table
        var last = len(parts) - 1
        for i in range(last):
            t = self.dotted_step(t, parts[i], at[i])
        if self.tables[t].contains(parts[last]):
            self.fail(f"key '{parts[last]}' defined twice", at[last])
        var v = self.value(self.depths[t])
        self.tables[t][parts[last].clone()] = v

    def dotted_step(var self, t: int, k: str, at: int) -> int throws ValueError:
        """The table a dotted key's part names in a table, made when absent.

        t: the table.
        k: the part.
        at: its offset, for errors.
        returns: the part's table.
        throws ValueError: the part is a value, or a table another
            section or a header defined, or an inline table.
        """
        match self.tables[t].get(k):
            case Some(c):
                if self.kinds[c] != TOML_TABLE or self.flags[c] & TOML_FROZEN != 0:
                    self.fail(f"key '{k}' is {self.what(c)}, which a dotted key cannot extend", at)
                if (
                    self.flags[c] & TOML_DEFINED != 0
                    or (self.dotted[c] >= 0 and self.dotted[c] != self.section)
                ):
                    self.fail(
                        f"table '{k}' is defined by a header, which a dotted key cannot extend",
                        at,
                    )
                self.dotted[c] = self.section
                return c
            case None:
                var c = self.node(TOML_TABLE, self.depths[t] + 1, 0)
                self.dotted[c] = self.section
                self.tables[t][k.clone()] = c
                return c

    def header(var self) -> int throws ValueError:
        """A table header `[key]` or `[[key]]` at its `[`.

        returns: the table it starts.
        throws ValueError: bad syntax, or a table defined twice.
        """
        var start = self.pos
        var aot = self.at(1) == 91
        if aot:
            self.pos += 2
        else:
            self.pos += 1
        var at: list[int] = []
        var parts = self.key(at)
        if self.at(0) != 93 or (aot and self.at(1) != 93):
            if aot:
                self.fail(
                    f"expected ']]' after an array of tables' key, but found {self.found()}",
                    self.pos,
                )
            self.fail(f"expected ']' after a table's key, but found {self.found()}", self.pos)
        if aot:
            self.pos += 2
        else:
            self.pos += 1
        var t = 0
        var last = len(parts) - 1
        for i in range(last):
            t = self.header_step(t, parts[i], at[i])
        var k = parts[last]
        var e = 0
        match self.tables[t].get(k):
            case Some(c):
                if aot:
                    if self.kinds[c] != TOML_ARRAY or self.flags[c] & TOML_AOT == 0:
                        self.fail(f"key '{k}' is {self.what(c)}, not an array of tables", at[last])
                    e = self.node(TOML_TABLE, self.depths[c] + 1, TOML_DEFINED)
                    self.arrays[c].append(e)
                else:
                    if self.kinds[c] != TOML_TABLE or self.flags[c] & TOML_FROZEN != 0:
                        self.fail(
                            f"key '{k}' is {self.what(c)}, which a header cannot define",
                            at[last],
                        )
                    if self.flags[c] & TOML_DEFINED != 0 or self.dotted[c] >= 0:
                        self.fail(f"table '{k}' defined twice", start)
                    self.flags[c] = self.flags[c] | TOML_DEFINED
                    e = c
            case None:
                if aot:
                    var a = self.node(TOML_ARRAY, self.depths[t] + 1, TOML_AOT)
                    self.tables[t][k.clone()] = a
                    e = self.node(TOML_TABLE, self.depths[a] + 1, TOML_DEFINED)
                    self.arrays[a].append(e)
                else:
                    e = self.node(TOML_TABLE, self.depths[t] + 1, TOML_DEFINED)
                    self.tables[t][k.clone()] = e
        self.sections += 1
        self.section = self.sections
        return e

    def header_step(var self, t: int, k: str, at: int) -> int throws ValueError:
        """The table a header's key part names in a table (an array of
        tables' last), made when absent.

        t: the table.
        k: the part.
        at: its offset, for errors.
        returns: the part's table.
        throws ValueError: the part is a value, an array or an inline table.
        """
        match self.tables[t].get(k):
            case Some(c):
                if self.kinds[c] == TOML_TABLE and self.flags[c] & TOML_FROZEN == 0:
                    return c
                if self.kinds[c] == TOML_ARRAY and self.flags[c] & TOML_AOT != 0:
                    return self.arrays[c][len(self.arrays[c]) - 1]
                self.fail(f"key '{k}' is {self.what(c)}, which a header cannot extend", at)
                return t
            case None:
                var c = self.node(TOML_TABLE, self.depths[t] + 1, 0)
                self.tables[t][k.clone()] = c
                return c

    def value(var self, depth: int) -> int throws ValueError:
        """A value at the cursor.

        depth: the depth of the table or array holding it.
        returns: its node.
        throws ValueError: no value there.
        """
        var c = self.at(0)
        if c == 34:
            return self.leaf(JsonStr(self.basic(true)))
        if c == 39:
            return self.leaf(JsonStr(self.literal(true)))
        if c == 91:
            return self.array(depth)
        if c == 123:
            return self.inline_table(depth)
        return self.scalar()

    def array(var self, depth: int) -> int throws ValueError:
        """An array at its `[`.

        depth: the depth of the table or array holding it.
        returns: its node.
        throws ValueError: bad syntax.
        """
        var a = self.node(TOML_ARRAY, depth + 1, TOML_FROZEN)
        self.pos += 1
        while true:
            self.blank()
            if self.at(0) == 93:
                self.pos += 1
                return a
            var e = self.value(depth + 1)
            self.arrays[a].append(e)
            self.blank()
            var c = self.at(0)
            if c == 44:
                self.pos += 1
            elif c == 93:
                self.pos += 1
                return a
            else:
                self.fail(f"expected ',' or ']' in an array, but found {self.found()}", self.pos)

    def inline_table(var self, depth: int) -> int throws ValueError:
        """An inline table at its `{`: on one line, no comma after its last pair.

        depth: the depth of the table or array holding it.
        returns: its node.
        throws ValueError: bad syntax, or a key defined twice.
        """
        var t = self.node(TOML_TABLE, depth + 1, 0)
        self.pos += 1
        var saved = self.section
        self.sections += 1
        self.section = self.sections
        self.skip_ws()
        if self.at(0) == 125:
            self.pos += 1
        else:
            while true:
                self.keyval(t)
                self.skip_ws()
                var c = self.at(0)
                if c == 44:
                    self.pos += 1
                elif c == 125:
                    self.pos += 1
                    break
                else:
                    self.fail(
                        "expected ',' or '}' in an inline table, but found " + self.found(),
                        self.pos,
                    )
        self.section = saved
        self.flags[t] = TOML_FROZEN
        return t

    def escape(var self, parts: var list[str], multi: bool) throws ValueError:
        """An escape at its backslash, its text appended.

        parts: the string's parts.
        multi: in a multi-line string (a backslash ending a line).
        throws ValueError: a bad escape.
        """
        var at = self.pos
        var e = self.at(1)
        self.pos += 2
        if e == 98:
            parts.append(str(char(8)))
        elif e == 116:
            parts.append("\t")
        elif e == 110:
            parts.append("\n")
        elif e == 102:
            parts.append(str(char(12)))
        elif e == 114:
            parts.append("\r")
        elif e == 34:
            parts.append("\"")
        elif e == 92:
            parts.append("\\")
        elif e == 117 or e == 85:
            var digits = 4
            if e == 85:
                digits = 8
            var u = 0
            for k in range(digits):
                var h = self.at(0)
                if not toml_digit(h, 16):
                    self.fail(f"a Unicode escape without its {digits} hex digits", at)
                u = u * 16 + toml_digit_value(h)
                self.pos += 1
            if u > 1114111 or (u >= 55296 and u <= 57343):
                self.fail("an escape that is not a Unicode scalar value", at)
            parts.append(str(char(u)))
        elif multi and (e == 32 or e == 9 or e == 10 or e == 13):
            # a backslash ending a line: the whitespace and line breaks after it go
            self.pos -= 1
            self.skip_ws()
            if self.at(0) != 10 and self.at(0) != 13:
                self.fail("a backslash followed by whitespace not ending its line", at)
            while true:
                self.skip_ws()
                if not self.newline():
                    break
        else:
            self.pos = at + 1
            var what = self.found()
            self.fail("an invalid escape: a backslash then " + what, at)

    def basic(var self, multi: bool) -> str throws ValueError:
        """A basic string at its `"` (`\"\"\"` a multi-line one when allowed).

        multi: a multi-line string may start here (not in a key).
        returns: its text.
        throws ValueError: unterminated, a control character, or a bad escape.
        """
        var open = self.pos
        if multi and self.at(1) == 34 and self.at(2) == 34:
            return self.multi_line(34)
        self.pos += 1
        var parts: list[str] = []
        var run = self.pos
        while true:
            var c = self.at(0)
            if c < 0 or c == 10 or c == 13:
                self.fail("an unterminated string", open)
            if c == 34:
                parts.append(self.text.byte_slice(run, self.pos))
                self.pos += 1
                return "".join(parts)
            if c == 92:
                parts.append(self.text.byte_slice(run, self.pos))
                self.escape(parts, false)
                run = self.pos
            elif toml_control(c):
                self.fail("a control character in a string", self.pos)
            else:
                self.pos += 1

    def literal(var self, multi: bool) -> str throws ValueError:
        """A literal string at its `'` (`'''` a multi-line one when allowed).

        multi: a multi-line string may start here (not in a key).
        returns: its text.
        throws ValueError: unterminated or a control character.
        """
        var open = self.pos
        if multi and self.at(1) == 39 and self.at(2) == 39:
            return self.multi_line(39)
        self.pos += 1
        var start = self.pos
        while true:
            var c = self.at(0)
            if c < 0 or c == 10 or c == 13:
                self.fail("an unterminated string", open)
            if c == 39:
                self.pos += 1
                return self.text.byte_slice(start, self.pos - 1)
            if toml_control(c):
                self.fail("a control character in a string", self.pos)
            self.pos += 1

    def multi_line(var self, quote: int) -> str throws ValueError:
        """A multi-line string at its three quotes: a line break right
        after them dropped, `\\r\\n` read as `\\n`, up to two quotes
        before the closing three kept.

        quote: `"` (a basic string, with escapes) or `'` (a literal one).
        returns: its text.
        throws ValueError: unterminated, a control character, or a bad escape.
        """
        var open = self.pos
        self.pos += 3
        self.newline()
        var parts: list[str] = []
        var run = self.pos
        while true:
            var c = self.at(0)
            if c < 0:
                self.fail("an unterminated multi-line string", open)
            if c == quote and self.at(1) == quote and self.at(2) == quote:
                var q = 3
                while self.at(q) == quote:
                    q += 1
                if q > 5:
                    self.fail("more than two quotes before a multi-line string's end", self.pos)
                parts.append(self.text.byte_slice(run, self.pos + q - 3))
                self.pos += q
                return "".join(parts)
            if c == 92 and quote == 34:
                parts.append(self.text.byte_slice(run, self.pos))
                self.escape(parts, true)
                run = self.pos
            elif c == 13:
                if self.at(1) != 10:
                    self.fail("a carriage return without a line feed", self.pos)
                parts.append(self.text.byte_slice(run, self.pos))
                parts.append("\n")
                self.pos += 2
                run = self.pos
            elif c == 10:
                self.pos += 1
            elif toml_control(c):
                self.fail("a control character in a string", self.pos)
            else:
                self.pos += 1

    def scalar(var self) -> int throws ValueError:
        """A boolean, a number, a date or a time at the cursor.

        returns: its node.
        throws ValueError: none there, or an invalid one.
        """
        var start = self.pos
        while toml_scalar_byte(self.at(0)):
            self.pos += 1
            # a date, a space, a time: one date-time
            if (
                self.pos - start == 10
                and self.at(0) == 32
                and toml_digit(self.at(1), 10)
                and toml_digit(self.at(2), 10)
                and self.at(3) == 58
                and toml_is_date(self.text.byte_slice(start, self.pos))
            ):
                self.pos += 1
        if self.pos == start:
            self.fail(f"expected a value, but found {self.found()}", start)
        var s = self.text.byte_slice(start, self.pos)
        if s == "true":
            return self.leaf(JsonBool(true))
        if s == "false":
            return self.leaf(JsonBool(false))
        var n = s.byte_len()
        if toml_is_date(s) or (n >= 3 and s.byte(2) == uint8(58)):
            if not toml_datetime(s):
                self.fail(f"an invalid date or time '{s}'", start)
            return self.leaf(JsonStr(s))
        return self.leaf(self.number(s, start))

    def number(self, s: str, at: int) -> Json throws ValueError:
        """A number's value.

        s: its text.
        at: its offset, for errors.
        returns: a JsonInt or a JsonFloat.
        throws ValueError: an invalid number, or an integer outside 64 bits.
        """
        var n = s.byte_len()
        var i = 0
        var c = int(s.byte(0))
        var signed = c == 43 or c == 45
        if signed:
            i = 1
        var rest = s.byte_slice(i, n)
        if rest == "inf":
            if c == 45:
                return JsonFloat(float("-inf"))
            return JsonFloat(float("inf"))
        if rest == "nan":
            return JsonFloat(float("nan"))
        if n - i > 2 and s.byte(i) == uint8(48):
            var x = int(s.byte(i + 1))
            var base = 0
            if x == 120:
                base = 16
            elif x == 111:
                base = 8
            elif x == 98:
                base = 2
            if base > 0:
                if signed or not toml_run(s, i + 2, n, base):
                    self.fail(f"an invalid value '{s}'", at)
                var v = 0
                for k in range(i + 2, n):
                    var d = int(s.byte(k))
                    if d != 95:
                        var dv = toml_digit_value(d)
                        if v > (TOML_INT_MAX - dv) // base:
                            self.fail(f"an integer outside 64 bits '{s}'", at)
                        v = v * base + dv
                return JsonInt(v)
        var j = toml_run_end(s, i, 10)
        if not toml_run(s, i, j, 10):
            self.fail(f"an invalid value '{s}'", at)
        if s.byte(i) == uint8(48) and j > i + 1:
            self.fail(f"a number with a leading zero '{s}'", at)
        var is_float = false
        if j < n and s.byte(j) == uint8(46):
            var f = j + 1
            j = toml_run_end(s, f, 10)
            if not toml_run(s, f, j, 10):
                self.fail(f"an invalid value '{s}'", at)
            is_float = true
        if j < n and (s.byte(j) == uint8(101) or s.byte(j) == uint8(69)):
            j += 1
            if j < n and (s.byte(j) == uint8(43) or s.byte(j) == uint8(45)):
                j += 1
            var e = j
            j = toml_run_end(s, e, 10)
            if not toml_run(s, e, j, 10):
                self.fail(f"an invalid value '{s}'", at)
            is_float = true
        if j != n:
            self.fail(f"an invalid value '{s}'", at)
        var clean = s.replace("_", "")
        if is_float:
            return JsonFloat(clean.parse_float().unwrap_or(0.0))
        match clean.parse_int():
            case Some(v):
                return JsonInt(v)
            case None:
                self.fail(f"an integer outside 64 bits '{s}'", at)
                return JsonNull

    def to_json(self, k: int) -> Json:
        """A node's Json value.

        k: the node.
        returns: it.
        """
        var kind = self.kinds[k]
        if kind == TOML_TABLE:
            var d: dict[str, Json] = {}
            for kv in self.tables[k].items():
                d[kv[0].clone()] = self.to_json(kv[1])
            return JsonObject(d)
        if kind == TOML_ARRAY:
            var xs: list[Json] = []
            for e in self.arrays[k]:
                xs.append(self.to_json(e))
            return JsonArray(xs)
        return self.values[k].clone()

def toml_loads(text: str) -> Json throws ValueError:
    """Read a TOML 1.0.0 document.

    A date or a time is a `JsonStr` holding its text as written (as
    `yaml_loads` leaves a timestamp); an integer a `JsonInt`, a float
    a `JsonFloat`.

    text: the text.
    returns: its root table, a `JsonObject`.
    throws ValueError: the text is not TOML: bad syntax, a key or a
        table defined twice, an inline table extended, an integer
        outside 64 bits, a bad escape, a control character, a key/value
        pair without its line break, tables and arrays nested deeper
        than 512 (the message gives the line and the column).
    """
    var r = TomlReader(text, text.byte_len(), 0, [], [], [], [], [], [], [], 0, 0)
    return r.document()
