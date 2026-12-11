# names: Json JsonNull JsonBool JsonInt JsonFloat JsonStr JsonArray JsonObject json_loads json_dumps
# calls: fmt
"""std.json: JSON text to and from a typed value, as Python's json module.

`Json` is the value: `JsonNull`, `JsonBool(bool)`, `JsonInt(int)`,
`JsonFloat(float)`, `JsonStr(str)`, `JsonArray(list[Json])`,
`JsonObject(dict[str, Json])` (its members in the order read or set).
`json_loads(text)` reads one value and raises `ValueError` with Python's
message (`Expecting value: line 1 column 1 (char 0)`); `json_dumps(v)`
writes Python's text: `", "` and `": "` separators, an `indent` of 0 or
more putting each member on its own line, `ensure_ascii` escaping every
character beyond ASCII as `\\uXXXX`, `sort_keys` ordering the members.

As Python: a number without a fraction or an exponent reads as an int
(one beyond the int range as the nearest float, as JavaScript reads
it: Python keeps it exact), any other as a float;
`NaN`, `Infinity` and `-Infinity` read and write as floats; of a
repeated key the last member wins. A `\\u` escape of a lone surrogate
reads as U+FFFD (a pat string holds only scalar values). Pure pat: the
same results in the interpreter and every compiled mode.
"""

enum Json:
    """A JSON value.

    JsonNull: `null`.
    JsonBool: `true` or `false`.
    JsonInt: a number without a fraction or an exponent.
    JsonFloat: any other number (NaN and the infinities included).
    JsonStr: a string.
    JsonArray: an array.
    JsonObject: an object, its members in order.
    """
    JsonNull
    JsonBool(bool)
    JsonInt(int)
    JsonFloat(float)
    JsonStr(str)
    JsonArray(list[Json])
    JsonObject(dict[str, Json])

    def get(self, key: str) -> Option[Json]:
        """An object's member (a copy).

        key: the member's name.
        returns: it, or None when absent or not an object.
        """
        match self:
            case JsonObject(d):
                return d.get(key)
            case _:
                return None

    def at(self, i: int) -> Option[Json]:
        """An array's element (a copy; from the end when negative).

        i: the position.
        returns: it, or None when out of range or not an array.
        """
        match self:
            case JsonArray(xs):
                return xs.get(i)
            case _:
                return None

    def is_null(self) -> bool:
        """Whether it is `null`.

        returns: it.
        """
        match self:
            case JsonNull:
                return true
            case _:
                return false

    def as_bool(self) -> Option[bool]:
        """The bool of a `JsonBool`.

        returns: it, or None.
        """
        match self:
            case JsonBool(b):
                return Some(b)
            case _:
                return None

    def as_int(self) -> Option[int]:
        """The int of a `JsonInt`.

        returns: it, or None.
        """
        match self:
            case JsonInt(n):
                return Some(n)
            case _:
                return None

    def as_float(self) -> Option[float]:
        """The number of a `JsonFloat`, or of a `JsonInt` widened.

        returns: it, or None.
        """
        match self:
            case JsonFloat(f):
                return Some(f)
            case JsonInt(n):
                return Some(float(n))
            case _:
                return None

    def as_str(self) -> Option[str]:
        """The string of a `JsonStr` (a copy).

        returns: it, or None.
        """
        match self:
            case JsonStr(s):
                return Some(s.clone())
            case _:
                return None

    def as_list(self) -> Option[list[Json]]:
        """The elements of a `JsonArray` (a copy).

        returns: them, or None.
        """
        match self:
            case JsonArray(xs):
                return Some(xs.clone())
            case _:
                return None

    def as_dict(self) -> Option[dict[str, Json]]:
        """The members of a `JsonObject` (a copy).

        returns: them, or None.
        """
        match self:
            case JsonObject(d):
                return Some(d.clone())
            case _:
                return None

def json_loads(text: str) -> Json throws ValueError:
    """Read JSON text: one value, whitespace around it.

    text: the text.
    returns: the value.
    throws ValueError: the text is not JSON (Python's message, with its
        line, column and character position).
    """
    var p = JsonReader(text, 0, 0)
    p.skip_ws()
    var v = p.value()
    p.skip_ws()
    if p.pos < len_bytes(text):
        p.fail("Extra data", p.pos)
    return v

def len_bytes(s: str) -> int:
    """A string's length in bytes.

    s: the string.
    returns: it.
    """
    return s.byte_len()

JSON_MAX_DEPTH = 512

