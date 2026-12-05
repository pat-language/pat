"""simd_lanes.pat — every simd operation at every lane count.

Each lane type (`int`, the fixed-width integers, `float`, `float32`) at
1, 2, 4, ... 64 lanes — 8 to 4096 bits: the operators, a scalar in
every lane (on either side), the shifts by a scalar and by lanes (counts
from 0 to the lane's width less one), integer division (truncated), `==`
and `!=`, the reductions, lane reads, iteration, the lane-by-lane
methods, `shift_lanes` by a literal and by a count known at run time,
`x op= v`, and a `ptr[simd]`'s reads, writes and `p[i] op= v`. The lanes
hold each type's extremes, zero, -1 and spread values (floats: -0.0, a
NaN, an infinity among them). A result of up to 8 lanes prints whole, a
wider one as a digest of its text.
"""

def show[T, N: int](label: str, v: simd[T, N]):
    """Print a result: whole up to 8 lanes, a digest of its text beyond.

    label: what it is
    v: the result
    """
    if len(v) <= 8:
        print(label, v)
    else:
        var h = 0
        for ch in str(v):
            h = (h * 131 + int(ch)) % 1000000007
        print(label, len(v), "lanes, digest", h)

def spread(n: int, seed: int) -> list[int]:
    """n words: the 64-bit extremes, zero, -1 and 1, then spread values.

    n: how many
    seed: which spread
    returns: the words
    """
    var edges = [-9223372036854775807 - 1, 9223372036854775807, 0, -1, 1]
    var out: list[int] = []
    var h = seed
    for i in range(n):
        h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
        if i < len(edges) and seed % 2 == 1:
            out.append(edges[i])
        else:
            out.append(h)
    return out

def narrow(x: int, bits: int, signed: bool) -> int:
    """A word's low bits as a value of that width.

    x: the word
    bits: the width (below 64)
    signed: two's complement, else unsigned
    returns: the value
    """
    var top = 1 << bits
    var v = x & (top - 1)
    if signed and v >= top // 2:
        v -= top
    return v

def divisor(i: int) -> int:
    """A nonzero divisor other than -1, from -7 to 7.

    i: the lane
    returns: the divisor
    """
    var d = (i * 3) % 13 - 6
    if d == 0:
        return 7
    if d == -1:
        return -7
    return d

def i64_lanes(n: int, seed: int) -> list[int]:
    """n int lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[int] = []
    for x in spread(n, seed):
        out.append(x)
    return out

def i64_divisors(n: int) -> list[int]:
    """n nonzero int divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[int] = []
    for i in range(n):
        out.append(int(divisor(i)))
    return out

def i64_counts(n: int) -> list[int]:
    """n shift counts: the width less one, 0, then spread below 64.

    n: how many
    returns: the counts
    """
    var out: list[int] = []
    for i in range(n):
        out.append(int(63 if i == 0 else (i * 7 + 1) % 64))
    return out

def i64_case[N: int](
    a: simd[int, N],
    b: simd[int, N],
    d: simd[int, N],
    c: simd[int, N],
    p: ptr[simd[int, N]],
):
    """The operations on int lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: int = 5
    var top: int = 63
    var zero: int = 0
    print("int x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: int = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def i8_lanes(n: int, seed: int) -> list[int8]:
    """n int8 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[int8] = []
    for x in spread(n, seed):
        out.append(int8(narrow(x, 8, true)))
    return out

