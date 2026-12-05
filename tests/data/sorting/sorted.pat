"""`sorted(xs, reverse = true)` and `sorted(xs, key = f)` with and without
`reverse`: lists of the scalar types and keys of every kind (the compiled
modes sort the values, or the keys with their positions, themselves), keys
that are strings, tuples and class instances (through `<`, comparison for
comparison). Every order is the interpreter's: stable in both directions,
NaN and the zeros of both signs where the comparisons put them. Each mode
prints what the interpreter prints."""

var CALLS: list[int] = []

@clone
class Rec:
    """A record ordered by its key alone.

    key: what `<` compares.
    tag: where the record started (it shows a sort's stability).
    """
    key: int
    tag: int

    @trait(Ord)
    operator <(self: Rec, other: Rec) -> bool:
        """Less-than, by key.

        other: the record to compare with.
        returns: whether the key is less.
        """
        return self.key < other.key

    @trait(Ord)
    operator >(self: Rec, other: Rec) -> bool:
        """Greater-than, by key.

        other: the record to compare with.
        returns: whether the key is greater.
        """
        return other.key < self.key

    @trait(Ord)
    operator <=(self: Rec, other: Rec) -> bool:
        """Less-or-equal, by key.

        other: the record to compare with.
        returns: whether the key is not greater.
        """
        return not (other.key < self.key)

    @trait(Ord)
    operator >=(self: Rec, other: Rec) -> bool:
        """Greater-or-equal, by key.

        other: the record to compare with.
        returns: whether the key is not less.
        """
        return not (self.key < other.key)

def next_rand(x: int) -> int:
    """The next value of a linear congruential generator.

    x: the value.
    returns: the next one, in [0, 2^31).
    """
    return (x * 1103515245 + 12345) % 2147483648

def ints(n: int, span: int, seed: int) -> list[int]:
    """Pseudo-random ints, negatives and duplicates among them.

    n: how many.
    span: the values lie in [-span, span).
    seed: the generator's start.
    returns: the list.
    """
    var xs: list[int] = []
    var x = seed
    for _ in range(n):
        x = next_rand(x)
        xs.append(x % (2 * span) - span)
    return xs

def floats(n: int, seed: int, nans: bool) -> list[float]:
    """Pseudo-random floats: many repeated, some zeros of both signs, an
    infinity at each end, NaNs when asked.

    n: how many.
    seed: the generator's start.
    nans: whether some are NaN.
    returns: the list.
    """
    var nan = 0.0 / 0.0
    var inf = 1.0 / 0.0
    var xs: list[float] = []
    var x = seed
    for _ in range(n):
        x = next_rand(x)
        var m = x % 16
        if m == 0:
            xs.append(0.0)
        elif m == 1:
            xs.append(-0.0)
        elif m == 2 and nans:
            xs.append(nan)
        elif m == 3 and x % 5 == 0:
            xs.append(inf if x % 2 == 0 else -inf)
        else:
            xs.append(float(x % 2000 - 1000) / 8.0)
    return xs

def digest_ints(xs: list[int]) -> int:
    """A digest of a list that fails on any element out of place.

    xs: the values.
    returns: a position-weighted sum.
    """
    var h = 0
    for v in xs:
        h = (h * 31 + v % 1000000007 + 1000000007) % 1000000007
    return h

def digest_floats(xs: list[float]) -> str:
    """The floats of a list as a digest, so that NaN and the sign of a
    zero count.

    xs: the values.
    returns: the digest and a digest of the zeros' signs.
    """
    var h = 0
    var zeros = 0
    for v in xs:
        if v != v:
            h = (h * 31 + 7) % 1000000007
        elif v == 0.0:
            zeros = (zeros * 3 + (1 if 1.0 / v < 0.0 else 2)) % 1000000007
            h = (h * 31 + 3) % 1000000007
        elif v - v != 0.0:
            h = (h * 31 + (11 if v > 0.0 else 13)) % 1000000007
        else:
            h = (h * 31 + int(v * 8.0) + 100000) % 1000000007
    return f"{h} {zeros}"