class JsonReader:
    """A recursive-descent reader over the bytes of the text.

    text: the text.
    pos: the byte offset of the next byte.
    depth: the arrays and objects open at the cursor.
    """
    text: str
    pos: int
    depth: int

    def at(self, i: int) -> int:
        """The byte at an offset, -1 past the end.

        i: the offset.
        returns: it.
        """
        if i >= self.text.byte_len():
            return -1
        return int(self.text.byte(i))

    def fail(self, msg: str, at: int) throws ValueError:
        """Raise Python's error: the message, then the line and column
        (from 1) and the character position (from 0) of a byte offset.

        msg: the message.
        at: the byte offset.
        throws ValueError: always.
        """
        var line = 1
        var col = 1
        var chars = 0
        for i in range(at):
            var b = int(self.text.byte(i))
            # a UTF-8 lead byte starts a character
            if b & 192 != 128:
                chars += 1
                col += 1
                if b == 10:
                    line += 1
                    col = 1
        raise ValueError(f"{msg}: line {line} column {col} (char {chars})")

    def skip_ws(var self):
        """Skip JSON whitespace (space, tab, newline, carriage return)."""
        while true:
            var b = self.at(self.pos)
            if b != 32 and b != 9 and b != 10 and b != 13:
                return
            self.pos += 1

    def word(var self, w: str) -> bool:
        """Consume a literal word if it is next.

        w: the word.
        returns: whether it was.
        """
        var n = w.byte_len()
        if self.pos + n > self.text.byte_len():
            return false
        # byte by byte: the text there may end inside a character
        for k in range(n):
            if self.text.byte(self.pos + k) != w.byte(k):
                return false
        self.pos += n
        return true

    def value(var self) -> Json throws ValueError:
        """Read one value at the cursor.

        returns: it.
        throws ValueError: no value there.
        """
        var b = self.at(self.pos)
        if b == 34:
            return JsonStr(self.string())
        if b == 123 or b == 91:
            # a bounded depth: the reader recurses, and a thread's stack
            # (a server's handler) holds a few hundred levels
            if self.depth >= JSON_MAX_DEPTH:
                var kind = "array"
                if b == 123:
                    kind = "object"
                raise ValueError(
                    f"maximum recursion depth exceeded while decoding a JSON {kind} from a unicode string",
                )
            self.depth += 1
            var v = JsonNull
            if b == 123:
                v = self.object()
            else:
                v = self.array()
            self.depth -= 1
            return v
        if b == 45 or (b >= 48 and b <= 57):
            return self.number()
        if self.word("null"):
            return JsonNull
        if self.word("true"):
            return JsonBool(true)
        if self.word("false"):
            return JsonBool(false)
        if self.word("NaN"):
            return JsonFloat(float("nan"))
        if self.word("Infinity"):
            return JsonFloat(float("inf"))
        if self.word("-Infinity"):
            return JsonFloat(float("-inf"))
        self.fail("Expecting value", self.pos)
        return JsonNull

    def digits(var self) -> int:
        """Consume a run of decimal digits.

        returns: how many.
        """
        var n = 0
        while true:
            var b = self.at(self.pos)
            if b < 48 or b > 57:
                return n
            self.pos += 1
            n += 1

    def number(var self) -> Json throws ValueError:
        """Read a number: `-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`,
        an int without a fraction or an exponent.

        returns: it.
        throws ValueError: no number there, or an int beyond the range.
        """
        var start = self.pos
        if self.at(self.pos) == 45:
            if self.word("-Infinity"):
                return JsonFloat(float("-inf"))
            self.pos += 1
        var first = self.at(self.pos)
        if first < 48 or first > 57:
            self.fail("Expecting value", start)
        if first == 48:
            self.pos += 1
        else:
            self.digits()
        var is_float = false
        # a fraction or an exponent counts only with its digits (Python
        # stops the number before a bare `.` or `e`)
        if self.at(self.pos) == 46 and self.at(self.pos + 1) >= 48 and self.at(self.pos + 1) <= 57:
            self.pos += 1
            self.digits()
            is_float = true
        var e = self.at(self.pos)
        if e == 101 or e == 69:
            var back = self.pos
            self.pos += 1
            var s = self.at(self.pos)
            if s == 43 or s == 45:
                self.pos += 1
            if self.digits() == 0:
                self.pos = back
            else:
                is_float = true
        var t = self.text.byte_slice(start, self.pos)
        if is_float:
            return JsonFloat(t.parse_float().unwrap_or(0.0))
        match t.parse_int():
            case Some(n):
                return JsonInt(n)
            case None:
                # beyond the int range: the nearest float (as JavaScript
                # reads it; RFC 8259 bounds interoperable numbers by
                # doubles' range)
                return JsonFloat(t.parse_float().unwrap_or(0.0))

    def hex4(var self, at: int) -> int throws ValueError:
        """Four hex digits after a `\\u`.

        at: the offset of the backslash (the error names the `u` after
            it, as Python).
        returns: their value.
        throws ValueError: fewer than four hex digits.
        """
        var v = 0
        for k in range(4):
            var b = self.at(self.pos + k)
            var d = -1
            if b >= 48 and b <= 57:
                d = b - 48
            elif b >= 97 and b <= 102:
                d = b - 87
            elif b >= 65 and b <= 70:
                d = b - 55
            if d < 0:
                self.fail("Invalid \\uXXXX escape", at + 1)
            v = v * 16 + d
        self.pos += 4
        return v

    def string(var self) -> str throws ValueError:
        """Read a string at its opening quote: the runs between escapes
        copied as they are.

        returns: it.
        throws ValueError: unterminated, a control character, or a bad
            escape.
        """
        var open = self.pos
        self.pos += 1
        var parts: list[str] = []
        var run = self.pos
        while true:
            var b = self.at(self.pos)
            if b < 0:
                self.fail("Unterminated string starting at", open)
            if b == 34:
                parts.append(self.text.byte_slice(run, self.pos))
                self.pos += 1
                return "".join(parts)
            if b < 32:
                self.fail("Invalid control character at", self.pos)
            if b != 92:
                self.pos += 1
                continue
            parts.append(self.text.byte_slice(run, self.pos))
            var esc = self.pos
            var e = self.at(self.pos + 1)
            self.pos += 2
            if e == 34:
                parts.append("\"")
            elif e == 92:
                parts.append("\\")
            elif e == 47:
                parts.append("/")
            elif e == 98:
                parts.append(str(char(8)))
            elif e == 102:
                parts.append(str(char(12)))
            elif e == 110:
                parts.append("\n")
            elif e == 114:
                parts.append("\r")
            elif e == 116:
                parts.append("\t")
            elif e == 117:
                var u = self.hex4(esc)
                if (
                    u >= 55296
                    and u <= 56319
                    and self.at(self.pos) == 92
                    and self.at(self.pos + 1) == 117
                ):
                    # a high surrogate, then a low one: one character
                    var back = self.pos
                    self.pos += 2
                    var lo = self.hex4(self.pos - 2)
                    if lo >= 56320 and lo <= 57343:
                        u = 65536 + (u - 55296) * 1024 + (lo - 56320)
                    else:
                        self.pos = back
                if u >= 55296 and u <= 57343:
                    u = 65533
                parts.append(str(char(u)))
            else:
                self.fail("Invalid \\escape", esc)
            run = self.pos

    def array(var self) -> Json throws ValueError:
        """Read an array at its `[`.

        returns: it.
        throws ValueError: bad syntax.
        """
        self.pos += 1
        var out: list[Json] = []
        self.skip_ws()
        if self.at(self.pos) == 93:
            self.pos += 1
            return JsonArray(out)
        while true:
            self.skip_ws()
            out.append(self.value())
            self.skip_ws()
            var b = self.at(self.pos)
            if b == 93:
                self.pos += 1
                return JsonArray(out)
            if b != 44:
                self.fail("Expecting ',' delimiter", self.pos)
            var comma = self.pos
            self.pos += 1
            self.skip_ws()
            if self.at(self.pos) == 93:
                self.fail("Illegal trailing comma before end of array", comma)

    def object(var self) -> Json throws ValueError:
        """Read an object at its `{`.

        returns: it.
        throws ValueError: bad syntax.
        """
        self.pos += 1
        var out: dict[str, Json] = {}
        self.skip_ws()
        if self.at(self.pos) == 125:
            self.pos += 1
            return JsonObject(out)
        while true:
            self.skip_ws()
            if self.at(self.pos) != 34:
                self.fail("Expecting property name enclosed in double quotes", self.pos)
            var k = self.string()
            self.skip_ws()
            if self.at(self.pos) != 58:
                self.fail("Expecting ':' delimiter", self.pos)
            self.pos += 1
            self.skip_ws()
            out[k] = self.value()
            self.skip_ws()
            var b = self.at(self.pos)
            if b == 125:
                self.pos += 1
                return JsonObject(out)
            if b != 44:
                self.fail("Expecting ',' delimiter", self.pos)
            var comma = self.pos
            self.pos += 1
            self.skip_ws()
            if self.at(self.pos) == 125:
                self.fail("Illegal trailing comma before end of object", comma)

