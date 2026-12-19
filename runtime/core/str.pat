"""Strings in Pat (typed MIR, milestone 5): the operations the compiled
modes call on a `str`, over std.ptr and the runtime's string layout
(runtime.c: the box's word 2 is the text, NUL-terminated UTF-8; after
the box, its length in bytes and in code points, words 3 and 4). The
names start with `__`: the backends call them, a program does not."""

extern "C":
    fn __c_memcpy(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]
    fn __c_malloc(n: int) -> ptr[uint8]
    fn __c_memcmp(a: ptr[uint8], b: ptr[uint8], n: int) -> int32
    fn __c_memchr(s: ptr[uint8], c: int32, n: int) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_pat_retain(v: int) -> int
    fn __c_pat_parse_float_span(t: ptr[uint8], n: int) -> int
    fn __c_pat_utf8_count_valid(p: ptr[uint8], n: int) -> int
    fn __c_pat_release(v: int)
    fn __c_pat_utf8_lossy(p: ptr[uint8], n: int, dst: ptr[uint8]) -> int

def __str_box(bytes: int) -> ptr[int]:
    """A new string's box with room for its text inline (one allocation;
    a short string's from the runtime's free lists): the text's address
    and its length set, its NUL written, its code points left to the
    caller.

    bytes: the text's length.
    returns: the box, as words.
    """
    unsafe:
        # the text after the box's words and its length and code points
        # (runtime.c: Obj, StrMeta, then the text; str_inline)
        var o: ptr[int] = ptr_at(__box_new(3, 17 + bytes))
        var text: ptr[uint8] = ptr_at(o.addr() + 40)
        text[bytes] = uint8(0)
        o[2] = text.addr()
        o[3] = bytes
        return o

def __str_text(s: str) -> ptr[uint8]:
    """The text's bytes.

    s: the string.
    returns: the address of its UTF-8 text.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        return ptr_at(o[2])

def __str_bytes(s: str) -> int:
    """The text's length in bytes.

    s: the string.
    returns: its length in bytes.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        return o[3]

def __utf8_width(c: char) -> int:
    """The bytes of a character's UTF-8 sequence.

    c: the character.
    returns: 1 to 4.
    """
    var cp = __bits(c)
    if cp < 128:
        return 1
    if cp < 2048:
        return 2
    if cp < 65536:
        return 3
    return 4

def __str_char_at(t: ptr[uint8], p: int) -> char:
    """The character whose UTF-8 sequence starts at a byte: an ASCII byte
    inline, a longer sequence decoded out of line.

    t: the text.
    p: the byte's position.
    returns: the character.
    """
    unsafe:
        var b = int(t[p])
        if b < 128:
            var c: char = __from_bits(b)
            return c
        return __str_char_slow(t, p)

def __str_char_slow(t: ptr[uint8], p: int) -> char:
    """The character of a multi-byte UTF-8 sequence. A sequence cut
    short (a byte that does not continue it: the text's closing NUL at
    the latest) is U+FFFD, read no further: a string's text is
    well-formed, this keeps a slip within its bytes.

    t: the text.
    p: the sequence's first byte.
    returns: the character.
    """
    unsafe:
        var cp = int(t[p])
        var b1 = int(t[p + 1])
        var c: char = __from_bits(65533)
        if b1 & 192 != 128:
            return c
        if cp < 224:
            cp = ((cp & 31) << 6) | (b1 & 63)
        else:
            var b2 = int(t[p + 2])
            if b2 & 192 != 128:
                return c
            if cp < 240:
                cp = ((cp & 15) << 12) | ((b1 & 63) << 6) | (b2 & 63)
            else:
                var b3 = int(t[p + 3])
                if b3 & 192 != 128:
                    return c
                cp = ((cp & 7) << 18) | ((b1 & 63) << 12) | ((b2 & 63) << 6) | (b3 & 63)
        c = __from_bits(cp)
        return c

