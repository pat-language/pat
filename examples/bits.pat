"""bits.pat — numbers as machine words.

A float's IEEE 754 encoding and back (`x.to_bits()`,
`float_from_bits(u)` and its kin), exact, NaN payloads included; the
rotations of a word (`rotate_left`, `rotate_right`); the high half of a
product (`mul_high`).
"""

def show64(x: float) -> str:
    """A float and its encoding.

    x: the float.
    returns: both, as text.
    """
    return f"{x} {x.to_bits():016x}"

def float_round_trips(us: list[uint64]) -> int:
    """How many encodings come back unchanged through a float.

    us: the encodings.
    returns: the count.
    """
    var n = 0
    for u in us:
        if float_from_bits(u).to_bits() == u:
            n += 1
    return n

def float32_round_trips(us: list[uint32]) -> int:
    """How many float32 encodings come back unchanged.

    us: the encodings.
    returns: the count.
    """
    var n = 0
    for u in us:
        if float32_from_bits(u).to_bits() == u:
            n += 1
    return n

def half_mismatches() -> tuple[int, int]:
    """The float16 and bfloat16 encodings, all 65,536 of each, through
    the float and back.

    returns: how many of each do not come back unchanged.
    """
    var bad16 = 0
    var badb = 0
    for i in range(65536):
        var u = uint16(i)
        if float16_from_bits(u).to_bits() != u:
            bad16 += 1
        if bfloat16_from_bits(u).to_bits() != u:
            badb += 1
    return (bad16, badb)

def float32_stride_mismatches() -> int:
    """Float32 encodings across the whole range (every 65,521st, a prime
    stride that visits every exponent and many fractions), through the
    float32 and back.

    returns: how many do not come back unchanged.
    """
    var bad = 0
    var u: uint64 = 0
    while u < 4294967296:
        var w = uint32(u)
        if float32_from_bits(w).to_bits() != w:
            bad += 1
        u += 65521
    return bad

def quarter(a: uint32, b: uint32, c: uint32, d: uint32) -> tuple[uint32, uint32, uint32, uint32]:
    """ChaCha's quarter round (RFC 8439, 2.1).

    a: the first word.
    b: the second.
    c: the third.
    d: the fourth.
    returns: the four words after the round.
    """
    var w = a
    var x = b
    var y = c
    var z = d
    w = w.wrapping_add(x)
    z = (z ^ w).rotate_left(16)
    y = y.wrapping_add(z)
    x = (x ^ y).rotate_left(12)
    w = w.wrapping_add(x)
    z = (z ^ w).rotate_left(8)
    y = y.wrapping_add(z)
    x = (x ^ y).rotate_left(7)
    return (w, x, y, z)

def pcg32(state: uint64) -> uint32:
    """PCG32's output of a state (XSH RR: a rotation by the top five bits,
    which may be 0).

    state: the generator's state.
    returns: the output word.
    """
    var xs = uint32(((state >> 18) ^ state) >> 27 & 0xffffffff)
    return xs.rotate_right(int(state >> 59))

def rotation_mismatches() -> int:
    """Rotations by every count from -130 to 130 on words of each width:
    left by n is right by -n, the two undo each other, and a count is
    taken modulo the width.

    returns: how many identities fail.
    """
    var bad = 0
    var a: uint8 = 0xb5
    var b: int16 = -12345
    var c: uint32 = 0xdeadbeef
    var d: uint64 = 0x0123456789abcdef
    var e = -81985529216486896
    for n in range(-130, 131):
        if (
            a.rotate_left(n) != a.rotate_right(-n)
            or a.rotate_left(n).rotate_right(n) != a
            or a.rotate_left(n) != a.rotate_left(n % 8)
        ):
            bad += 1
        if (
            b.rotate_left(n) != b.rotate_right(-n)
            or b.rotate_left(n).rotate_right(n) != b
            or b.rotate_left(n) != b.rotate_left(n % 16)
        ):
            bad += 1
        if (
            c.rotate_left(n) != c.rotate_right(-n)
            or c.rotate_left(n).rotate_right(n) != c
            or c.rotate_left(n) != c.rotate_left(n % 32)
        ):
            bad += 1
        if (
            d.rotate_left(n) != d.rotate_right(-n)
            or d.rotate_left(n).rotate_right(n) != d
            or d.rotate_left(n) != d.rotate_left(n % 64)
        ):
            bad += 1
        if (
            e.rotate_left(n) != e.rotate_right(-n)
            or e.rotate_left(n).rotate_right(n) != e
            or e.rotate_left(n) != e.rotate_left(n % 64)
        ):
            bad += 1
    return bad