def json_dumps(
    v: Json,
    indent: int = -1,
    ensure_ascii: bool = true,
    sort_keys: bool = false,
    separators: (str, str) = ("", ""),
) -> str:
    """Write a value as JSON text, as Python's `json.dumps`.

    v: the value.
    indent: -1 for one line; 0 or more puts each element and member on
        its own line, indented by that many spaces a level.
    ensure_ascii: escape every character beyond ASCII (and DEL) as
        `\\uXXXX`, a pair of surrogates above U+FFFF.
    sort_keys: write an object's members ordered by key.
    separators: the text between two items and between a key and its
        value (`(",", ":")`: the compact form); `("", "")`, the default,
        is Python's: `(", ", ": ")` on one line, `(",", ": ")` indented.
    returns: the text.
    """
    var out: list[str] = []
    var seps = separators
    if seps[0] == "" and seps[1] == "":
        seps = (", ", ": ")
        if indent >= 0:
            seps = (",", ": ")
    json_write(out, v, indent, ensure_ascii, sort_keys, seps, 0)
    return "".join(out)

def json_newline(out: var list[str], indent: int, level: int):
    """A newline and the indentation of a level (nothing on one line).

    out: the pieces.
    indent: the spaces a level (-1: one line).
    level: the level.
    """
    if indent >= 0:
        out.append("\n" + " " * (indent * level))

