# names: print eprint str Display Add
# calls: fs
# (`Display`: an f-string's pieces; `Add`: `+`)
"""Formatting in Pat (typed MIR, milestone 7): `print`, `eprint`,
`str(x)` and the pieces of an f-string for the compiled modes, at each
value's static type (the interpreter formats its own values, the
reference). A value is formatted into a byte buffer; a printed line is
written with one `fwrite`, so lines of concurrent tasks never mix.

`__fmt_value(b, x)` is the compiler's: the MIR rewrite (src/mir_lib.rs)
turns it into the formatter of x's type once the type is known — a
scalar's below, an instance of a container's, a class's `Display` impl,
or the runtime's display of a box for anything else. The names start
with `__`: the backends call them, a program does not.
"""

extern "C":
    fn __c_pat_fmt_float(x: float, tag: int, out: ptr[uint8]) -> int
    fn __c_pat_stdio(which: int) -> ptr[uint8]
    fn __c_pat_display(v: int) -> int
    fn __c_pat_release(v: int)
    fn __c_pat_str_append(a: int, b: int) -> int

def __buf_new() -> ptr[int]:
    """An empty byte buffer: its words are the bytes' address, the length
    and the capacity.

    returns: it.
    """
    unsafe:
        var b: ptr[int] = alloc(3)
        var t: ptr[uint8] = alloc(64)
        b[0] = t.addr()
        b[2] = 64
        return b

def __buf_room(b: ptr[int], n: int) -> ptr[uint8]:
    """Make room for more bytes.

    b: the buffer.
    n: how many.
    returns: where they go (the buffer's end).
    """
    unsafe:
        var t: ptr[uint8] = ptr_at(b[0])
        if b[2] - b[1] < n:
            var cap = b[2] * 2
            while cap - b[1] < n:
                cap = cap * 2
            t = t.resize(cap)
            b[0] = t.addr()
            b[2] = cap
        return t.offset(b[1])

def __buf_byte(b: ptr[int], x: int):
    """Append a byte.

    b: the buffer.
    x: the byte.
    """
    unsafe:
        var at = __buf_room(b, 1)
        at[0] = uint8(x)
        b[1] = b[1] + 1

def __buf_put(b: ptr[int], t: ptr[uint8], n: int):
    """Append bytes.

    b: the buffer.
    t: the bytes.
    n: how many.
    """
    unsafe:
        __c_memcpy(__buf_room(b, n), t, n)
        b[1] = b[1] + n

def __buf_str(b: ptr[int]) -> str:
    """The buffer's bytes as a string; the buffer is freed.

    b: the buffer.
    returns: the string.
    """
    unsafe:
        var t: ptr[uint8] = ptr_at(b[0])
        var s = __str_make(t, b[1])
        t.free()
        b.free()
        return s

def __print_buf(b: ptr[int], err: bool):
    """Write a buffer and a newline to standard output (or, `err`,
    standard error after flushing standard output); the buffer is freed.

    b: the buffer.
    err: whether to standard error.
    """
    __buf_byte(b, 10)
    unsafe:
        var t: ptr[uint8] = ptr_at(b[0])
        if err:
            __c_fflush(__c_pat_stdio(1))
            __c_fwrite(t, 1, b[1], __c_pat_stdio(2))
        else:
            __c_fwrite(t, 1, b[1], __c_pat_stdio(1))
        t.free()
        b.free()

def __fmt_str(b: ptr[int], s: str):
    """A string, as it is.

    b: the buffer.
    s: the string.
    """
    unsafe:
        __buf_put(b, __str_text(s), __str_bytes(s))

def __fmt_int(b: ptr[int], i: int):
    """An integer in decimal.

    b: the buffer.
    i: the integer.
    """
    if i == -9223372036854775807 - 1:
        __fmt_str(b, "-9223372036854775808")
        return
    unsafe:
        var n = i
        if n < 0:
            __buf_byte(b, 45)
            n = -n
        var digits = 1
        var q = n / 10
        while q > 0:
            digits += 1
            q = q / 10
        var at = __buf_room(b, digits)
        var k = digits - 1
        while k >= 0:
            at[k] = uint8(48 + n % 10)
            n = n / 10
            k -= 1
        b[1] = b[1] + digits

def __fmt_float(b: ptr[int], f: float):
    """A float: an integral one below 1e16 with `.0`, any other in the
    shortest form that reads back the same (`1e+16` from 1e16), `inf`, `-inf` and `nan` (of either sign)
    (runtime.c, `pat_fmt_float`).

    b: the buffer.
    f: the float.
    """
    __fmt_float_at(b, f, 1)