def gen_range(x: uint64, n: uint64) -> uint64:
    """A word mapped into [0, n) by the high half of x * n (Lemire's
    method, rand's `gen_range`, without the rejection).

    x: a random word.
    n: the range's size.
    returns: the high half of the product.
    """
    return x.mul_high(n)

def mul_high_mismatches() -> int:
    """The high half of products checked against the exact product,
    rebuilt from 32-bit halves, for words across the range.

    returns: how many differ.
    """
    var bad = 0
    var a: uint64 = 0x9e3779b97f4a7c15
    for i in range(500):
        var b = a.rotate_left(i % 64) ^ uint64(i)
        var a0 = a & 0xffffffff
        var a1 = a >> 32
        var b0 = b & 0xffffffff
        var b1 = b >> 32
        var mid = ((a0 * b0) >> 32) + ((a0 * b1) & 0xffffffff) + ((a1 * b0) & 0xffffffff)
        var hi = a1 * b1 + ((a0 * b1) >> 32) + ((a1 * b0) >> 32) + (mid >> 32)
        if a.mul_high(b) != hi:
            bad += 1
        a = a.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
    return bad

def main():
    """Run."""
    # a float's encoding: sign, 11 exponent bits, 52 fraction bits
    for x in [0.0, -0.0, 1.0, -2.5, 0.1, 5e-324, 2.2250738585072014e-308, 1.7976931348623157e308]:
        print(show64(x))
    print(show64(inf), show64(-inf), show64(nan))
    # and back, every bit kept: a NaN's payload, a signaling NaN
    print(
        float_from_bits(0x3ff8000000000000),
        float_from_bits(0x8000000000000001),
        float_from_bits(0x7ff0000000000000),
    )
    var nans: list[uint64] = [
        0x7ff0000000000001,
        0xfff8dead0000beef,
        0x7ff4000000000000,
        0xffffffffffffffff,
    ]
    print(
        float_round_trips(nans),
        float_round_trips([0, 1, 0x8000000000000000, 0x7fefffffffffffff, 0x000fffffffffffff]),
    )
    var p = float_from_bits(0xfff8dead0000beef)
    print(p, isnan(p), f"{p.to_bits():x}")
    # float32: 1 + 8 + 23 bits; float16: 1 + 5 + 10; bfloat16: 1 + 8 + 7
    var f: float32 = 0.1
    print(
        f"{f.to_bits():08x}",
        f"{float32(1.0).to_bits():08x}",
        f"{float32(-0.0).to_bits():08x}",
        f"{float32(1.4e-45).to_bits():08x}",
    )
    print(
        f"{float32(inf).to_bits():08x}",
        f"{float32(3.4028234663852886e38).to_bits():08x}",
        float32_from_bits(0x3eaaaaab),
    )
    print(
        float32_round_trips(
            [0x7f800001, 0xffc00123, 0x7fbfffff, 0x00000001, 0x807fffff, 0x7f7fffff],
        ),
    )
    var q = float32_from_bits(0xffc00123)
    print(q, f"{q.to_bits():08x}", f"{float32_from_bits(0x7f800001).to_bits():08x}")
    var h: float16 = 1.0
    print(
        f"{h.to_bits():04x}",
        f"{float16(65504.0).to_bits():04x}",
        f"{float16(-0.0).to_bits():04x}",
        float16_from_bits(0x0001),
        float16_from_bits(0x7bff),
    )
    var g: bfloat16 = 1.0
    print(
        f"{g.to_bits():04x}",
        f"{bfloat16(-3.0).to_bits():04x}",
        bfloat16_from_bits(0x0001),
        bfloat16_from_bits(0x7f7f),
    )
    print(
        f"{float16_from_bits(0x7e01).to_bits():04x}",
        f"{float16_from_bits(0xfc01).to_bits():04x}",
        f"{bfloat16_from_bits(0x7f81).to_bits():04x}",
    )
    print(half_mismatches(), float32_stride_mismatches())
    # a value through a list and back
    var xs: list[float] = [float_from_bits(0x7ff8000000000123), 1.5]
    print(f"{xs[0].to_bits():016x}", f"{xs[1].to_bits():016x}")
    var ys: list[float32] = [float32_from_bits(0x7fc00123), float32(2.0)]
    print(f"{ys[0].to_bits():08x}", f"{ys[1].to_bits():08x}")
    # rotations: the bits shifted out come back in at the other end
    var w: uint32 = 0x80000001
    print(
        w.rotate_left(1),
        w.rotate_right(1),
        w.rotate_left(0),
        w.rotate_left(32),
        w.rotate_left(33),
        w.rotate_right(-1),
    )
    print(
        f"{uint64(0x0123456789abcdef).rotate_left(8):016x}",
        f"{uint64(0x0123456789abcdef).rotate_right(4):016x}",
    )
    print(
        int8(-128).rotate_left(1),
        int8(1).rotate_right(1),
        int16(-2).rotate_left(4),
        int32(-2147483647).rotate_left(1),
    )
    print(
        (-1).rotate_right(5),
        (1).rotate_right(1),
        uint8(0b1001_0110).rotate_left(3),
        uint16(0xf00f).rotate_right(4),
    )
    print(quarter(0x11111111, 0x01020304, 0x9b8d6f43, 0x01234567))
    print(pcg32(0x853c49e6748fea9b), pcg32(0x0000000000000001), pcg32(0xffffffffffffffff))
    print(rotation_mismatches())
    var bytes: list[uint8] = [1, 2, 128]
    print(bytes[2].rotate_left(1), bytes[0].rotate_right(1))
    # a simd's lanes, each rotated by one count
    var v: simd[uint32, 4] = simd(
        [uint32(0x11111111), uint32(0x80000001), uint32(0xdeadbeef), uint32(1)],
    )
    print(v.rotate_left(16), v.rotate_right(7), v.rotate_left(0))
    var k = 13
    var qv: simd[uint64, 2] = simd([uint64(0x0123456789abcdef), uint64(1)])
    print(qv.rotate_left(k), qv.rotate_right(k + 64))
    var s8: simd[int8, 4] = simd([int8(-128), int8(1), int8(-2), int8(64)])
    print(s8.rotate_left(1), s8.rotate_right(k))
    # the high half of a product: with wrapping_mul's low half, the exact
    # 128-bit product of two 64-bit words
    var m: uint64 = 0xffffffffffffffff
    print(
        m.mul_high(m),
        m.wrapping_mul(m),
        m.mul_high(2),
        uint64(1 << 32).mul_high(1 << 32),
        uint64(0).mul_high(m),
    )
    print(
        gen_range(0x8000000000000000, 10),
        gen_range(m, 6),
        gen_range(0, 6),
        mul_high_mismatches(),
    )
    var big = 9223372036854775807
    var neg = -9223372036854775807 - 1
    print(
        big.mul_high(big),
        neg.mul_high(neg),
        neg.mul_high(big),
        (-1).mul_high(1),
        (-3).mul_high(5),
        (3).mul_high(5),
    )
    print(
        uint32(0xffffffff).mul_high(0xffffffff),
        int32(-2147483648).mul_high(-2147483648),
        int32(-7).mul_high(3),
    )
    print(
        uint8(200).mul_high(200),
        int8(-128).mul_high(127),
        uint16(65535).mul_high(2),
        int16(-1).mul_high(-1),
    )
    var ws: list[uint64] = [m, 3]
    print(ws[0].mul_high(ws[1]))