def key_low(x: int) -> int:
    """A key that drops most of the value (many ties: stability shows).

    x: the value.
    returns: x modulo 7.
    """
    return x % 7

def key_neg(x: int) -> int:
    """A key that reverses the order.

    x: the value.
    returns: -x.
    """
    return -x

def key_float(x: int) -> float:
    """A float key with many ties, and zeros of both signs.

    x: the value.
    returns: a float of x modulo 9, a zero of either sign for some.
    """
    var m = x % 9
    if m == 0:
        return 0.0
    if m == 1:
        return -0.0
    return float(m) / 2.0

def key_float_nan(x: int) -> float:
    """A float key that is NaN for some values.

    x: the value.
    returns: a float of x modulo 5, NaN for some.
    """
    var m = x % 5
    if m == 4:
        return 0.0 / 0.0
    return float(m) - 1.5

def key_str(x: int) -> str:
    """A string key with ties.

    x: the value.
    returns: a word.
    """
    var m = x % 6
    return "w" + str(m * 7 % 6)

def key_pair(x: int) -> (int, int):
    """A tuple key with ties.

    x: the value.
    returns: two small numbers.
    """
    return (x % 3, x % 2)

def key_rec(x: int) -> Rec:
    """A class key through `<`, with ties.

    x: the value.
    returns: a record.
    """
    return Rec(x % 4, x)

def key_i8(x: int) -> int8:
    """An int8 key.

    x: the value.
    returns: x modulo 11, signed.
    """
    return int8(x % 11 - 5)

def key_u8(x: int) -> uint8:
    """A uint8 key.

    x: the value.
    returns: x modulo 200.
    """
    return uint8(x % 200)

def key_i16(x: int) -> int16:
    """An int16 key.

    x: the value.
    returns: x modulo 13, signed.
    """
    return int16(x % 13 - 6)

def key_u16(x: int) -> uint16:
    """A uint16 key.

    x: the value.
    returns: x modulo 5000.
    """
    return uint16(x % 5000)

def key_i32(x: int) -> int32:
    """An int32 key.

    x: the value.
    returns: x modulo 17, signed.
    """
    return int32(x % 17 - 8)

def key_u32(x: int) -> uint32:
    """A uint32 key.

    x: the value.
    returns: x, wide.
    """
    return uint32(x % 4000000000)

def key_u64(x: int) -> uint64:
    """A uint64 key, some above 2^63.

    x: the value.
    returns: a wide number.
    """
    return uint64(x % 4) * uint64(4611686018427387904) + uint64(x % 3)

def key_f32(x: int) -> float32:
    """A float32 key with ties.

    x: the value.
    returns: a small float.
    """
    return float32(x % 7) / float32(2.0)

def key_char(x: int) -> char:
    """A char key with ties.

    x: the value.
    returns: a letter.
    """
    var cs = ['q', 'a', 'z', 'b', 'm']
    return cs[x % 5]

def key_logged(x: int) -> int:
    """A key that records each call.

    x: the value.
    returns: x modulo 5.
    """
    CALLS.append(x)
    return x % 5

def show_ints(name: str, xs: list[int]):
    """Print what shows a list of ints: its length, its ends and its digest.

    name: what the list is.
    xs: the values.
    """
    var ends = "-"
    if len(xs) > 0:
        ends = f"{xs[0]} {xs[len(xs) // 2]} {xs[len(xs) - 1]}"
    print(name, len(xs), ends, digest_ints(xs))

def show_floats(name: str, xs: list[float]):
    """Print what shows a list of floats, NaNs and the zeros' signs included.

    name: what the list is.
    xs: the values.
    """
    print(name, len(xs), digest_floats(xs))

