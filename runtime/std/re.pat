# names: regex
# calls: fs fmt
"""std.re in Pat (typed MIR, milestone 6) for the compiled modes (the
interpreter keeps its own, the reference): POSIX extended regular
expressions. The C platform layer compiles a pattern and runs one match
(platform.c, `pat_re_compile`, `pat_re_exec`: `regex_t` and `regmatch_t`
differ between C libraries); the searching, the groups, the
replacement and the splitting are here. `Regex` replaces the checker's
opaque type of the name when the library is compiled with the
program."""

extern "C":
    fn __c_pat_re_compile(pattern: str, err: ptr[uint8], groups: ptr[int]) -> ptr[uint8]
    fn __c_pat_re_exec(re: ptr[uint8], text: ptr[uint8], at: int, len: int, m: ptr[int], n: int) -> int
    fn __c_regfree(re: ptr[uint8])
    fn __c_pat_re_check_text(re: ptr[uint8], text: ptr[uint8], len: int)

class Regex:
    """A compiled pattern.

    __re: the address of the C library's compiled pattern.
    __groups: the match and its groups: how many.
    """
    __re: int
    __groups: int

    def matches(self, s: str) -> bool:
        """Does the pattern occur in a string?

        s: the string.
        returns: whether it does.
        """
        unsafe:
            __c_pat_re_check_text(ptr_at(self.__re), __str_text(s), __str_bytes(s))
            var m: ptr[int] = alloc(2)
            var found = (
                __c_pat_re_exec(ptr_at(self.__re), __str_text(s), 0, __str_bytes(s), m, 1)
                != 0
            )
            m.free()
            return found

    def find(self, s: str) -> Option[str]:
        """The first match.

        s: the string.
        returns: Some(the match), or None.
        """
        unsafe:
            __c_pat_re_check_text(ptr_at(self.__re), __str_text(s), __str_bytes(s))
            var m: ptr[int] = alloc(3)
            var t = __str_text(s)
            var out: Option[str] = None
            if __re_next(ptr_at(self.__re), t, __str_bytes(s), m, 1):
                out = Some(__str_make(t.offset(m[1]), m[2] - m[1]))
            m.free()
            return out

    def groups(self, s: str) -> Option[list[str]]:
        """The first match, then each of its groups ("" for a group
        outside the match).

        s: the string.
        returns: Some(them), or None.
        """
        unsafe:
            __c_pat_re_check_text(ptr_at(self.__re), __str_text(s), __str_bytes(s))
            var m: ptr[int] = alloc(1 + 2 * self.__groups)
            var t = __str_text(s)
            if not __re_next(ptr_at(self.__re), t, __str_bytes(s), m, self.__groups):
                m.free()
                return None
            var gs: list[str] = []
            for g in range(self.__groups):
                if m[1 + 2 * g] < 0:
                    gs.append("")
                else:
                    gs.append(__str_make(t.offset(m[1 + 2 * g]), m[2 + 2 * g] - m[1 + 2 * g]))
            m.free()
            return Some(gs)

    def find_all(self, s: str) -> list[str]:
        """Every match, left to right, none overlapping.

        s: the string.
        returns: them.
        """
        var out: list[str] = []
        unsafe:
            __c_pat_re_check_text(ptr_at(self.__re), __str_text(s), __str_bytes(s))
            var m: ptr[int] = alloc(3)
            var t = __str_text(s)
            var n = __str_bytes(s)
            while __re_next(ptr_at(self.__re), t, n, m, 1):
                out.append(__str_make(t.offset(m[1]), m[2] - m[1]))
            m.free()
        return out

    def replace(self, s: str, repl: str) -> str:
        """Every match replaced, `\\0` to `\\9` in the replacement being the
        match and its groups and `\\\\` a backslash.

        s: the string.
        repl: the replacement.
        returns: the new string.
        """
        unsafe:
            var nm = self.__groups
            if nm > 10:
                nm = 10
            __c_pat_re_check_text(ptr_at(self.__re), __str_text(s), __str_bytes(s))
            var m: ptr[int] = alloc(1 + 2 * nm)
            var t = __str_text(s)
            var n = __str_bytes(s)
            var r = __str_text(repl)
            var rn = __str_bytes(repl)
            var b = __buf_new()
            var last = 0
            while __re_next(ptr_at(self.__re), t, n, m, nm):
                __buf_put(b, t.offset(last), m[1] - last)
                var i = 0
                while i < rn:
                    var c = int(r[i])
                    var d = -1
                    if i + 1 < rn:
                        d = int(r[i + 1])
                    if c == 92 and d >= 48 and d <= 57:
                        var g = d - 48
                        if g < nm and m[1 + 2 * g] >= 0:
                            __buf_put(b, t.offset(m[1 + 2 * g]), m[2 + 2 * g] - m[1 + 2 * g])
                        i += 2
                    elif c == 92 and d == 92:
                        __buf_byte(b, 92)
                        i += 2
                    else:
                        __buf_byte(b, c)
                        i += 1
                last = m[2]
            __buf_put(b, t.offset(last), n - last)
            m.free()
            return __buf_str(b)

    def split(self, s: str) -> list[str]:
        """The text between the matches.

        s: the string.
        returns: the pieces.
        """
        var out: list[str] = []
        unsafe:
            __c_pat_re_check_text(ptr_at(self.__re), __str_text(s), __str_bytes(s))
            var m: ptr[int] = alloc(3)
            var t = __str_text(s)
            var n = __str_bytes(s)
            var last = 0
            while __re_next(ptr_at(self.__re), t, n, m, 1):
                out.append(__str_make(t.offset(last), m[1] - last))
                last = m[2]
            out.append(__str_make(t.offset(last), n - last))
            m.free()
        return out

    @trait(Display)
    def fmt(self) -> str:
        """A pattern prints as the interpreter's does.

        returns: "<Regex>".
        """
        return "<Regex>"

    def drop(own self):
        """Free the compiled pattern."""
        unsafe:
            var re: ptr[uint8] = ptr_at(self.__re)
            __c_regfree(re)
            re.free()