def __str_make(t: ptr[uint8], bytes: int) -> str:
    """A new string of a run of UTF-8 bytes (copied).

    t: the bytes.
    bytes: how many.
    returns: the string.
    """
    unsafe:
        var o = __str_box(bytes)
        var text: ptr[uint8] = ptr_at(o[2])
        __c_memcpy(text, t, bytes)
        o[4] = __utf8_count(text, bytes)
        return __from_addr(o.addr())

def __bytes_make(t: ptr[uint8], n: int) -> list[uint8]:
    """`p.to_bytes(n)`: a new list of a run of bytes (copied at once).

    t: the bytes.
    n: how many (none when not positive).
    returns: the list.
    """
    var out: list[uint8] = __list_new()
    if n <= 0:
        return out
    __list_reserve(out, n)
    unsafe:
        var d = __list_data(out)
        var items: ptr[uint8] = ptr_at(d[0])
        __c_memcpy(items, t, n)
        d[1] = n
    return out

def __embed_bytes(hex: str) -> list[uint8]:
    """`embed_bytes("path")` as the compiler lowers it: the file's bytes,
    from their hexadecimal text (two lower-case digits a byte).

    hex: the digits.
    returns: the bytes.
    """
    var n = hex.byte_len() // 2
    var out: list[uint8] = __list_new()
    if n <= 0:
        return out
    __list_reserve(out, n)
    unsafe:
        var d = __list_data(out)
        var items: ptr[uint8] = ptr_at(d[0])
        for i in range(n):
            var hi = int(hex.byte(2 * i))
            var lo = int(hex.byte(2 * i + 1))
            hi = hi - 87 if hi >= 97 else hi - 48
            lo = lo - 87 if lo >= 97 else lo - 48
            items[i] = uint8(hi * 16 + lo)
        d[1] = n
    return out

def __str_make_lossy(t: ptr[uint8], bytes: int) -> str:
    """A new string of bytes from outside the program (a file, a
    stream, a socket, a terminal, a process; copied): UTF-8, each
    ill-formed sequence replaced by U+FFFD (Python's
    `errors="replace"`), so the string's text is well-formed.

    t: the bytes.
    bytes: how many.
    returns: the string.
    """
    unsafe:
        var s = __str_box(bytes)
        var u: ptr[uint8] = ptr_at(s[2])
        __c_memcpy(u, t, bytes)
        # ASCII (no byte's high bit set) is well-formed, a code point a
        # byte: the copy's words (it is word-aligned) OR-ed, then its
        # last bytes; other text is checked and counted in one pass
        var words: ptr[int] = ptr_at(u.addr())
        var acc = 0
        var i = 0
        while i.wrapping_add(8) <= bytes:
            acc = acc | words[i >> 3]
            i = i.wrapping_add(8)
        while i < bytes:
            acc = acc | int(u[i])
            i = i.wrapping_add(1)
        var cps = bytes
        # 0x8080808080808080: each byte's high bit
        if acc & -9187201950435737472 != 0:
            cps = __c_pat_utf8_count_valid(u, bytes)
        if cps >= 0:
            s[4] = cps
            return __from_addr(s.addr())
        # ill-formed: the copy is dropped, the text made anew
        s[4] = 0
        __c_pat_release(s.addr())
        var m = __c_pat_utf8_lossy(t, bytes, null())
        var o = __str_box(m)
        var text: ptr[uint8] = ptr_at(o[2])
        __c_pat_utf8_lossy(t, bytes, text)
        o[4] = __utf8_count(text, m)
        return __from_addr(o.addr())