def __fmt_float_at(b: ptr[int], f: float, tag: int):
    """A float of a width (runtime.c's box tag: 1 a float, 34 a float32,
    32 a float16, 33 a bfloat16): the shortest form that reads back the
    same at that width.

    b: the buffer.
    f: the value, widened to a float.
    tag: its type's tag.
    """
    unsafe:
        var at = __buf_room(b, 400)
        b[1] = b[1] + __c_pat_fmt_float(f, tag, at)

def __fmt_float32(b: ptr[int], x: float32):
    """A float32, in the shortest form that reads back the same.

    b: the buffer.
    x: the value.
    """
    __fmt_float_at(b, float(x), 34)

def __fmt_float16(b: ptr[int], x: float16):
    """A float16, in the shortest form that reads back the same.

    b: the buffer.
    x: the value.
    """
    __fmt_float_at(b, float(x), 32)

def __fmt_bfloat16(b: ptr[int], x: bfloat16):
    """A bfloat16, in the shortest form that reads back the same.

    b: the buffer.
    x: the value.
    """
    __fmt_float_at(b, float(x), 33)

def __fmt_uint64(b: ptr[int], x: uint64):
    """A uint64 in decimal (above int's range too).

    b: the buffer.
    x: the value.
    """
    var high = x / uint64(10)
    if high > uint64(0):
        __fmt_int(b, int(high))
    __buf_byte(b, 48 + int(x - high * uint64(10)))

def __fmt_error[E](b: ptr[int], e: E):
    """A builtin error: `ValueError("bad")` (runtime.c's ExceptionData:
    the type's name, then the message, C strings).

    b: the buffer.
    e: the error.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(e))
        var x: ptr[int] = ptr_at(o[2])
        var name: ptr[uint8] = ptr_at(x[0])
        var m: ptr[uint8] = ptr_at(x[1])
        __fmt_str(b, __str_make(name, __c_strlen(name)))
        __fmt_str(b, "(\"")
        __fmt_str(b, __str_make(m, __c_strlen(m)))
        __fmt_str(b, "\")")

def __fmt_type_value(b: ptr[int], t: type):
    """A type value: its name (the box's text).

    b: the buffer.
    t: the type.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(t))
        var name: ptr[uint8] = ptr_at(o[2])
        __fmt_str(b, __str_make(name, __c_strlen(name)))

def __fmt_bool(b: ptr[int], x: bool):
    """`true` or `false`.

    b: the buffer.
    x: the bool.
    """
    if x:
        __fmt_str(b, "true")
    else:
        __fmt_str(b, "false")

def __fmt_none(b: ptr[int], x: none):
    """`none`.

    b: the buffer.
    x: the none.
    """
    __fmt_str(b, "none")

def __fmt_char(b: ptr[int], c: char):
    """A character, as UTF-8.

    b: the buffer.
    c: the character.
    """
    var cp = __bits(c)
    if cp < 128:
        __buf_byte(b, cp)
    elif cp < 2048:
        __buf_byte(b, 192 | (cp >> 6))
        __buf_byte(b, 128 | (cp & 63))
    elif cp < 65536:
        __buf_byte(b, 224 | (cp >> 12))
        __buf_byte(b, 128 | ((cp >> 6) & 63))
        __buf_byte(b, 128 | (cp & 63))
    else:
        __buf_byte(b, 240 | (cp >> 18))
        __buf_byte(b, 128 | ((cp >> 12) & 63))
        __buf_byte(b, 128 | ((cp >> 6) & 63))
        __buf_byte(b, 128 | (cp & 63))

def __fmt_boxed(b: ptr[int], v: int):
    """A value of no formatter here, by the runtime's display of its box
    (classes and enums without `Display`, errors, values of unknown
    type); the box is released.

    b: the buffer.
    v: the box's address (owned).
    """
    unsafe:
        var s: str = __from_addr(__c_pat_display(v))
        __c_pat_release(v)
        __fmt_str(b, s)

def __fmt_list[T](b: ptr[int], xs: list[T]):
    """`[a, b]`.

    b: the buffer.
    xs: the list.
    """
    __buf_byte(b, 91)
    var first = true
    for x in xs:
        if not first:
            __buf_byte(b, 44)
            __buf_byte(b, 32)
        first = false
        __fmt_value(b, x)
    __buf_byte(b, 93)

def __fmt_set[T: Hash + Eq](b: ptr[int], s: set[T]):
    """`{a, b}`.

    b: the buffer.
    s: the set.
    """
    __buf_byte(b, 123)
    var first = true
    for x in s:
        if not first:
            __buf_byte(b, 44)
            __buf_byte(b, 32)
        first = false
        __fmt_value(b, x)
    __buf_byte(b, 125)