def by_ints(n: int):
    """Sort a list of ints of length n by every form.

    n: the length.
    """
    var xs = ints(n, 50, n + 1)
    show_ints(f"rev{n}", sorted(xs, reverse = true))
    show_ints(f"low{n}", sorted(xs, key = key_low))
    show_ints(f"lowr{n}", sorted(xs, key = key_low, reverse = true))
    show_ints(f"neg{n}", sorted(xs, key = key_neg))
    show_ints(f"negr{n}", sorted(xs, key = key_neg, reverse = true))
    show_ints(f"str{n}", sorted(xs, key = key_str))
    show_ints(f"strr{n}", sorted(xs, key = key_str, reverse = true))
    show_ints(f"float{n}", sorted(xs, key = key_float))
    show_ints(f"floatr{n}", sorted(xs, key = key_float, reverse = true))
    show_ints(f"nan{n}", sorted(xs, key = key_float_nan))
    show_ints(f"nanr{n}", sorted(xs, key = key_float_nan, reverse = true))
    show_ints(f"pair{n}", sorted(xs, key = key_pair))
    show_ints(f"pairr{n}", sorted(xs, key = key_pair, reverse = true))
    show_ints(f"rec{n}", sorted(xs, key = key_rec))
    show_ints(f"recr{n}", sorted(xs, key = key_rec, reverse = true))

def by_floats(n: int):
    """Sort lists of floats of length n, with NaNs and without, reversed.

    n: the length.
    """
    var xs = floats(n, n + 5, true)
    var ys = floats(n, n + 9, false)
    show_floats(f"frev{n}", sorted(xs, reverse = true))
    show_floats(f"fup{n}", sorted(xs))
    show_floats(f"grev{n}", sorted(ys, reverse = true))
    show_floats(f"gup{n}", sorted(ys))
    var low: list[int] = []
    for i in range(len(ys)):
        low.append(i)
    # positions ordered by float keys taken from the lists: zeros of both
    # signs and ties, then the same with NaNs
    show_ints(f"fk{n}", sorted(low, key = lambda i: ys[i]))
    show_ints(f"fkr{n}", sorted(low, key = lambda i: ys[i], reverse = true))
    show_ints(f"fn{n}", sorted(low, key = lambda i: xs[i]))
    show_ints(f"fnr{n}", sorted(low, key = lambda i: xs[i], reverse = true))

def small_keys():
    """Sort by keys of the fixed-width types and char."""
    var xs = ints(400, 1000, 17)
    show_ints("i8", sorted(xs, key = key_i8))
    show_ints("i8r", sorted(xs, key = key_i8, reverse = true))
    show_ints("u8", sorted(xs, key = key_u8))
    show_ints("u8r", sorted(xs, key = key_u8, reverse = true))
    show_ints("i16", sorted(xs, key = key_i16))
    show_ints("i16r", sorted(xs, key = key_i16, reverse = true))
    show_ints("u16", sorted(xs, key = key_u16))
    show_ints("u16r", sorted(xs, key = key_u16, reverse = true))
    show_ints("i32", sorted(xs, key = key_i32))
    show_ints("i32r", sorted(xs, key = key_i32, reverse = true))
    show_ints("u32", sorted(xs, key = key_u32))
    show_ints("u32r", sorted(xs, key = key_u32, reverse = true))
    show_ints("u64", sorted(xs, key = key_u64))
    show_ints("u64r", sorted(xs, key = key_u64, reverse = true))
    show_ints("f32", sorted(xs, key = key_f32))
    show_ints("f32r", sorted(xs, key = key_f32, reverse = true))
    show_ints("char", sorted(xs, key = key_char))
    show_ints("charr", sorted(xs, key = key_char, reverse = true))