def __utf8_count(t: ptr[uint8], bytes: int) -> int:
    """The code points of a run of UTF-8 bytes: eight at a time while
    they are ASCII (no high bit in the word).

    t: the bytes, word-aligned.
    bytes: how many.
    returns: the count.
    """
    unsafe:
        var words: ptr[int] = ptr_at(t.addr())
        # wrapping steps: no overflow below the length
        var cps = 0
        var i = 0
        while i.wrapping_add(8) <= bytes:
            # 0x8080808080808080: each byte's high bit
            if words[i >> 3] & -9187201950435737472 == 0:
                cps = cps.wrapping_add(8)
            else:
                for k in range(8):
                    if int(t[i.wrapping_add(k)]) & 192 != 128:
                        cps = cps.wrapping_add(1)
            i = i.wrapping_add(8)
        while i < bytes:
            if int(t[i]) & 192 != 128:
                cps = cps.wrapping_add(1)
            i = i.wrapping_add(1)
        return cps

def __str_same(t: ptr[uint8], u: ptr[uint8], n: int) -> bool:
    """Are two runs of bytes equal?

    t: one.
    u: the other.
    n: their length.
    returns: whether every byte is.
    """
    unsafe:
        for i in range(n):
            if t[i] != u[i]:
                return false
        return true

def __str_len(s: str) -> int:
    """`len(s)`: its code points.

    s: the string.
    returns: how many.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        return o[4]

def __str_index(s: str, i: int) -> char:
    """`s[i]`: the character at a code point's index (from the end when
    negative).

    s: the string.
    i: the index.
    returns: the character.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        var n = o[4]
        var j = i
        if j < 0:
            j += n
        if j < 0 or j >= n:
            panic("IndexError: string index out of bounds")
        var t = __str_text(s)
        if o[3] == n:
            var c: char = __from_bits(int(t[j]))
            return c
        return __str_char_at(t, __str_byte_of(s, j))

def __char_of(i: int) -> char:
    """`char(i)`: the character of a code point (not a surrogate).

    i: the code point.
    returns: the character.
    """
    if i < 0 or i > 1114111 or (i >= 55296 and i <= 57343):
        panic("TypeError: not a valid char code point")
    var c: char = __from_bits(i)
    return c