def __re_next(re: ptr[uint8], t: ptr[uint8], n: int, m: ptr[int], nm: int) -> bool:
    """The next match at or after a position: its groups' byte offsets in
    pairs from word 1; the position (word 0) moves past it, one character
    further after an empty match.

    re: the compiled pattern.
    t: the text.
    n: its length in bytes.
    m: the position, then the groups' offsets (-1 for a group outside
        the match).
    nm: how many groups to report (the match counts as one).
    returns: whether there was a match.
    """
    unsafe:
        var at = m[0]
        if at > n:
            return false
        if __c_pat_re_exec(re, t, at, n, m.offset(1), nm) == 0:
            return false
        var so = m[1]
        var eo = m[2]
        if eo > so:
            m[0] = eo
        elif eo < n:
            m[0] = eo + __utf8_lead_width(int(t[eo]))
        else:
            m[0] = n + 1
        return true

def __utf8_lead_width(b: int) -> int:
    """The bytes of the UTF-8 sequence a byte starts (1 for a byte that
    starts none).

    b: the byte.
    returns: 1 to 4.
    """
    if b >= 240:
        return 4
    if b >= 224:
        return 3
    if b >= 192:
        return 2
    return 1

def __re_class_names(p: str) -> str:
    """The first character class name of a pattern (`[:alpha:]` inside a
    bracket expression) that is not ASCII letters, at most 16: the C
    library is not given one (Apple's overflows its stack on a long name
    of multibyte characters).

    p: the pattern.
    returns: the name, "" when every one is valid.
    """
    var n = p.byte_len()
    var i = 0
    var inb = false
    while i < n:
        var c = int(p.byte(i))
        if not inb:
            if c == 92:
                i += 2
                continue
            i += 1
            if c == 91:
                inb = true
                if i < n and int(p.byte(i)) == 94:
                    i += 1
                # a `]` first in the brackets is itself
                if i < n and int(p.byte(i)) == 93:
                    i += 1
            continue
        if c == 91 and i + 1 < n:
            var d = int(p.byte(i + 1))
            if d == 58 or d == 46 or d == 61:
                # `[:name:]`, `[.x.]`, `[=x=]`: to the delimiter and `]`
                var j = i + 2
                while j + 1 < n and not (int(p.byte(j)) == d and int(p.byte(j + 1)) == 93):
                    j += 1
                if j + 1 >= n:
                    return ""
                if d == 58:
                    var ok = j - i - 2 <= 16
                    for k in range(i + 2, j):
                        var b = int(p.byte(k))
                        if not ((b >= 65 and b <= 90) or (b >= 97 and b <= 122)):
                            ok = false
                    if not ok:
                        return p.byte_slice(i + 2, j)
                i = j + 2
                continue
        if c == 93:
            inb = false
        i += 1
    return ""

def __regex(pattern: str) -> Result[Regex, ValueError]:
    """`regex(pattern)`: a POSIX extended regular expression, compiled.

    pattern: the pattern.
    returns: the Regex, or a ValueError naming the C library's reason
        (or this library's: a NUL byte, a character class name that is
        not ASCII letters, at most 16).
    """
    for i in range(pattern.byte_len()):
        if pattern.byte(i) == uint8(0):
            return Err(
                ValueError(
                    f"invalid regex: the pattern holds a NUL byte (byte {i}), and the C library reads a pattern only up to its first NUL: remove it",
                ),
            )
    var bad = __re_class_names(pattern)
    if bad != "":
        return Err(
            ValueError(
                f"invalid regex `{pattern}`: the character class name `{bad}` is not ASCII letters, at most 16 ([:alpha:], [:digit:], [:space:], ...)",
            ),
        )
    unsafe:
        var err: ptr[uint8] = alloc(256)
        var groups: ptr[int] = alloc(1)
        var re = __c_pat_re_compile(pattern, err, groups)
        var g = groups[0]
        groups.free()
        if re.is_null():
            var why = __str_make(err, __c_strlen(err))
            err.free()
            return Err(ValueError(f"invalid regex `{pattern}`: {why}"))
        err.free()
        return Ok(Regex(re.addr(), g))