def small_values():
    """Sort lists of the fixed-width types and char, reversed."""
    var a: list[int8] = []
    var b: list[uint8] = []
    var c: list[int16] = []
    var d: list[uint16] = []
    var e: list[int32] = []
    var f: list[uint32] = []
    var g: list[uint64] = []
    var h: list[float32] = []
    var x = 7
    for i in range(300):
        x = next_rand(x)
        a.append(int8(x % 256 - 128))
        b.append(uint8(x % 256))
        c.append(int16(x % 65536 - 32768))
        d.append(uint16(x % 65536))
        e.append(int32(x - 1073741824))
        f.append(uint32(x * 2))
        g.append(uint64(x) * uint64(4294967291) + uint64(x % 2) * uint64(9223372036854775808))
        h.append(float32(x % 1000 - 500) / float32(16.0))
    var ra = sorted(a, reverse = true)
    var rb = sorted(b, reverse = true)
    var rc = sorted(c, reverse = true)
    var rd = sorted(d, reverse = true)
    var re = sorted(e, reverse = true)
    var rf = sorted(f, reverse = true)
    var rg = sorted(g, reverse = true)
    var rh = sorted(h, reverse = true)
    print(ra[0], ra[150], ra[299], rb[0], rb[150], rb[299])
    print(rc[0], rc[150], rc[299], rd[0], rd[150], rd[299])
    print(re[0], re[150], re[299], rf[0], rf[150], rf[299])
    print(rg[0], rg[150], rg[299], rh[0], rh[150], rh[299])
    var ok = true
    for i in range(1, 300):
        if ra[i] > ra[i - 1] or rb[i] > rb[i - 1] or rc[i] > rc[i - 1] or rd[i] > rd[i - 1]:
            ok = false
        if re[i] > re[i - 1] or rf[i] > rf[i - 1] or rg[i] > rg[i - 1] or rh[i] > rh[i - 1]:
            ok = false
    print(ok)
    var h2: list[float32] = [
        float32(2.5),
        float32(0.0 / 0.0),
        float32(-1.0),
        float32(0.0),
        float32(-0.0),
        float32(1.0 / 0.0),
        float32(-0.0),
        float32(0.0),
    ]
    print(sorted(h2, reverse = true), sorted(h2, reverse = true, key = lambda v: -v))
    var h3: list[float32] = [
        float32(2.5),
        float32(-1.0),
        float32(0.0),
        float32(-0.0),
        float32(1.0),
        float32(-0.0),
        float32(0.0),
    ]
    print(sorted(h3, reverse = true), sorted(h3, key = lambda v: v * v))
    var cs = ['q', 'a', 'z', 'a', 'm']
    print(sorted(cs, reverse = true), sorted(cs, key = lambda ch: ch, reverse = true))

def small_floats():
    """Small lists of floats: zeros of both signs, NaN, infinities."""
    var zeros = [0.0, -0.0, -0.0, 0.0, 3.0, -0.0, 0.0 / 0.0, 0.0, -3.0, -0.0, 0.0 / 0.0, 0.0]
    print(sorted(zeros, reverse = true))
    print(sorted(zeros))
    print(sorted(zeros, key = lambda v: v))
    print(sorted(zeros, key = lambda v: v, reverse = true))
    print(sorted(zeros, key = lambda v: -v))
    var nans = [0.0 / 0.0, 1.0, 0.0 / 0.0, -1.0, 2.0, 0.0 / 0.0]
    print(sorted(nans, reverse = true), sorted(nans), sorted(nans, key = lambda v: v))
    print(sorted(nans, key = lambda v: v, reverse = true))
    var inf = 1.0 / 0.0
    var mix = [inf, -inf, 0.0, -0.0, inf, 1.5, -inf]
    print(sorted(mix, reverse = true), sorted(mix, key = lambda v: v, reverse = true))
    var tiny = [0.0 / 0.0, 1.0]
    print(sorted(tiny, reverse = true), sorted(tiny, key = lambda v: v, reverse = true))
    var one = [2.5]
    print(sorted(one, reverse = true), sorted(one, key = lambda v: v))
    var nothing: list[float] = []
    print(sorted(nothing, reverse = true), sorted(nothing, key = lambda v: v))