def __str_eq(a: str, b: str) -> bool:
    """`a == b` of strings: the same bytes.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    unsafe:
        var n = __str_bytes(a)
        if n != __str_bytes(b):
            return false
        return int(__c_memcmp(__str_text(a), __str_text(b), n)) == 0

def __char_str(c: char) -> str:
    """A char as a string of it (`c + 'b'`, `s + c`).

    c: the char.
    returns: the string.
    """
    return f"{c}"

def __str_hash(s: str) -> int:
    """A string key's hash, as the runtime's (runtime.c, hash_bytes:
    FNV-1a over the bytes up to a NUL, then mixed).

    s: the string.
    returns: the hash.
    """
    unsafe:
        var t = __str_text(s)
        var n = __str_bytes(s)
        var h = 1469598103934665603
        var i = 0
        while i < n:
            var b = int(t[i])
            if b == 0:
                break
            h = (h ^ b).wrapping_mul(1099511628211)
            i += 1
        return __mix64(h)

def __str_cmp(a: str, b: str) -> int:
    """The order of two strings: their bytes', a prefix first (C's
    `strcmp`, the interpreter's).

    a: one.
    b: the other.
    returns: negative, zero or positive.
    """
    unsafe:
        var na = __str_bytes(a)
        var nb = __str_bytes(b)
        var n = na
        if nb < n:
            n = nb
        var c = int(__c_memcmp(__str_text(a), __str_text(b), n))
        if c != 0:
            return c
        return na - nb

def __str_contains(s: str, sub: str) -> bool:
    """`sub in s`: a substring.

    s: the string.
    sub: the substring.
    returns: whether s holds it.
    """
    unsafe:
        var n = __str_bytes(s)
        var m = __str_bytes(sub)
        var t = __str_text(s)
        var u = __str_text(sub)
        var i = 0
        while i + m <= n:
            if int(__c_memcmp(t.offset(i), u, m)) == 0:
                return true
            i += 1
        return false

def __str_has_char(s: str, c: char) -> bool:
    """`c in s` of a char: whether s holds the character.

    s: the string.
    c: the character.
    returns: whether s holds it.
    """
    var k = int(c)
    var n = __str_bytes(s)
    var t = __str_text(s)
    unsafe:
        var i = 0
        if k < 128:
            # an ASCII byte is never part of a longer sequence
            while i < n:
                if int(t[i]) == k:
                    return true
                i += 1
            return false
        while i < n:
            var d = __str_char_at(t, i)
            if d == c:
                return true
            i += __utf8_width(d)
        return false

def __str_starts_with(s: str, prefix: str) -> bool:
    """`s.starts_with(prefix)`.

    s: the string.
    prefix: the start sought.
    returns: whether s begins with it.
    """
    var n = __str_bytes(prefix)
    if n > __str_bytes(s):
        return false
    return __str_same(__str_text(s), __str_text(prefix), n)

def __str_ends_with(s: str, suffix: str) -> bool:
    """`s.ends_with(suffix)`.

    s: the string.
    suffix: the end sought.
    returns: whether s ends with it.
    """
    var n = __str_bytes(suffix)
    var m = __str_bytes(s)
    if n > m:
        return false
    unsafe:
        return __str_same(__str_text(s).offset(m - n), __str_text(suffix), n)

def __is_blank(b: int) -> bool:
    """Is a byte one `trim` removes (a space, a tab, a newline, a carriage
    return)?

    b: the byte.
    returns: whether it is.
    """
    return b == 32 or b == 9 or b == 10 or b == 13

def __str_trim(s: str) -> str:
    """`s.trim()`: without its leading and trailing blanks.

    s: the string.
    returns: the trimmed string.
    """
    var t = __str_text(s)
    var lo = 0
    var hi = __str_bytes(s)
    unsafe:
        while lo < hi and __is_blank(int(t[lo])):
            lo += 1
        while hi > lo and __is_blank(int(t[hi - 1])):
            hi -= 1
        return __str_make(t.offset(lo), hi - lo)

def __str_trim_start(s: str) -> str:
    """`s.trim_start()`: without its leading blanks.

    s: the string.
    returns: the trimmed string.
    """
    var t = __str_text(s)
    var lo = 0
    var hi = __str_bytes(s)
    unsafe:
        while lo < hi and __is_blank(int(t[lo])):
            lo += 1
        return __str_make(t.offset(lo), hi - lo)

def __str_trim_end(s: str) -> str:
    """`s.trim_end()`: without its trailing blanks.

    s: the string.
    returns: the trimmed string.
    """
    var t = __str_text(s)
    var hi = __str_bytes(s)
    unsafe:
        while hi > 0 and __is_blank(int(t[hi - 1])):
            hi -= 1
        return __str_make(t, hi)

def __float_text(t: str) -> bool:
    """Does a text spell a float: [+-] digits [. digits] or [+-] . digits,
    then an optional exponent [eE] [+-] digits?

    t: the text (trimmed).
    returns: whether it does.
    """
    var n = __str_bytes(t)
    var i = 0
    if i < n and (t.byte(i) == 43 or t.byte(i) == 45):
        i += 1
    var digits = 0
    while i < n and t.byte(i) >= 48 and t.byte(i) <= 57:
        i += 1
        digits += 1
    if i < n and t.byte(i) == 46:
        i += 1
        while i < n and t.byte(i) >= 48 and t.byte(i) <= 57:
            i += 1
            digits += 1
    if digits == 0:
        return false
    if i < n and (t.byte(i) == 101 or t.byte(i) == 69):
        i += 1
        if i < n and (t.byte(i) == 43 or t.byte(i) == 45):
            i += 1
        var ed = 0
        while i < n and t.byte(i) >= 48 and t.byte(i) <= 57:
            i += 1
            ed += 1
        if ed == 0:
            return false
    return i == n

def __lower_ascii(t: str) -> str:
    """ASCII letters lowered.

    t: the text.
    returns: the lowered text.
    """
    var out = ""
    for i in range(__str_bytes(t)):
        var b = int(t.byte(i))
        if b >= 65 and b <= 90:
            b = b + 32
        out = out + str(char(b))
    return out

def __str_parse_float(s: str) -> Option[float]:
    """`s.parse_float()`: the float a text spells (Python's float(): blanks
    around, inf / infinity / nan in any case), or None.

    s: the text.
    returns: the float, or None.
    """
    var t = __str_trim(s)
    var sign = 1.0
    var body = t
    if __str_bytes(t) > 0 and (t.byte(0) == 43 or t.byte(0) == 45):
        if t.byte(0) == 45:
            sign = -1.0
        body = t.byte_slice(1, __str_bytes(t))
    var low = __lower_ascii(body)
    if low == "inf" or low == "infinity":
        return Some(sign * inf)
    if low == "nan":
        # float("-nan")'s bits: the sign bit set
        if sign < 0.0:
            return Some(__from_bits(-2251799813685248))
        return Some(nan)
    if not __float_text(t):
        return None
    return Some(float(t))

def __ptr_parse_float(p: ptr[uint8], i: int, j: int) -> Option[float]:
    """`p.parse_float(i, j)`: the float the bytes i to j spell, the whole
    range (runtime.c, pat_parse_float_span), or None.

    p: the bytes.
    i: the first.
    j: past the last.
    returns: the float, or None.
    """
    unsafe:
        # its bits; a signaling NaN, which no text gives, for none
        var b = __c_pat_parse_float_span(p.offset(i), j - i)
        if b == 9218868437227405313:
            return None
        var x: float = __from_bits(b)
        return Some(x)

def __str_parse_int(s: str) -> Option[int]:
    """`s.parse_int()`: the int a text spells ([+-] digits, blanks
    around), or None (also beyond the 64-bit range).

    s: the text.
    returns: the int, or None.
    """
    var t = __str_trim(s)
    var n = __str_bytes(t)
    var i = 0
    var neg = false
    if n > 0 and (t.byte(0) == 43 or t.byte(0) == 45):
        neg = t.byte(0) == 45
        i = 1
    if i == n:
        return None
    var v = 0
    while i < n:
        var b = int(t.byte(i))
        if b < 48 or b > 57:
            return None
        # accumulate negatively: the most negative int fits
        match v.checked_mul(10):
            case Some(m):
                match m.checked_sub(b - 48):
                    case Some(r):
                        v = r
                    case None:
                        return None
            case None:
                return None
        i += 1
    if neg:
        return Some(v)
    match v.checked_mul(-1):
        case Some(p):
            return Some(p)
        case None:
            return None

def __str_reversed(s: str) -> str:
    """`s.reversed()`: the code points in reverse order (each UTF-8
    sequence copied whole to its mirrored place).

    s: the string.
    returns: the reversed string.
    """
    var t = __str_text(s)
    var n = __str_bytes(s)
    unsafe:
        var o = __str_box(n)
        var out: ptr[uint8] = ptr_at(o[2])
        var src: ptr[int] = ptr_at(__addr(s))
        if src[4] == n:
            # ASCII (one byte a code point): the bytes mirrored; wrapping
            # steps, no overflow below the length
            var last = n.wrapping_sub(1)
            var i = 0
            while i < n:
                out[last.wrapping_sub(i)] = t[i]
                i = i.wrapping_add(1)
            o[4] = n
            return __from_addr(o.addr())
        var p = 0
        while p < n:
            var b = int(t[p])
            var w = 1
            if b >= 240:
                w = 4
            elif b >= 224:
                w = 3
            elif b >= 192:
                w = 2
            for k in range(w):
                out[n - p - w + k] = t[p + k]
            p += w
        o[4] = src[4]
        return __from_addr(o.addr())

def __str_join(sep: str, xs: list[str]) -> str:
    """`sep.join(xs)`: the strings in order, the separator between two
    (one allocation).

    sep: the separator.
    xs: the strings.
    returns: the joined string.
    """
    var n = __list_len(xs)
    var m = __str_bytes(sep)
    var total = 0
    for i in range(n):
        total += __str_bytes(__list_get(xs, i))
    if n > 1:
        total += m * (n - 1)
    unsafe:
        var o = __str_box(total)
        var text: ptr[uint8] = ptr_at(o[2])
        var at = 0
        for i in range(n):
            if i > 0:
                __c_memcpy(text.offset(at), __str_text(sep), m)
                at += m
            var x = __list_get(xs, i)
            var b = __str_bytes(x)
            __c_memcpy(text.offset(at), __str_text(x), b)
            at += b
        o[4] = __utf8_count(text, total)
        return __from_addr(o.addr())

def __str_byte_of(s: str, i: int) -> int:
    """The byte position of a code point (the length past the last).

    s: the string.
    i: the code point's index, 0 to its count.
    returns: its byte position.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        var n = o[3]
        if n == o[4]:
            return i
        var t = __str_text(s)
        var p = 0
        # never past the text's bytes (a string's text is well-formed:
        # this keeps a slip within them)
        for k in range(i):
            if p >= n:
                return n
            p += __utf8_width(__str_char_at(t, p))
        return p if p < n else n