def i8_divisors(n: int) -> list[int8]:
    """n nonzero int8 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[int8] = []
    for i in range(n):
        out.append(int8(divisor(i)))
    return out

def i8_counts(n: int) -> list[int8]:
    """n shift counts: the width less one, 0, then spread below 8.

    n: how many
    returns: the counts
    """
    var out: list[int8] = []
    for i in range(n):
        out.append(int8(7 if i == 0 else (i * 7 + 1) % 8))
    return out

def i8_case[N: int](
    a: simd[int8, N],
    b: simd[int8, N],
    d: simd[int8, N],
    c: simd[int8, N],
    p: ptr[simd[int8, N]],
):
    """The operations on int8 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: int8 = 5
    var top: int8 = 7
    var zero: int8 = 0
    print("int8 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: int8 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def u8_lanes(n: int, seed: int) -> list[uint8]:
    """n uint8 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[uint8] = []
    for x in spread(n, seed):
        out.append(uint8(narrow(x, 8, false)))
    return out

def u8_divisors(n: int) -> list[uint8]:
    """n nonzero uint8 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[uint8] = []
    for i in range(n):
        out.append(uint8(divisor(i) * divisor(i)))
    return out

def u8_counts(n: int) -> list[uint8]:
    """n shift counts: the width less one, 0, then spread below 8.

    n: how many
    returns: the counts
    """
    var out: list[uint8] = []
    for i in range(n):
        out.append(uint8(7 if i == 0 else (i * 7 + 1) % 8))
    return out

def u8_case[N: int](
    a: simd[uint8, N],
    b: simd[uint8, N],
    d: simd[uint8, N],
    c: simd[uint8, N],
    p: ptr[simd[uint8, N]],
):
    """The operations on uint8 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: uint8 = 5
    var top: uint8 = 7
    var zero: uint8 = 0
    print("uint8 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: uint8 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def i16_lanes(n: int, seed: int) -> list[int16]:
    """n int16 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[int16] = []
    for x in spread(n, seed):
        out.append(int16(narrow(x, 16, true)))
    return out

def i16_divisors(n: int) -> list[int16]:
    """n nonzero int16 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[int16] = []
    for i in range(n):
        out.append(int16(divisor(i)))
    return out

def i16_counts(n: int) -> list[int16]:
    """n shift counts: the width less one, 0, then spread below 16.

    n: how many
    returns: the counts
    """
    var out: list[int16] = []
    for i in range(n):
        out.append(int16(15 if i == 0 else (i * 7 + 1) % 16))
    return out

def i16_case[N: int](
    a: simd[int16, N],
    b: simd[int16, N],
    d: simd[int16, N],
    c: simd[int16, N],
    p: ptr[simd[int16, N]],
):
    """The operations on int16 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: int16 = 5
    var top: int16 = 15
    var zero: int16 = 0
    print("int16 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: int16 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def u16_lanes(n: int, seed: int) -> list[uint16]:
    """n uint16 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[uint16] = []
    for x in spread(n, seed):
        out.append(uint16(narrow(x, 16, false)))
    return out

def u16_divisors(n: int) -> list[uint16]:
    """n nonzero uint16 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[uint16] = []
    for i in range(n):
        out.append(uint16(divisor(i) * divisor(i)))
    return out

def u16_counts(n: int) -> list[uint16]:
    """n shift counts: the width less one, 0, then spread below 16.

    n: how many
    returns: the counts
    """
    var out: list[uint16] = []
    for i in range(n):
        out.append(uint16(15 if i == 0 else (i * 7 + 1) % 16))
    return out

def u16_case[N: int](
    a: simd[uint16, N],
    b: simd[uint16, N],
    d: simd[uint16, N],
    c: simd[uint16, N],
    p: ptr[simd[uint16, N]],
):
    """The operations on uint16 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: uint16 = 5
    var top: uint16 = 15
    var zero: uint16 = 0
    print("uint16 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: uint16 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def i32_lanes(n: int, seed: int) -> list[int32]:
    """n int32 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[int32] = []
    for x in spread(n, seed):
        out.append(int32(narrow(x, 32, true)))
    return out

def i32_divisors(n: int) -> list[int32]:
    """n nonzero int32 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[int32] = []
    for i in range(n):
        out.append(int32(divisor(i)))
    return out

def i32_counts(n: int) -> list[int32]:
    """n shift counts: the width less one, 0, then spread below 32.

    n: how many
    returns: the counts
    """
    var out: list[int32] = []
    for i in range(n):
        out.append(int32(31 if i == 0 else (i * 7 + 1) % 32))
    return out

def i32_case[N: int](
    a: simd[int32, N],
    b: simd[int32, N],
    d: simd[int32, N],
    c: simd[int32, N],
    p: ptr[simd[int32, N]],
):
    """The operations on int32 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: int32 = 5
    var top: int32 = 31
    var zero: int32 = 0
    print("int32 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: int32 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def u32_lanes(n: int, seed: int) -> list[uint32]:
    """n uint32 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[uint32] = []
    for x in spread(n, seed):
        out.append(uint32(narrow(x, 32, false)))
    return out

def u32_divisors(n: int) -> list[uint32]:
    """n nonzero uint32 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[uint32] = []
    for i in range(n):
        out.append(uint32(divisor(i) * divisor(i)))
    return out

def u32_counts(n: int) -> list[uint32]:
    """n shift counts: the width less one, 0, then spread below 32.

    n: how many
    returns: the counts
    """
    var out: list[uint32] = []
    for i in range(n):
        out.append(uint32(31 if i == 0 else (i * 7 + 1) % 32))
    return out

def u32_case[N: int](
    a: simd[uint32, N],
    b: simd[uint32, N],
    d: simd[uint32, N],
    c: simd[uint32, N],
    p: ptr[simd[uint32, N]],
):
    """The operations on uint32 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: uint32 = 5
    var top: uint32 = 31
    var zero: uint32 = 0
    print("uint32 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: uint32 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def u64_lanes(n: int, seed: int) -> list[uint64]:
    """n uint64 lanes from the spread words.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[uint64] = []
    for x in spread(n, seed):
        out.append(
            uint64(x & 9223372036854775807) + (uint64(4611686018427387904) * uint64(2) if x < 0 else uint64(0)),
        )
    return out

def u64_divisors(n: int) -> list[uint64]:
    """n nonzero uint64 divisors (none -1).

    n: how many
    returns: the divisors
    """
    var out: list[uint64] = []
    for i in range(n):
        out.append(uint64(divisor(i) * divisor(i)))
    return out

def u64_counts(n: int) -> list[uint64]:
    """n shift counts: the width less one, 0, then spread below 64.

    n: how many
    returns: the counts
    """
    var out: list[uint64] = []
    for i in range(n):
        out.append(uint64(63 if i == 0 else (i * 7 + 1) % 64))
    return out

def u64_case[N: int](
    a: simd[uint64, N],
    b: simd[uint64, N],
    d: simd[uint64, N],
    c: simd[uint64, N],
    p: ptr[simd[uint64, N]],
):
    """The operations on uint64 lanes.

    a: the lanes
    b: other lanes
    d: divisors
    c: shift counts
    p: room for three vectors
    """
    var n = len(a)
    var s: uint64 = 5
    var top: uint64 = 63
    var zero: uint64 = 0
    print("uint64 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a & b", a & b)
    show("a | b", a | b)
    show("a ^ b", a ^ b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s ^ a", s ^ a)
    show("a & s", a & s)
    show("a << s", a << s)
    show("a >> s", a >> s)
    show("a << top", a << top)
    show("a >> top", a >> top)
    show("a << zero", a << zero)
    show("a >> zero", a >> zero)
    show("a << c", a << c)
    show("a >> c", a >> c)
    show("b << c", b << c)
    show("b >> c", b >> c)
    show("s << c", s << c)
    show("(a << c) | (a >> (top - c))", (a << c) | (a >> (top - c)))
    show("a / d", a / d)
    show("b / d", b / d)
    show("a / s", a / s)
    show("s / d", s / d)
    print("==", a == a, a == b, a != b, a == +a)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: uint64 = 0
    for v in a:
        x ^= v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("a.saturating_add(b)", a.saturating_add(b))
    show("a.saturating_sub(b)", a.saturating_sub(b))
    show("b.saturating_sub(a)", b.saturating_sub(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y ^= c
    y <<= s
    y >>= c
    y *= d
    y /= d
    y -= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + (q[1] >> c)
        q[0] += q[2]
        q[1] <<= c
        q[2] /= d
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def f64_lanes(n: int, seed: int) -> list[float]:
    """n float lanes: 0.0, -0.0, a NaN, an infinity (seed 2), then spread values.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[float] = []
    var i = 0
    for x in spread(n, seed):
        var v = float(float(x % 20001 - 10000) / 64.0)
        if seed == 2 and i == 1:
            v = float(0.0) / float(0.0)
        elif seed == 2 and i == 3:
            v = float(1.0) / float(0.0)
        elif i == 2:
            v = float(-0.0)
        elif i == 4:
            v = float(0.0)
        out.append(v)
        i += 1
    return out

def f64_case[N: int](a: simd[float, N], b: simd[float, N], p: ptr[simd[float, N]]):
    """The operations on float lanes.

    a: the lanes
    b: other lanes
    p: room for three vectors
    """
    var n = len(a)
    var s: float = 1.5
    print("float x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a / b", a / b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s / a", s / a)
    show("a / s", a / s)
    print("==", a == a, a == b, a != b, b == b)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum(), b.min(), b.max())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: float = 0.0
    for v in a:
        x += v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("b.maximum(a)", b.maximum(a))
    show("b.minimum(a)", b.minimum(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y *= a
    y -= b
    y /= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + q[1]
        q[0] += q[2]
        q[1] *= s
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def f32_lanes(n: int, seed: int) -> list[float32]:
    """n float32 lanes: 0.0, -0.0, a NaN, an infinity (seed 2), then spread values.

    n: how many
    seed: which spread
    returns: the lanes
    """
    var out: list[float32] = []
    var i = 0
    for x in spread(n, seed):
        var v = float32(float(x % 20001 - 10000) / 64.0)
        if seed == 2 and i == 1:
            v = float32(0.0) / float32(0.0)
        elif seed == 2 and i == 3:
            v = float32(1.0) / float32(0.0)
        elif i == 2:
            v = float32(-0.0)
        elif i == 4:
            v = float32(0.0)
        out.append(v)
        i += 1
    return out

def f32_case[N: int](a: simd[float32, N], b: simd[float32, N], p: ptr[simd[float32, N]]):
    """The operations on float32 lanes.

    a: the lanes
    b: other lanes
    p: room for three vectors
    """
    var n = len(a)
    var s: float32 = 1.5
    print("float32 x", n)
    show("a + b", a + b)
    show("a - b", a - b)
    show("a * b", a * b)
    show("a / b", a / b)
    show("-a", -a)
    show("+a", +a)
    show("a + s", a + s)
    show("s - a", s - a)
    show("a * s", a * s)
    show("s / a", s / a)
    show("a / s", a / s)
    print("==", a == a, a == b, a != b, b == b)
    print("sum min max", a.sum(), a.min(), a.max(), b.sum(), b.min(), b.max())
    print("lanes", a[0], a[n - 1], a[-1], b[n // 2])
    var x: float32 = 0.0
    for v in a:
        x += v
    print("for", x)
    show("a.maximum(b)", a.maximum(b))
    show("a.minimum(b)", a.minimum(b))
    show("b.maximum(a)", b.maximum(a))
    show("b.minimum(a)", b.minimum(a))
    var k = n // 2
    show("a.shift_lanes(1)", a.shift_lanes(1))
    show("a.shift_lanes(-1)", a.shift_lanes(-1))
    show("a.shift_lanes(64)", a.shift_lanes(64))
    show("a.shift_lanes(k)", a.shift_lanes(k))
    show("a.shift_lanes(-k)", a.shift_lanes(-k))
    var y = a
    y += b
    y *= a
    y -= b
    y /= a
    show("y", y)
    var q = p
    unsafe:
        q[0] = a
        q[1] = b
        q[2] = q[0] * q[1] + q[1]
        q[0] += q[2]
        q[1] *= s
        show("q[0]", q[0])
        show("q[1]", q[1])
        show("q[2]", q[2])

def main():
    """Run every case at every lane count."""
    var i64_a1: simd[int, 1] = simd(i64_lanes(1, 1))
    var i64_b1: simd[int, 1] = simd(i64_lanes(1, 2))
    var i64_d1: simd[int, 1] = simd(i64_divisors(1))
    var i64_c1: simd[int, 1] = simd(i64_counts(1))
    unsafe:
        var i64_p1: ptr[simd[int, 1]] = alloc(3)
        i64_case(i64_a1, i64_b1, i64_d1, i64_c1, i64_p1)
        i64_p1.free()
    var i64_a2: simd[int, 2] = simd(i64_lanes(2, 1))
    var i64_b2: simd[int, 2] = simd(i64_lanes(2, 2))
    var i64_d2: simd[int, 2] = simd(i64_divisors(2))
    var i64_c2: simd[int, 2] = simd(i64_counts(2))
    unsafe:
        var i64_p2: ptr[simd[int, 2]] = alloc(3)
        i64_case(i64_a2, i64_b2, i64_d2, i64_c2, i64_p2)
        i64_p2.free()
    var i64_a4: simd[int, 4] = simd(i64_lanes(4, 1))
    var i64_b4: simd[int, 4] = simd(i64_lanes(4, 2))
    var i64_d4: simd[int, 4] = simd(i64_divisors(4))
    var i64_c4: simd[int, 4] = simd(i64_counts(4))
    unsafe:
        var i64_p4: ptr[simd[int, 4]] = alloc(3)
        i64_case(i64_a4, i64_b4, i64_d4, i64_c4, i64_p4)
        i64_p4.free()
    var i64_a8: simd[int, 8] = simd(i64_lanes(8, 1))
    var i64_b8: simd[int, 8] = simd(i64_lanes(8, 2))
    var i64_d8: simd[int, 8] = simd(i64_divisors(8))
    var i64_c8: simd[int, 8] = simd(i64_counts(8))
    unsafe:
        var i64_p8: ptr[simd[int, 8]] = alloc(3)
        i64_case(i64_a8, i64_b8, i64_d8, i64_c8, i64_p8)
        i64_p8.free()
    var i64_a16: simd[int, 16] = simd(i64_lanes(16, 1))
    var i64_b16: simd[int, 16] = simd(i64_lanes(16, 2))
    var i64_d16: simd[int, 16] = simd(i64_divisors(16))
    var i64_c16: simd[int, 16] = simd(i64_counts(16))
    unsafe:
        var i64_p16: ptr[simd[int, 16]] = alloc(3)
        i64_case(i64_a16, i64_b16, i64_d16, i64_c16, i64_p16)
        i64_p16.free()
    var i64_a32: simd[int, 32] = simd(i64_lanes(32, 1))
    var i64_b32: simd[int, 32] = simd(i64_lanes(32, 2))
    var i64_d32: simd[int, 32] = simd(i64_divisors(32))
    var i64_c32: simd[int, 32] = simd(i64_counts(32))
    unsafe:
        var i64_p32: ptr[simd[int, 32]] = alloc(3)
        i64_case(i64_a32, i64_b32, i64_d32, i64_c32, i64_p32)
        i64_p32.free()
    var i64_a64: simd[int, 64] = simd(i64_lanes(64, 1))
    var i64_b64: simd[int, 64] = simd(i64_lanes(64, 2))
    var i64_d64: simd[int, 64] = simd(i64_divisors(64))
    var i64_c64: simd[int, 64] = simd(i64_counts(64))
    unsafe:
        var i64_p64: ptr[simd[int, 64]] = alloc(3)
        i64_case(i64_a64, i64_b64, i64_d64, i64_c64, i64_p64)
        i64_p64.free()
    var i8_a1: simd[int8, 1] = simd(i8_lanes(1, 1))
    var i8_b1: simd[int8, 1] = simd(i8_lanes(1, 2))
    var i8_d1: simd[int8, 1] = simd(i8_divisors(1))
    var i8_c1: simd[int8, 1] = simd(i8_counts(1))
    unsafe:
        var i8_p1: ptr[simd[int8, 1]] = alloc(3)
        i8_case(i8_a1, i8_b1, i8_d1, i8_c1, i8_p1)
        i8_p1.free()
    var i8_a2: simd[int8, 2] = simd(i8_lanes(2, 1))
    var i8_b2: simd[int8, 2] = simd(i8_lanes(2, 2))
    var i8_d2: simd[int8, 2] = simd(i8_divisors(2))
    var i8_c2: simd[int8, 2] = simd(i8_counts(2))
    unsafe:
        var i8_p2: ptr[simd[int8, 2]] = alloc(3)
        i8_case(i8_a2, i8_b2, i8_d2, i8_c2, i8_p2)
        i8_p2.free()
    var i8_a4: simd[int8, 4] = simd(i8_lanes(4, 1))
    var i8_b4: simd[int8, 4] = simd(i8_lanes(4, 2))
    var i8_d4: simd[int8, 4] = simd(i8_divisors(4))
    var i8_c4: simd[int8, 4] = simd(i8_counts(4))
    unsafe:
        var i8_p4: ptr[simd[int8, 4]] = alloc(3)
        i8_case(i8_a4, i8_b4, i8_d4, i8_c4, i8_p4)
        i8_p4.free()
    var i8_a8: simd[int8, 8] = simd(i8_lanes(8, 1))
    var i8_b8: simd[int8, 8] = simd(i8_lanes(8, 2))
    var i8_d8: simd[int8, 8] = simd(i8_divisors(8))
    var i8_c8: simd[int8, 8] = simd(i8_counts(8))
    unsafe:
        var i8_p8: ptr[simd[int8, 8]] = alloc(3)
        i8_case(i8_a8, i8_b8, i8_d8, i8_c8, i8_p8)
        i8_p8.free()
    var i8_a16: simd[int8, 16] = simd(i8_lanes(16, 1))
    var i8_b16: simd[int8, 16] = simd(i8_lanes(16, 2))
    var i8_d16: simd[int8, 16] = simd(i8_divisors(16))
    var i8_c16: simd[int8, 16] = simd(i8_counts(16))
    unsafe:
        var i8_p16: ptr[simd[int8, 16]] = alloc(3)
        i8_case(i8_a16, i8_b16, i8_d16, i8_c16, i8_p16)
        i8_p16.free()
    var i8_a32: simd[int8, 32] = simd(i8_lanes(32, 1))
    var i8_b32: simd[int8, 32] = simd(i8_lanes(32, 2))
    var i8_d32: simd[int8, 32] = simd(i8_divisors(32))
    var i8_c32: simd[int8, 32] = simd(i8_counts(32))
    unsafe:
        var i8_p32: ptr[simd[int8, 32]] = alloc(3)
        i8_case(i8_a32, i8_b32, i8_d32, i8_c32, i8_p32)
        i8_p32.free()
    var i8_a64: simd[int8, 64] = simd(i8_lanes(64, 1))
    var i8_b64: simd[int8, 64] = simd(i8_lanes(64, 2))
    var i8_d64: simd[int8, 64] = simd(i8_divisors(64))
    var i8_c64: simd[int8, 64] = simd(i8_counts(64))
    unsafe:
        var i8_p64: ptr[simd[int8, 64]] = alloc(3)
        i8_case(i8_a64, i8_b64, i8_d64, i8_c64, i8_p64)
        i8_p64.free()
    var u8_a1: simd[uint8, 1] = simd(u8_lanes(1, 1))
    var u8_b1: simd[uint8, 1] = simd(u8_lanes(1, 2))
    var u8_d1: simd[uint8, 1] = simd(u8_divisors(1))
    var u8_c1: simd[uint8, 1] = simd(u8_counts(1))
    unsafe:
        var u8_p1: ptr[simd[uint8, 1]] = alloc(3)
        u8_case(u8_a1, u8_b1, u8_d1, u8_c1, u8_p1)
        u8_p1.free()
    var u8_a2: simd[uint8, 2] = simd(u8_lanes(2, 1))
    var u8_b2: simd[uint8, 2] = simd(u8_lanes(2, 2))
    var u8_d2: simd[uint8, 2] = simd(u8_divisors(2))
    var u8_c2: simd[uint8, 2] = simd(u8_counts(2))
    unsafe:
        var u8_p2: ptr[simd[uint8, 2]] = alloc(3)
        u8_case(u8_a2, u8_b2, u8_d2, u8_c2, u8_p2)
        u8_p2.free()
    var u8_a4: simd[uint8, 4] = simd(u8_lanes(4, 1))
    var u8_b4: simd[uint8, 4] = simd(u8_lanes(4, 2))
    var u8_d4: simd[uint8, 4] = simd(u8_divisors(4))
    var u8_c4: simd[uint8, 4] = simd(u8_counts(4))
    unsafe:
        var u8_p4: ptr[simd[uint8, 4]] = alloc(3)
        u8_case(u8_a4, u8_b4, u8_d4, u8_c4, u8_p4)
        u8_p4.free()
    var u8_a8: simd[uint8, 8] = simd(u8_lanes(8, 1))
    var u8_b8: simd[uint8, 8] = simd(u8_lanes(8, 2))
    var u8_d8: simd[uint8, 8] = simd(u8_divisors(8))
    var u8_c8: simd[uint8, 8] = simd(u8_counts(8))
    unsafe:
        var u8_p8: ptr[simd[uint8, 8]] = alloc(3)
        u8_case(u8_a8, u8_b8, u8_d8, u8_c8, u8_p8)
        u8_p8.free()
    var u8_a16: simd[uint8, 16] = simd(u8_lanes(16, 1))
    var u8_b16: simd[uint8, 16] = simd(u8_lanes(16, 2))
    var u8_d16: simd[uint8, 16] = simd(u8_divisors(16))
    var u8_c16: simd[uint8, 16] = simd(u8_counts(16))
    unsafe:
        var u8_p16: ptr[simd[uint8, 16]] = alloc(3)
        u8_case(u8_a16, u8_b16, u8_d16, u8_c16, u8_p16)
        u8_p16.free()
    var u8_a32: simd[uint8, 32] = simd(u8_lanes(32, 1))
    var u8_b32: simd[uint8, 32] = simd(u8_lanes(32, 2))
    var u8_d32: simd[uint8, 32] = simd(u8_divisors(32))
    var u8_c32: simd[uint8, 32] = simd(u8_counts(32))
    unsafe:
        var u8_p32: ptr[simd[uint8, 32]] = alloc(3)
        u8_case(u8_a32, u8_b32, u8_d32, u8_c32, u8_p32)
        u8_p32.free()
    var u8_a64: simd[uint8, 64] = simd(u8_lanes(64, 1))
    var u8_b64: simd[uint8, 64] = simd(u8_lanes(64, 2))
    var u8_d64: simd[uint8, 64] = simd(u8_divisors(64))
    var u8_c64: simd[uint8, 64] = simd(u8_counts(64))
    unsafe:
        var u8_p64: ptr[simd[uint8, 64]] = alloc(3)
        u8_case(u8_a64, u8_b64, u8_d64, u8_c64, u8_p64)
        u8_p64.free()
    var i16_a1: simd[int16, 1] = simd(i16_lanes(1, 1))
    var i16_b1: simd[int16, 1] = simd(i16_lanes(1, 2))
    var i16_d1: simd[int16, 1] = simd(i16_divisors(1))
    var i16_c1: simd[int16, 1] = simd(i16_counts(1))
    unsafe:
        var i16_p1: ptr[simd[int16, 1]] = alloc(3)
        i16_case(i16_a1, i16_b1, i16_d1, i16_c1, i16_p1)
        i16_p1.free()
    var i16_a2: simd[int16, 2] = simd(i16_lanes(2, 1))
    var i16_b2: simd[int16, 2] = simd(i16_lanes(2, 2))
    var i16_d2: simd[int16, 2] = simd(i16_divisors(2))
    var i16_c2: simd[int16, 2] = simd(i16_counts(2))
    unsafe:
        var i16_p2: ptr[simd[int16, 2]] = alloc(3)
        i16_case(i16_a2, i16_b2, i16_d2, i16_c2, i16_p2)
        i16_p2.free()
    var i16_a4: simd[int16, 4] = simd(i16_lanes(4, 1))
    var i16_b4: simd[int16, 4] = simd(i16_lanes(4, 2))
    var i16_d4: simd[int16, 4] = simd(i16_divisors(4))
    var i16_c4: simd[int16, 4] = simd(i16_counts(4))
    unsafe:
        var i16_p4: ptr[simd[int16, 4]] = alloc(3)
        i16_case(i16_a4, i16_b4, i16_d4, i16_c4, i16_p4)
        i16_p4.free()
    var i16_a8: simd[int16, 8] = simd(i16_lanes(8, 1))
    var i16_b8: simd[int16, 8] = simd(i16_lanes(8, 2))
    var i16_d8: simd[int16, 8] = simd(i16_divisors(8))
    var i16_c8: simd[int16, 8] = simd(i16_counts(8))
    unsafe:
        var i16_p8: ptr[simd[int16, 8]] = alloc(3)
        i16_case(i16_a8, i16_b8, i16_d8, i16_c8, i16_p8)
        i16_p8.free()
    var i16_a16: simd[int16, 16] = simd(i16_lanes(16, 1))
    var i16_b16: simd[int16, 16] = simd(i16_lanes(16, 2))
    var i16_d16: simd[int16, 16] = simd(i16_divisors(16))
    var i16_c16: simd[int16, 16] = simd(i16_counts(16))
    unsafe:
        var i16_p16: ptr[simd[int16, 16]] = alloc(3)
        i16_case(i16_a16, i16_b16, i16_d16, i16_c16, i16_p16)
        i16_p16.free()
    var i16_a32: simd[int16, 32] = simd(i16_lanes(32, 1))
    var i16_b32: simd[int16, 32] = simd(i16_lanes(32, 2))
    var i16_d32: simd[int16, 32] = simd(i16_divisors(32))
    var i16_c32: simd[int16, 32] = simd(i16_counts(32))
    unsafe:
        var i16_p32: ptr[simd[int16, 32]] = alloc(3)
        i16_case(i16_a32, i16_b32, i16_d32, i16_c32, i16_p32)
        i16_p32.free()
    var i16_a64: simd[int16, 64] = simd(i16_lanes(64, 1))
    var i16_b64: simd[int16, 64] = simd(i16_lanes(64, 2))
    var i16_d64: simd[int16, 64] = simd(i16_divisors(64))
    var i16_c64: simd[int16, 64] = simd(i16_counts(64))
    unsafe:
        var i16_p64: ptr[simd[int16, 64]] = alloc(3)
        i16_case(i16_a64, i16_b64, i16_d64, i16_c64, i16_p64)
        i16_p64.free()
    var u16_a1: simd[uint16, 1] = simd(u16_lanes(1, 1))
    var u16_b1: simd[uint16, 1] = simd(u16_lanes(1, 2))
    var u16_d1: simd[uint16, 1] = simd(u16_divisors(1))
    var u16_c1: simd[uint16, 1] = simd(u16_counts(1))
    unsafe:
        var u16_p1: ptr[simd[uint16, 1]] = alloc(3)
        u16_case(u16_a1, u16_b1, u16_d1, u16_c1, u16_p1)
        u16_p1.free()
    var u16_a2: simd[uint16, 2] = simd(u16_lanes(2, 1))
    var u16_b2: simd[uint16, 2] = simd(u16_lanes(2, 2))
    var u16_d2: simd[uint16, 2] = simd(u16_divisors(2))
    var u16_c2: simd[uint16, 2] = simd(u16_counts(2))
    unsafe:
        var u16_p2: ptr[simd[uint16, 2]] = alloc(3)
        u16_case(u16_a2, u16_b2, u16_d2, u16_c2, u16_p2)
        u16_p2.free()
    var u16_a4: simd[uint16, 4] = simd(u16_lanes(4, 1))
    var u16_b4: simd[uint16, 4] = simd(u16_lanes(4, 2))
    var u16_d4: simd[uint16, 4] = simd(u16_divisors(4))
    var u16_c4: simd[uint16, 4] = simd(u16_counts(4))
    unsafe:
        var u16_p4: ptr[simd[uint16, 4]] = alloc(3)
        u16_case(u16_a4, u16_b4, u16_d4, u16_c4, u16_p4)
        u16_p4.free()
    var u16_a8: simd[uint16, 8] = simd(u16_lanes(8, 1))
    var u16_b8: simd[uint16, 8] = simd(u16_lanes(8, 2))
    var u16_d8: simd[uint16, 8] = simd(u16_divisors(8))
    var u16_c8: simd[uint16, 8] = simd(u16_counts(8))
    unsafe:
        var u16_p8: ptr[simd[uint16, 8]] = alloc(3)
        u16_case(u16_a8, u16_b8, u16_d8, u16_c8, u16_p8)
        u16_p8.free()
    var u16_a16: simd[uint16, 16] = simd(u16_lanes(16, 1))
    var u16_b16: simd[uint16, 16] = simd(u16_lanes(16, 2))
    var u16_d16: simd[uint16, 16] = simd(u16_divisors(16))
    var u16_c16: simd[uint16, 16] = simd(u16_counts(16))
    unsafe:
        var u16_p16: ptr[simd[uint16, 16]] = alloc(3)
        u16_case(u16_a16, u16_b16, u16_d16, u16_c16, u16_p16)
        u16_p16.free()
    var u16_a32: simd[uint16, 32] = simd(u16_lanes(32, 1))
    var u16_b32: simd[uint16, 32] = simd(u16_lanes(32, 2))
    var u16_d32: simd[uint16, 32] = simd(u16_divisors(32))
    var u16_c32: simd[uint16, 32] = simd(u16_counts(32))
    unsafe:
        var u16_p32: ptr[simd[uint16, 32]] = alloc(3)
        u16_case(u16_a32, u16_b32, u16_d32, u16_c32, u16_p32)
        u16_p32.free()
    var u16_a64: simd[uint16, 64] = simd(u16_lanes(64, 1))
    var u16_b64: simd[uint16, 64] = simd(u16_lanes(64, 2))
    var u16_d64: simd[uint16, 64] = simd(u16_divisors(64))
    var u16_c64: simd[uint16, 64] = simd(u16_counts(64))
    unsafe:
        var u16_p64: ptr[simd[uint16, 64]] = alloc(3)
        u16_case(u16_a64, u16_b64, u16_d64, u16_c64, u16_p64)
        u16_p64.free()
    var i32_a1: simd[int32, 1] = simd(i32_lanes(1, 1))
    var i32_b1: simd[int32, 1] = simd(i32_lanes(1, 2))
    var i32_d1: simd[int32, 1] = simd(i32_divisors(1))
    var i32_c1: simd[int32, 1] = simd(i32_counts(1))
    unsafe:
        var i32_p1: ptr[simd[int32, 1]] = alloc(3)
        i32_case(i32_a1, i32_b1, i32_d1, i32_c1, i32_p1)
        i32_p1.free()
    var i32_a2: simd[int32, 2] = simd(i32_lanes(2, 1))
    var i32_b2: simd[int32, 2] = simd(i32_lanes(2, 2))
    var i32_d2: simd[int32, 2] = simd(i32_divisors(2))
    var i32_c2: simd[int32, 2] = simd(i32_counts(2))
    unsafe:
        var i32_p2: ptr[simd[int32, 2]] = alloc(3)
        i32_case(i32_a2, i32_b2, i32_d2, i32_c2, i32_p2)
        i32_p2.free()
    var i32_a4: simd[int32, 4] = simd(i32_lanes(4, 1))
    var i32_b4: simd[int32, 4] = simd(i32_lanes(4, 2))
    var i32_d4: simd[int32, 4] = simd(i32_divisors(4))
    var i32_c4: simd[int32, 4] = simd(i32_counts(4))
    unsafe:
        var i32_p4: ptr[simd[int32, 4]] = alloc(3)
        i32_case(i32_a4, i32_b4, i32_d4, i32_c4, i32_p4)
        i32_p4.free()
    var i32_a8: simd[int32, 8] = simd(i32_lanes(8, 1))
    var i32_b8: simd[int32, 8] = simd(i32_lanes(8, 2))
    var i32_d8: simd[int32, 8] = simd(i32_divisors(8))
    var i32_c8: simd[int32, 8] = simd(i32_counts(8))
    unsafe:
        var i32_p8: ptr[simd[int32, 8]] = alloc(3)
        i32_case(i32_a8, i32_b8, i32_d8, i32_c8, i32_p8)
        i32_p8.free()
    var i32_a16: simd[int32, 16] = simd(i32_lanes(16, 1))
    var i32_b16: simd[int32, 16] = simd(i32_lanes(16, 2))
    var i32_d16: simd[int32, 16] = simd(i32_divisors(16))
    var i32_c16: simd[int32, 16] = simd(i32_counts(16))
    unsafe:
        var i32_p16: ptr[simd[int32, 16]] = alloc(3)
        i32_case(i32_a16, i32_b16, i32_d16, i32_c16, i32_p16)
        i32_p16.free()
    var i32_a32: simd[int32, 32] = simd(i32_lanes(32, 1))
    var i32_b32: simd[int32, 32] = simd(i32_lanes(32, 2))
    var i32_d32: simd[int32, 32] = simd(i32_divisors(32))
    var i32_c32: simd[int32, 32] = simd(i32_counts(32))
    unsafe:
        var i32_p32: ptr[simd[int32, 32]] = alloc(3)
        i32_case(i32_a32, i32_b32, i32_d32, i32_c32, i32_p32)
        i32_p32.free()
    var i32_a64: simd[int32, 64] = simd(i32_lanes(64, 1))
    var i32_b64: simd[int32, 64] = simd(i32_lanes(64, 2))
    var i32_d64: simd[int32, 64] = simd(i32_divisors(64))
    var i32_c64: simd[int32, 64] = simd(i32_counts(64))
    unsafe:
        var i32_p64: ptr[simd[int32, 64]] = alloc(3)
        i32_case(i32_a64, i32_b64, i32_d64, i32_c64, i32_p64)
        i32_p64.free()
    var u32_a1: simd[uint32, 1] = simd(u32_lanes(1, 1))
    var u32_b1: simd[uint32, 1] = simd(u32_lanes(1, 2))
    var u32_d1: simd[uint32, 1] = simd(u32_divisors(1))
    var u32_c1: simd[uint32, 1] = simd(u32_counts(1))
    unsafe:
        var u32_p1: ptr[simd[uint32, 1]] = alloc(3)
        u32_case(u32_a1, u32_b1, u32_d1, u32_c1, u32_p1)
        u32_p1.free()
    var u32_a2: simd[uint32, 2] = simd(u32_lanes(2, 1))
    var u32_b2: simd[uint32, 2] = simd(u32_lanes(2, 2))
    var u32_d2: simd[uint32, 2] = simd(u32_divisors(2))
    var u32_c2: simd[uint32, 2] = simd(u32_counts(2))
    unsafe:
        var u32_p2: ptr[simd[uint32, 2]] = alloc(3)
        u32_case(u32_a2, u32_b2, u32_d2, u32_c2, u32_p2)
        u32_p2.free()
    var u32_a4: simd[uint32, 4] = simd(u32_lanes(4, 1))
    var u32_b4: simd[uint32, 4] = simd(u32_lanes(4, 2))
    var u32_d4: simd[uint32, 4] = simd(u32_divisors(4))
    var u32_c4: simd[uint32, 4] = simd(u32_counts(4))
    unsafe:
        var u32_p4: ptr[simd[uint32, 4]] = alloc(3)
        u32_case(u32_a4, u32_b4, u32_d4, u32_c4, u32_p4)
        u32_p4.free()
    var u32_a8: simd[uint32, 8] = simd(u32_lanes(8, 1))
    var u32_b8: simd[uint32, 8] = simd(u32_lanes(8, 2))
    var u32_d8: simd[uint32, 8] = simd(u32_divisors(8))
    var u32_c8: simd[uint32, 8] = simd(u32_counts(8))
    unsafe:
        var u32_p8: ptr[simd[uint32, 8]] = alloc(3)
        u32_case(u32_a8, u32_b8, u32_d8, u32_c8, u32_p8)
        u32_p8.free()
    var u32_a16: simd[uint32, 16] = simd(u32_lanes(16, 1))
    var u32_b16: simd[uint32, 16] = simd(u32_lanes(16, 2))
    var u32_d16: simd[uint32, 16] = simd(u32_divisors(16))
    var u32_c16: simd[uint32, 16] = simd(u32_counts(16))
    unsafe:
        var u32_p16: ptr[simd[uint32, 16]] = alloc(3)
        u32_case(u32_a16, u32_b16, u32_d16, u32_c16, u32_p16)
        u32_p16.free()
    var u32_a32: simd[uint32, 32] = simd(u32_lanes(32, 1))
    var u32_b32: simd[uint32, 32] = simd(u32_lanes(32, 2))
    var u32_d32: simd[uint32, 32] = simd(u32_divisors(32))
    var u32_c32: simd[uint32, 32] = simd(u32_counts(32))
    unsafe:
        var u32_p32: ptr[simd[uint32, 32]] = alloc(3)
        u32_case(u32_a32, u32_b32, u32_d32, u32_c32, u32_p32)
        u32_p32.free()
    var u32_a64: simd[uint32, 64] = simd(u32_lanes(64, 1))
    var u32_b64: simd[uint32, 64] = simd(u32_lanes(64, 2))
    var u32_d64: simd[uint32, 64] = simd(u32_divisors(64))
    var u32_c64: simd[uint32, 64] = simd(u32_counts(64))
    unsafe:
        var u32_p64: ptr[simd[uint32, 64]] = alloc(3)
        u32_case(u32_a64, u32_b64, u32_d64, u32_c64, u32_p64)
        u32_p64.free()
    var u64_a1: simd[uint64, 1] = simd(u64_lanes(1, 1))
    var u64_b1: simd[uint64, 1] = simd(u64_lanes(1, 2))
    var u64_d1: simd[uint64, 1] = simd(u64_divisors(1))
    var u64_c1: simd[uint64, 1] = simd(u64_counts(1))
    unsafe:
        var u64_p1: ptr[simd[uint64, 1]] = alloc(3)
        u64_case(u64_a1, u64_b1, u64_d1, u64_c1, u64_p1)
        u64_p1.free()
    var u64_a2: simd[uint64, 2] = simd(u64_lanes(2, 1))
    var u64_b2: simd[uint64, 2] = simd(u64_lanes(2, 2))
    var u64_d2: simd[uint64, 2] = simd(u64_divisors(2))
    var u64_c2: simd[uint64, 2] = simd(u64_counts(2))
    unsafe:
        var u64_p2: ptr[simd[uint64, 2]] = alloc(3)
        u64_case(u64_a2, u64_b2, u64_d2, u64_c2, u64_p2)
        u64_p2.free()
    var u64_a4: simd[uint64, 4] = simd(u64_lanes(4, 1))
    var u64_b4: simd[uint64, 4] = simd(u64_lanes(4, 2))
    var u64_d4: simd[uint64, 4] = simd(u64_divisors(4))
    var u64_c4: simd[uint64, 4] = simd(u64_counts(4))
    unsafe:
        var u64_p4: ptr[simd[uint64, 4]] = alloc(3)
        u64_case(u64_a4, u64_b4, u64_d4, u64_c4, u64_p4)
        u64_p4.free()
    var u64_a8: simd[uint64, 8] = simd(u64_lanes(8, 1))
    var u64_b8: simd[uint64, 8] = simd(u64_lanes(8, 2))
    var u64_d8: simd[uint64, 8] = simd(u64_divisors(8))
    var u64_c8: simd[uint64, 8] = simd(u64_counts(8))
    unsafe:
        var u64_p8: ptr[simd[uint64, 8]] = alloc(3)
        u64_case(u64_a8, u64_b8, u64_d8, u64_c8, u64_p8)
        u64_p8.free()
    var u64_a16: simd[uint64, 16] = simd(u64_lanes(16, 1))
    var u64_b16: simd[uint64, 16] = simd(u64_lanes(16, 2))
    var u64_d16: simd[uint64, 16] = simd(u64_divisors(16))
    var u64_c16: simd[uint64, 16] = simd(u64_counts(16))
    unsafe:
        var u64_p16: ptr[simd[uint64, 16]] = alloc(3)
        u64_case(u64_a16, u64_b16, u64_d16, u64_c16, u64_p16)
        u64_p16.free()
    var u64_a32: simd[uint64, 32] = simd(u64_lanes(32, 1))
    var u64_b32: simd[uint64, 32] = simd(u64_lanes(32, 2))
    var u64_d32: simd[uint64, 32] = simd(u64_divisors(32))
    var u64_c32: simd[uint64, 32] = simd(u64_counts(32))
    unsafe:
        var u64_p32: ptr[simd[uint64, 32]] = alloc(3)
        u64_case(u64_a32, u64_b32, u64_d32, u64_c32, u64_p32)
        u64_p32.free()
    var u64_a64: simd[uint64, 64] = simd(u64_lanes(64, 1))
    var u64_b64: simd[uint64, 64] = simd(u64_lanes(64, 2))
    var u64_d64: simd[uint64, 64] = simd(u64_divisors(64))
    var u64_c64: simd[uint64, 64] = simd(u64_counts(64))
    unsafe:
        var u64_p64: ptr[simd[uint64, 64]] = alloc(3)
        u64_case(u64_a64, u64_b64, u64_d64, u64_c64, u64_p64)
        u64_p64.free()
    var f64_a1: simd[float, 1] = simd(f64_lanes(1, 1))
    var f64_b1: simd[float, 1] = simd(f64_lanes(1, 2))
    unsafe:
        var f64_p1: ptr[simd[float, 1]] = alloc(3)
        f64_case(f64_a1, f64_b1, f64_p1)
        f64_p1.free()
    var f64_a2: simd[float, 2] = simd(f64_lanes(2, 1))
    var f64_b2: simd[float, 2] = simd(f64_lanes(2, 2))
    unsafe:
        var f64_p2: ptr[simd[float, 2]] = alloc(3)
        f64_case(f64_a2, f64_b2, f64_p2)
        f64_p2.free()
    var f64_a4: simd[float, 4] = simd(f64_lanes(4, 1))
    var f64_b4: simd[float, 4] = simd(f64_lanes(4, 2))
    unsafe:
        var f64_p4: ptr[simd[float, 4]] = alloc(3)
        f64_case(f64_a4, f64_b4, f64_p4)
        f64_p4.free()
    var f64_a8: simd[float, 8] = simd(f64_lanes(8, 1))
    var f64_b8: simd[float, 8] = simd(f64_lanes(8, 2))
    unsafe:
        var f64_p8: ptr[simd[float, 8]] = alloc(3)
        f64_case(f64_a8, f64_b8, f64_p8)
        f64_p8.free()
    var f64_a16: simd[float, 16] = simd(f64_lanes(16, 1))
    var f64_b16: simd[float, 16] = simd(f64_lanes(16, 2))
    unsafe:
        var f64_p16: ptr[simd[float, 16]] = alloc(3)
        f64_case(f64_a16, f64_b16, f64_p16)
        f64_p16.free()
    var f64_a32: simd[float, 32] = simd(f64_lanes(32, 1))
    var f64_b32: simd[float, 32] = simd(f64_lanes(32, 2))
    unsafe:
        var f64_p32: ptr[simd[float, 32]] = alloc(3)
        f64_case(f64_a32, f64_b32, f64_p32)
        f64_p32.free()
    var f64_a64: simd[float, 64] = simd(f64_lanes(64, 1))
    var f64_b64: simd[float, 64] = simd(f64_lanes(64, 2))
    unsafe:
        var f64_p64: ptr[simd[float, 64]] = alloc(3)
        f64_case(f64_a64, f64_b64, f64_p64)
        f64_p64.free()
    var f32_a1: simd[float32, 1] = simd(f32_lanes(1, 1))
    var f32_b1: simd[float32, 1] = simd(f32_lanes(1, 2))
    unsafe:
        var f32_p1: ptr[simd[float32, 1]] = alloc(3)
        f32_case(f32_a1, f32_b1, f32_p1)
        f32_p1.free()
    var f32_a2: simd[float32, 2] = simd(f32_lanes(2, 1))
    var f32_b2: simd[float32, 2] = simd(f32_lanes(2, 2))
    unsafe:
        var f32_p2: ptr[simd[float32, 2]] = alloc(3)
        f32_case(f32_a2, f32_b2, f32_p2)
        f32_p2.free()
    var f32_a4: simd[float32, 4] = simd(f32_lanes(4, 1))
    var f32_b4: simd[float32, 4] = simd(f32_lanes(4, 2))
    unsafe:
        var f32_p4: ptr[simd[float32, 4]] = alloc(3)
        f32_case(f32_a4, f32_b4, f32_p4)
        f32_p4.free()
    var f32_a8: simd[float32, 8] = simd(f32_lanes(8, 1))
    var f32_b8: simd[float32, 8] = simd(f32_lanes(8, 2))
    unsafe:
        var f32_p8: ptr[simd[float32, 8]] = alloc(3)
        f32_case(f32_a8, f32_b8, f32_p8)
        f32_p8.free()
    var f32_a16: simd[float32, 16] = simd(f32_lanes(16, 1))
    var f32_b16: simd[float32, 16] = simd(f32_lanes(16, 2))
    unsafe:
        var f32_p16: ptr[simd[float32, 16]] = alloc(3)
        f32_case(f32_a16, f32_b16, f32_p16)
        f32_p16.free()
    var f32_a32: simd[float32, 32] = simd(f32_lanes(32, 1))
    var f32_b32: simd[float32, 32] = simd(f32_lanes(32, 2))
    unsafe:
        var f32_p32: ptr[simd[float32, 32]] = alloc(3)
        f32_case(f32_a32, f32_b32, f32_p32)
        f32_p32.free()
    var f32_a64: simd[float32, 64] = simd(f32_lanes(64, 1))
    var f32_b64: simd[float32, 64] = simd(f32_lanes(64, 2))
    unsafe:
        var f32_p64: ptr[simd[float32, 64]] = alloc(3)
        f32_case(f32_a64, f32_b64, f32_p64)
        f32_p64.free()