def other_values():
    """Reverse and key sorts of strings, tuples and class instances."""
    var words = ["pear", "fig", "apple", "fig", "kiwi", "banana", "apple", "cherry"]
    print(sorted(words, reverse = true))
    print(sorted(words, key = lambda w: len(w)))
    print(sorted(words, key = lambda w: len(w), reverse = true))
    print(sorted(words, key = lambda w: w[0:1], reverse = true))
    for i in range(300):
        words.append(f"w{(i * 7919) % 301}")
    var r = sorted(words, reverse = true)
    print(len(r), r[0], r[150], r[len(r) - 1])
    var pairs = [(2, 1), (1, 5), (2, 0), (1, 5), (0, 9)]
    print(
        sorted(pairs, reverse = true),
        sorted(pairs, key = lambda p: p[0]),
        sorted(pairs, key = lambda p: p[0], reverse = true),
    )
    var rs: list[Rec] = []
    var keys = ints(60, 4, 5)
    for i in range(60):
        rs.append(Rec(keys[i] + 4, i))
    var down = sorted(rs, reverse = true)
    var bykey = sorted(rs, key = lambda q: q.key)
    var bykeyr = sorted(rs, key = lambda q: q.key, reverse = true)
    var downtags = ""
    var uptags = ""
    var uprtags = ""
    for i in range(60):
        downtags += f"{down[i].key}.{down[i].tag} "
        uptags += f"{bykey[i].key}.{bykey[i].tag} "
        uprtags += f"{bykeyr[i].key}.{bykeyr[i].tag} "
    print(downtags)
    print(uptags)
    print(uprtags)
    var dig = ints(1000, 1000, 3)
    var recs: list[Rec] = []
    for i in range(1000):
        recs.append(Rec(dig[i], i))
    var byf = sorted(recs, key = lambda q: q.key)
    var ok = true
    for i in range(1, 1000):
        if (
            byf[i].key < byf[i - 1].key
            or (byf[i].key == byf[i - 1].key and byf[i].tag < byf[i - 1].tag)
        ):
            ok = false
    print("recs", ok)
    # the sorted lists hold copies: changing one changes neither the
    # source nor the other
    var src: list[Rec] = [Rec(2, 0), Rec(1, 1), Rec(3, 2)]
    var s1 = sorted(src, key = lambda q: q.key)
    var s2 = sorted(src, reverse = true)
    var s3 = sorted(src, key = lambda q: q.key, reverse = true)
    s1[0].tag = 100
    s2[0].tag = 200
    s3[0].tag = 300
    print(
        src[0].tag,
        src[1].tag,
        src[2].tag,
        s1[0].tag,
        s2[0].tag,
        s3[0].tag,
        s1[1].tag,
        s2[1].tag,
        s3[1].tag,
    )

def logged():
    """A key function is called once per element, in order, before any
    comparison."""
    var xs = [5, 3, 8, 1, 9, 2, 7, 4, 6, 0, 11, 13, 12, 10, 15, 14, 18, 17, 16, 19, 22, 21, 20]
    for r in [false, true]:
        CALLS.clear()
        var s = sorted(xs, key = key_logged, reverse = r)
        print(CALLS, s)
    CALLS.clear()
    var e: list[int] = []
    print(sorted(e, key = key_logged), CALLS)

def main():
    """Run."""
    # lengths around the algorithm's thresholds (runs of 16), a few
    # hundred, and many
    for n in [0, 1, 2, 3, 15, 16, 17, 31, 32, 33, 100, 333, 1000, 4097]:
        by_ints(n)
        by_floats(n)
    small_keys()
    small_values()
    small_floats()
    other_values()
    logged()
    var asc: list[int] = []
    var desc: list[int] = []
    for i in range(600):
        asc.append(i * 3 - 100)
        desc.append(100 - i * 3)
    show_ints("asc", sorted(asc, reverse = true))
    show_ints("desc", sorted(desc, reverse = true))
    show_ints("ascneg", sorted(asc, key = key_neg))
    show_ints("descneg", sorted(desc, key = key_neg, reverse = true))
    var same = ints(100, 1, 9)
    show_ints("same", sorted(same, reverse = true))
    show_ints("samek", sorted(same, key = key_low, reverse = true))