def __str_slice(s: str, lo: int, hi: int) -> str:
    """`s[lo:hi]`, `s.slice(lo, hi)`: the code points between two
    positions, each counted from the end when negative and clamped to the
    string (none when the first is not before the last), as Python's.

    s: the string.
    lo: the first.
    hi: past the last.
    returns: the substring.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        var n = o[4]
        var a = lo
        var b = hi
        if a < 0:
            a = 0 if a < -n else a + n
        if a > n:
            a = n
        if b < 0:
            b = 0 if b < -n else b + n
        if b > n:
            b = n
        if b < a:
            b = a
        var start = __str_byte_of(s, a)
        var end = __str_byte_of(s, b)
        return __str_make(__str_text(s).offset(start), end - start)

def __str_ascii_case(s: str, lo: int, hi: int, delta: int) -> str:
    """A copy with the bytes from lo to hi shifted by delta (ASCII
    letters to the other case; every other byte as it is).

    s: the string.
    lo: the first byte changed.
    hi: the last byte changed.
    delta: what is added to it.
    returns: the new string.
    """
    var n = __str_bytes(s)
    var t = __str_text(s)
    unsafe:
        var o = __str_box(n)
        var out: ptr[uint8] = ptr_at(o[2])
        var i = 0
        while i < n:
            var c = int(t[i])
            if c >= lo and c <= hi:
                c = c.wrapping_add(delta)
            out[i] = uint8(c)
            i = i.wrapping_add(1)
        var src: ptr[int] = ptr_at(__addr(s))
        o[4] = src[4]
        return __from_addr(o.addr())

def __str_lower(s: str) -> str:
    """`s.lower()`: A to Z as a to z.

    s: the string.
    returns: the new string.
    """
    return __str_ascii_case(s, 65, 90, 32)

def __str_upper(s: str) -> str:
    """`s.upper()`: a to z as A to Z.

    s: the string.
    returns: the new string.
    """
    return __str_ascii_case(s, 97, 122, -32)

def __str_replace(s: str, old: str, new: str) -> str:
    """`s.replace(old, new)`: every occurrence of old, leftmost first and
    not overlapping, as new; an empty old: new before each character and
    at the end (Python's).

    s: the string.
    old: what is replaced.
    new: its replacement.
    returns: the new string.
    """
    return __str_join(new, __str_split(s, old))

def __str_split(s: str, sep: str) -> list[str]:
    """`s.split(sep)`: the parts between the separator's occurrences (an
    empty separator: each character, between two empty parts).

    s: the string.
    sep: the separator.
    returns: the parts, in order.
    """
    var out: list[str] = __list_new()
    var t = __str_text(s)
    var n = __str_bytes(s)
    var d = __str_text(sep)
    var m = __str_bytes(sep)
    unsafe:
        if m == 0:
            # an empty separator: an empty part, each character, an
            # empty part (the interpreter's, Rust's `str::split`)
            __list_append(out, __str_make(t, 0))
            var p = 0
            while p < n:
                var w = __utf8_width(__str_char_at(t, p))
                __list_append(out, __str_make(t.offset(p), w))
                p += w
            __list_append(out, __str_make(t, 0))
            return out
        var start = 0
        var p = 0
        while p + m <= n:
            if __str_same(t.offset(p), d, m):
                __list_append(out, __str_make(t.offset(start), p - start))
                p += m
                start = p
            else:
                p += 1
        __list_append(out, __str_make(t.offset(start), n - start))
    return out

def __str_byte(s: str, i: int) -> uint8:
    """`s.byte(i)`: the byte at a byte offset (from the end when
    negative).

    s: the string.
    i: the offset.
    returns: the byte.
    """
    unsafe:
        var n = __str_bytes(s)
        var j = i
        if j < 0:
            j += n
        if j < 0 or j >= n:
            panic("IndexError: string byte offset out of bounds")
        return __str_text(s)[j]

def __str_find(s: str, sub: str) -> int:
    """`s.find(sub)`: the first occurrence's byte offset.

    s: the string.
    sub: the substring sought.
    returns: its offset, -1 when s does not hold it.
    """
    return __str_find_from(s, sub, 0)

def __str_find_from(s: str, sub: str, start: int) -> int:
    """`s.find_from(sub, start)`: the first occurrence at or after a byte
    offset; its first byte found by `memchr`, the rest compared.

    s: the string.
    sub: the substring sought.
    start: the offset the search starts at (a negative one is 0).
    returns: its offset, -1 when s does not hold it there.
    """
    unsafe:
        var n = __str_bytes(s)
        var m = __str_bytes(sub)
        var i = start
        if i < 0:
            i = 0
        if i + m > n:
            return -1
        if m == 0:
            return i
        var t = __str_text(s)
        var u = __str_text(sub)
        var first = int32(u[0])
        # the last offset an occurrence can start at
        var last = n - m
        while i <= last:
            var p = __c_memchr(t.offset(i), first, last - i + 1)
            if p.is_null():
                return -1
            i = p.addr() - t.addr()
            if m == 1 or int(__c_memcmp(p.offset(1), u.offset(1), m - 1)) == 0:
                return i
            i += 1
        return -1

def __str_boundary(t: ptr[uint8], n: int, p: int) -> bool:
    """Does a character start at a byte offset (or the text end there)?

    t: the text.
    n: its length in bytes.
    p: the offset, 0 to n.
    returns: whether p is not inside a UTF-8 sequence.
    """
    unsafe:
        return p == n or int(t[p]) & 192 != 128

def __str_byte_slice(s: str, lo: int, hi: int) -> str:
    """`s.byte_slice(lo, hi)`: the bytes between two byte offsets, as
    `__str_slice` takes its bounds; both must fall between characters.

    s: the string.
    lo: the first.
    hi: past the last.
    returns: the substring.
    """
    var n = __str_bytes(s)
    var a = lo
    var b = hi
    if a < 0:
        a = 0 if a < -n else a + n
    if a > n:
        a = n
    if b < 0:
        b = 0 if b < -n else b + n
    if b > n:
        b = n
    if b < a:
        b = a
    var t = __str_text(s)
    if not __str_boundary(t, n, a) or not __str_boundary(t, n, b):
        panic("IndexError: byte offset inside a character")
    unsafe:
        return __str_make(t.offset(a), b - a)

def __ascii_class(k: int, cls: int) -> bool:
    """Is a code point in an ASCII class: 0 a digit, 1 a letter, 2 a
    letter or a digit, 3 whitespace (Python's on ASCII: tab, newline,
    vertical tab, form feed, carriage return, 0x1c to 0x1f, space), 4 an
    upper-case letter, 5 a lower-case one? A code point beyond ASCII is
    in none.

    k: the code point.
    cls: the class.
    returns: whether it is.
    """
    if cls == 0:
        return k >= 48 and k <= 57
    if cls == 1:
        return (k >= 65 and k <= 90) or (k >= 97 and k <= 122)
    if cls == 2:
        return (k >= 48 and k <= 57) or (k >= 65 and k <= 90) or (k >= 97 and k <= 122)
    if cls == 3:
        return k == 32 or (k >= 9 and k <= 13) or (k >= 28 and k <= 31)
    if cls == 4:
        return k >= 65 and k <= 90
    return k >= 97 and k <= 122

def __str_all_class(s: str, cls: int) -> bool:
    """Is s not empty and every character of it in an ASCII class
    (`__ascii_class`)? A byte beyond ASCII belongs to a character beyond
    ASCII, in no class.

    s: the string.
    cls: the class.
    returns: whether it is.
    """
    var n = __str_bytes(s)
    if n == 0:
        return false
    var t = __str_text(s)
    unsafe:
        var i = 0
        while i < n:
            if not __ascii_class(int(t[i]), cls):
                return false
            i += 1
    return true

def __str_cased(s: str, cls: int) -> bool:
    """`s.isupper()` (cls 4), `s.islower()` (cls 5): at least one ASCII
    letter, all in that case.

    s: the string.
    cls: the case's class.
    returns: whether it is.
    """
    var other = 9 - cls
    var n = __str_bytes(s)
    var t = __str_text(s)
    var cased = false
    unsafe:
        var i = 0
        while i < n:
            var k = int(t[i])
            if __ascii_class(k, other):
                return false
            if __ascii_class(k, cls):
                cased = true
            i += 1
    return cased

def __str_isdigit(s: str) -> bool:
    """`s.isdigit()`: not empty, every character 0 to 9.

    s: the string.
    returns: whether it is.
    """
    return __str_all_class(s, 0)

def __str_isalpha(s: str) -> bool:
    """`s.isalpha()`: not empty, every character an ASCII letter.

    s: the string.
    returns: whether it is.
    """
    return __str_all_class(s, 1)

def __str_isalnum(s: str) -> bool:
    """`s.isalnum()`: not empty, every character an ASCII letter or digit.

    s: the string.
    returns: whether it is.
    """
    return __str_all_class(s, 2)

def __str_isspace(s: str) -> bool:
    """`s.isspace()`: not empty, every character ASCII whitespace.

    s: the string.
    returns: whether it is.
    """
    return __str_all_class(s, 3)

def __str_isupper(s: str) -> bool:
    """`s.isupper()`: an ASCII upper-case letter, no lower-case one.

    s: the string.
    returns: whether it is.
    """
    return __str_cased(s, 4)

def __str_islower(s: str) -> bool:
    """`s.islower()`: an ASCII lower-case letter, no upper-case one.

    s: the string.
    returns: whether it is.
    """
    return __str_cased(s, 5)

def __char_isdigit(c: char) -> bool:
    """`c.isdigit()`: 0 to 9.

    c: the character.
    returns: whether it is.
    """
    return __ascii_class(int(c), 0)

def __char_isalpha(c: char) -> bool:
    """`c.isalpha()`: an ASCII letter.

    c: the character.
    returns: whether it is.
    """
    return __ascii_class(int(c), 1)

def __char_isalnum(c: char) -> bool:
    """`c.isalnum()`: an ASCII letter or digit.

    c: the character.
    returns: whether it is.
    """
    return __ascii_class(int(c), 2)

def __char_isspace(c: char) -> bool:
    """`c.isspace()`: ASCII whitespace.

    c: the character.
    returns: whether it is.
    """
    return __ascii_class(int(c), 3)

def __char_isupper(c: char) -> bool:
    """`c.isupper()`: an ASCII upper-case letter.

    c: the character.
    returns: whether it is.
    """
    return __ascii_class(int(c), 4)

def __char_islower(c: char) -> bool:
    """`c.islower()`: an ASCII lower-case letter.

    c: the character.
    returns: whether it is.
    """
    return __ascii_class(int(c), 5)