def __fmt_dict[K: Hash + Eq, V](b: ptr[int], d: dict[K, V]):
    """`{k: v, k: v}`, in insertion order.

    b: the buffer.
    d: the dict.
    """
    __buf_byte(b, 123)
    unsafe:
        var dd = __dict_data(d)
        var keys: ptr[K] = ptr_at(dd[0])
        var values: ptr[V] = ptr_at(dd[1])
        for i in range(dd[2]):
            if i > 0:
                __buf_byte(b, 44)
                __buf_byte(b, 32)
            __fmt_value(b, keys[i])
            __buf_byte(b, 58)
            __buf_byte(b, 32)
            __fmt_value(b, values[i])
    __buf_byte(b, 125)

def __fmt_option[T](b: ptr[int], o: Option[T]):
    """`Some(x)` or `None`.

    b: the buffer.
    o: the option.
    """
    match o:
        case Some(x):
            __fmt_str(b, "Some(")
            __fmt_value(b, x)
            __buf_byte(b, 41)
        case None:
            __fmt_str(b, "None")

def __fmt_result[T, E](b: ptr[int], r: Result[T, E]):
    """`Ok(x)` or `Err(e)`.

    b: the buffer.
    r: the result.
    """
    match r:
        case Ok(x):
            __fmt_str(b, "Ok(")
            __fmt_value(b, x)
            __buf_byte(b, 41)
        case Err(e):
            __fmt_str(b, "Err(")
            __fmt_value(b, e)
            __buf_byte(b, 41)

def __fmt_tuple2[A, B](b: ptr[int], t: (A, B)):
    """`(a, b)`.

    b: the buffer.
    t: the tuple.
    """
    __buf_byte(b, 40)
    __fmt_value(b, t[0])
    __fmt_str(b, ", ")
    __fmt_value(b, t[1])
    __buf_byte(b, 41)

def __fmt_tuple3[A, B, C](b: ptr[int], t: (A, B, C)):
    """`(a, b, c)`.

    b: the buffer.
    t: the tuple.
    """
    __buf_byte(b, 40)
    __fmt_value(b, t[0])
    __fmt_str(b, ", ")
    __fmt_value(b, t[1])
    __fmt_str(b, ", ")
    __fmt_value(b, t[2])
    __buf_byte(b, 41)

def __str_of[T](x: T) -> str:
    """`str(x)`, and an f-string's piece: x as `print` writes it.

    x: the value.
    returns: the string.
    """
    var b = __buf_new()
    __fmt_value(b, x)
    return __buf_str(b)

def __str_concat(a: str, b: str) -> str:
    """`a + b` of two strings.

    a: the first.
    b: the second.
    returns: a new string.
    """
    return __str_concat4(a, b, "", "")

def __str_append(a: str, b: str) -> str:
    """`s = s + t` and `s += t` with s a local variable (src/mir_lib.rs):
    t appended to s's text in place when s's box has one holder (the
    runtime's `pat_str_append`: a string built by appends costs linear
    time), else a new string with room for the next appends.

    a: the variable's string.
    b: the string appended.
    returns: the joined string.
    """
    unsafe:
        return __from_addr(__c_pat_str_append(__addr(a), __addr(b)))

def __str_concat3(a: str, b: str, c: str) -> str:
    """`a + b + c` of strings, in one allocation.

    a: the first.
    b: the second.
    c: the third.
    returns: a new string.
    """
    return __str_concat4(a, b, c, "")

def __str_concat4(a: str, b: str, c: str, d: str) -> str:
    """`a + b + c + d` of strings, in one allocation (a longer chain is
    joined four at a time).

    a: the first.
    b: the second.
    c: the third.
    d: the fourth.
    returns: a new string.
    """
    unsafe:
        var na = __str_bytes(a)
        var nb = __str_bytes(b)
        var nc = __str_bytes(c)
        var nd = __str_bytes(d)
        var o = __str_box(na + nb + nc + nd)
        var text: ptr[uint8] = ptr_at(o[2])
        __c_memcpy(text, __str_text(a), na)
        __c_memcpy(text.offset(na), __str_text(b), nb)
        __c_memcpy(text.offset(na + nb), __str_text(c), nc)
        __c_memcpy(text.offset(na + nb + nc), __str_text(d), nd)
        o[4] = __str_cps(a) + __str_cps(b) + __str_cps(c) + __str_cps(d)
        return __from_addr(o.addr())

def __str_repeat(s: str, n: int) -> str:
    """`s * n` (and `n * s`): the string n times, in one allocation;
    empty when n is not positive.

    s: the string.
    n: the count.
    returns: a new string.
    """
    if n <= 0:
        return ""
    unsafe:
        var ns = __str_bytes(s)
        var o = __str_box(ns * n)
        var text: ptr[uint8] = ptr_at(o[2])
        for i in range(n):
            __c_memcpy(text.offset(ns * i), __str_text(s), ns)
        o[4] = __str_cps(s) * n
        return __from_addr(o.addr())

def __str_cps(s: str) -> int:
    """A string's code points.

    s: the string.
    returns: how many.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        return o[4]
