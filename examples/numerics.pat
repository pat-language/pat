"""numerics.pat — the fixed-width numeric types.

`int8` .. `uint64`, `float16`, `bfloat16` and `float32` next to `int`
(`int64`) and `float` (`float64`): a literal takes the type its context
expects, the widths never mix implicitly, arithmetic panics on
overflow and wrapping is explicit.
"""

class Base:
    """A sequenced base with its quality.

    code: the base's 2-bit code
    quality: the Phred quality score
    """
    code: uint8
    quality: uint16

def encode(base: char) -> uint64:
    """The 2-bit code of a nucleotide.

    base: A, C, G or T
    returns: 0, 1, 2 or 3
    """
    if base == 'A':
        return 0
    if base == 'C':
        return 1
    if base == 'G':
        return 2
    return 3

def kmers(seq: str, k: int) -> list[uint64]:
    """The 2-bit packed k-mers of a sequence, rolled into a uint64.

    seq: the nucleotides
    k: the k-mer length (at most 32)
    returns: one packed k-mer per position
    """
    mask: uint64 = (1 << (2 * k)) - 1
    var out: list[uint64] = []
    var x: uint64 = 0
    var n = 0
    for c in seq:
        x = ((x << 2) | encode(c)) & mask
        n += 1
        if n >= k:
            out.append(x)
    return out

def fnv1a(seq: str) -> uint64:
    """The FNV-1a hash of a sequence (wrapping multiplication).

    seq: the nucleotides
    returns: the 64-bit hash
    """
    var h: uint64 = 0xcbf29ce484222325
    for c in seq:
        h = (h ^ encode(c)).wrapping_mul(0x100000001b3)
    return h

def main():
    """Run."""
    # integers: a literal takes the expected type
    small: uint8 = 200
    print(small + 55, small.wrapping_add(100), int(small) * 1000)
    signed: int8 = -128
    print(signed, signed + 127, int16(signed) * 2)
    print(uint32(4000000000), uint64(18446744073709551615), int32(-7) / 2, int32(-7) % 2)
    # `/` truncates, `//` floors, `%` takes the divisor's sign, `rem` the dividend's
    print(int32(-7) // 2, int32(7) % -2, int32(-7).rem(2), -7.5 // 2.0, -7.5 % 2.0)
    # bits: masks and shifts on the unsigned types
    print(kmers("ACGTAC", 3), fnv1a("GATTACA"))
    x: uint16 = 0b1010_0000_1111_0000
    print(x >> 4, x & 0xff, ~x, x << 4)
    print(x.count_ones(), int8(-1).count_ones(), (-1).count_ones(), fnv1a("GATTACA").count_ones())
    print(
        x.trailing_zeros(),
        x.leading_zeros(),
        uint8(0).trailing_zeros(),
        uint8(1).leading_zeros(),
    )
    print(
        (0).trailing_zeros(),
        int8(-128).trailing_zeros(),
        (12).trailing_zeros(),
        (1).leading_zeros(),
    )
    # floats: computed at the type's precision
    third: float32 = 1.0 / 3.0
    print(third, float32(0.1), float(float32(0.1)))
    h: float16 = 0.1
    print(h, h * 3, float16(65504.0), float16(1.0) / 3)
    b: bfloat16 = 3.14159
    print(b, b * 2, bfloat16(1.0e30))
    # collections and fields hold them
    var counts: dict[uint8, int] = {}
    for q in [30, 40, 30]:
        counts[uint8(q)] = counts.get(uint8(q)).unwrap_or(0) + 1
    print(counts)
    reads = [Base(2, 37), Base(0, 40)]
    var total: uint16 = 0
    for r in reads:
        total = total + r.quality
    print(total, reads[0].code, type(total))
    # conversions are checked
    print(uint8(255.9), int(float32(2.5)), float32(16777217))
    # in registers: arithmetic and comparisons of one kind, checked
    var a: int32 = 100000
    var n: int32 = 3
    print(a + n, a - n, a * n, a / n, a % n, -a / n, a & n, a | n, a ^ n)
    print(a < n, a == n, a >= n)
    var acc: int32 = 0
    for i in range(10):
        acc = acc + int32(i) * n
    acc += n
    print(acc, int(acc) + 1, float(acc))
    var u: uint8 = 250
    var v: uint8 = 5
    print(u + v, u - v, u / v, u > v)
    var big: uint64 = 18000000000000000000
    var one: uint64 = 1
    print(big + one, big > one, big / one)
    var f: float32 = 0.1
    var g: float32 = 0.2
    print(f + g, f * g, f < g, float(f))
    xs: list[int32] = [a, n, acc]
    print(xs, xs[0] + n)
    # floats sort in a total order: ascending, every NaN last, equal
    # elements in their order
    var nan = 0.0 / 0.0
    var fs = [2.5, nan, -1.0, 1.0 / 0.0, 0.0, -0.0, -1.0 / 0.0, 1e-300]
    fs.sort()
    print(fs, nan < 1.0, nan >= 1.0)
    var fs32: list[float32] = [g, f, float32(nan), f + g]
    fs32.sort()
    print(fs32)