def json_write(
    out: var list[str],
    v: Json,
    indent: int,
    ensure_ascii: bool,
    sort_keys: bool,
    seps: (str, str),
    level: int,
):
    """Append a value's text.

    out: the pieces.
    v: the value.
    indent: as `json_dumps`.
    ensure_ascii: as `json_dumps`.
    sort_keys: as `json_dumps`.
    seps: the item and key separators.
    level: the nesting level.
    """
    var sep = seps[0]
    match v:
        case JsonNull:
            out.append("null")
        case JsonBool(b):
            if b:
                out.append("true")
            else:
                out.append("false")
        case JsonInt(n):
            out.append(str(n))
        case JsonFloat(f):
            out.append(json_float(f))
        case JsonStr(s):
            json_quote(out, s, ensure_ascii)
        case JsonArray(xs):
            if len(xs) == 0:
                out.append("[]")
                return
            out.append("[")
            for i, x in enumerate(xs):
                if i > 0:
                    out.append(sep)
                json_newline(out, indent, level + 1)
                json_write(out, x, indent, ensure_ascii, sort_keys, seps, level + 1)
            json_newline(out, indent, level)
            out.append("]")
        case JsonObject(d):
            if len(d) == 0:
                out.append("{}")
                return
            var keys = d.keys()
            if sort_keys:
                keys.sort()
            out.append("{")
            for i, k in enumerate(keys):
                if i > 0:
                    out.append(sep)
                json_newline(out, indent, level + 1)
                json_quote(out, k, ensure_ascii)
                out.append(seps[1])
                json_write(out, d[k], indent, ensure_ascii, sort_keys, seps, level + 1)
            json_newline(out, indent, level)
            out.append("}")

def json_float(f: float) -> str:
    """A float's JSON text: its `str`, `NaN`, `Infinity` or `-Infinity`.

    f: the number.
    returns: the text.
    """
    if f != f:
        return "NaN"
    if f == float("inf"):
        return "Infinity"
    if f == float("-inf"):
        return "-Infinity"
    return str(f)

def json_hex4(n: int) -> str:
    """`\\u` and four lowercase hex digits.

    n: the code unit (below 65536).
    returns: the escape.
    """
    var digits = "0123456789abcdef"
    return (
        "\\u"
        + str(digits[(n >> 12) & 15])
        + str(digits[(n >> 8) & 15])
        + str(digits[(n >> 4) & 15])
        + str(digits[n & 15])
    )

def json_quote(out: var list[str], s: str, ensure_ascii: bool):
    """Append a string quoted and escaped as Python's encoder does.

    out: the pieces.
    s: the string.
    ensure_ascii: escape beyond ASCII.
    """
    out.append("\"")
    var n = s.byte_len()
    var run = 0
    var i = 0
    while i < n:
        var b = int(s.byte(i))
        var esc = ""
        var width = 1
        if b == 34:
            esc = "\\\""
        elif b == 92:
            esc = "\\\\"
        elif b == 10:
            esc = "\\n"
        elif b == 13:
            esc = "\\r"
        elif b == 9:
            esc = "\\t"
        elif b == 8:
            esc = "\\b"
        elif b == 12:
            esc = "\\f"
        elif b < 32 or (ensure_ascii and b == 127):
            esc = json_hex4(b)
        elif ensure_ascii and b >= 128:
            # one UTF-8 sequence: its code point
            var cp = 0
            if b >= 240:
                width = 4
                cp = b & 7
            elif b >= 224:
                width = 3
                cp = b & 15
            else:
                width = 2
                cp = b & 31
            for k in range(1, width):
                cp = cp * 64 + (int(s.byte(i + k)) & 63)
            if cp >= 65536:
                var c = cp - 65536
                esc = json_hex4(55296 + (c >> 10)) + json_hex4(56320 + (c & 1023))
            else:
                esc = json_hex4(cp)
        if esc != "":
            if run < i:
                out.append(s.byte_slice(run, i))
            out.append(esc)
            run = i + width
        i += width
    if run < n:
        out.append(s.byte_slice(run, n))
    out.append("\"")
