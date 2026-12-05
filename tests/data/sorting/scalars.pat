"""Lists sorted by `xs.sort()` and `sorted(xs)`: lists of the scalar types
(the compiled modes sort their values themselves), of strings and of
class instances (their elements through `<`, comparison for comparison).
Each mode prints what the interpreter prints."""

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

def floats(n: int, seed: int) -> list[float]:
    """Pseudo-random floats: many repeated, some zeros of both signs and
    some NaNs, an infinity at each end.

    n: how many.
    seed: the generator's start.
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
        elif m == 2:
            xs.append(nan)
        elif m == 3 and x % 5 == 0:
            xs.append(inf if x % 2 == 0 else -inf)
        else:
            xs.append(float(x % 2000 - 1000) / 8.0)
    return xs

def zero_signs(xs: list[float]) -> list[bool]:
    """The signs of the zeros in a list, in order.

    xs: the values.
    returns: for each zero, whether it is negative.
    """
    var out: list[bool] = []
    for v in xs:
        if v == 0.0:
            out.append(1.0 / v < 0.0)
    return out

def ordered_ints(xs: list[int]) -> bool:
    """Is a list non-decreasing?

    xs: the values.
    returns: whether no element is less than the one before.
    """
    for i in range(1, len(xs)):
        if xs[i] < xs[i - 1]:
            return false
    return true

def check_ints(name: str, xs: var list[int]):
    """Sort a list of ints, and print what shows the result: the length,
    the ends, the middle, whether it is ordered, a position-weighted sum
    (it fails on any element out of place), the sum of the input's, and
    whether `sorted` gave the same list.

    name: what the list is.
    xs: the values (sorted in place).
    """
    var before = 0
    for v in xs:
        before = (before + v) % 1000000007
    var copy = sorted(xs)
    xs.sort()
    var weighted = 0
    for i in range(len(xs)):
        weighted = (weighted * 31 + xs[i] % 1000000007) % 1000000007
    var ends = "-"
    if len(xs) > 0:
        ends = f"{xs[0]} {xs[len(xs) // 2]} {xs[len(xs) - 1]}"
    print(name, len(xs), ends, ordered_ints(xs), weighted, before, copy == xs)

def check_floats(name: str, xs: var list[float]):
    """Sort a list of floats, and print what shows the result: the length,
    the ends, the count of NaNs (all last), whether the numbers are
    ordered, whether the zeros kept their signs' order, a weighted sum of
    the finite numbers, and whether `sorted` gave the same list.

    name: what the list is.
    xs: the values (sorted in place).
    """
    var signs = zero_signs(xs)
    var copy = sorted(xs)
    xs.sort()
    var nans = 0
    var ordered = true
    var weighted = 0.0
    for i in range(len(xs)):
        if xs[i] != xs[i]:
            nans += 1
        elif nans > 0:
            ordered = false
        elif i > 0 and xs[i] < xs[i - 1]:
            ordered = false
        if xs[i] == xs[i] and xs[i] - xs[i] == 0.0:
            weighted = weighted * 0.5 + xs[i]
    var ends = "-"
    if len(xs) > nans:
        ends = f"{xs[0]} {xs[len(xs) - 1 - nans]}"
    var same = true
    for i in range(len(xs)):
        if not (xs[i] == copy[i] or (xs[i] != xs[i] and copy[i] != copy[i])):
            same = false
    print(name, len(xs), ends, nans, ordered, zero_signs(xs) == signs, weighted, same)

def check_recs(n: int, span: int, seed: int):
    """Sort records on a key with many ties, and print whether the keys
    are ordered and the tags of equal keys ascend (stable).

    n: how many.
    span: the keys lie in [0, 2 span).
    seed: the generator's start.
    """
    var keys = ints(n, span, seed)
    var rs: list[Rec] = []
    for i in range(n):
        rs.append(Rec(keys[i] + span, i))
    rs.sort()
    var ok = true
    var weighted = 0
    for i in range(n):
        if (
            i > 0
            and (rs[i].key < rs[i - 1].key or (rs[i].key == rs[i - 1].key and rs[i].tag < rs[i - 1].tag))
        ):
            ok = false
        weighted = (weighted * 31 + rs[i].tag) % 1000000007
    print("recs", n, ok, weighted)

def small_types():
    """Sort lists of the fixed-width types and char."""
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
    a.sort()
    b.sort()
    c.sort()
    d.sort()
    e.sort()
    f.sort()
    g.sort()
    h.sort()
    print(a[0], a[150], a[299], b[0], b[150], b[299])
    print(c[0], c[150], c[299], d[0], d[150], d[299])
    print(e[0], e[150], e[299], f[0], f[150], f[299])
    print(g[0], g[150], g[299], h[0], h[150], h[299])
    var ok = true
    for i in range(1, 300):
        if a[i] < a[i - 1] or b[i] < b[i - 1] or c[i] < c[i - 1] or d[i] < d[i - 1]:
            ok = false
        if e[i] < e[i - 1] or f[i] < f[i - 1] or g[i] < g[i - 1] or h[i] < h[i - 1]:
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
    h2.sort()
    print(h2)
    var cs = ['q', 'a', 'z', 'a', 'm']
    cs.sort()
    print(cs)

def main():
    """Run."""
    # lengths around the algorithm's thresholds (runs of 16), a few
    # hundred, and many
    for n in [0, 1, 2, 3, 15, 16, 17, 31, 32, 33, 100, 333, 1000, 4097]:
        var xs = ints(n, 50, n + 1)
        check_ints(f"ints{n}", xs)
        var fs = floats(n, n + 5)
        check_floats(f"floats{n}", fs)
    var wide = ints(500, 1073741824, 3)
    for i in range(len(wide)):
        wide[i] = wide[i] * 3000000011
    check_ints("wide", wide)
    var same = ints(100, 1, 9)
    check_ints("same", same)
    var asc: list[int] = []
    var desc: list[int] = []
    for i in range(600):
        asc.append(i * 3 - 100)
        desc.append(100 - i * 3)
    check_ints("ascending", asc)
    check_ints("descending", desc)
    var fasc: list[float] = []
    var fdesc: list[float] = []
    for i in range(600):
        fasc.append(float(i) / 4.0)
        fdesc.append(float(600 - i) / 4.0)
    check_floats("fascending", fasc)
    check_floats("fdescending", fdesc)
    var zeros = [0.0, -0.0, -0.0, 0.0, 3.0, -0.0, 0.0 / 0.0, 0.0, -3.0, -0.0, 0.0 / 0.0, 0.0]
    zeros.sort()
    print(zeros)
    var tiny = [0.0 / 0.0, 1.0]
    tiny.sort()
    print(tiny)
    small_types()
    var words = ["pear", "fig", "apple", "fig", "kiwi", "banana", "apple", "cherry"]
    words.sort()
    print(words)
    for i in range(300):
        words.append(f"w{(i * 7919) % 301}")
    words.sort()
    print(len(words), words[0], words[150], words[len(words) - 1])
    print(sorted(words)[100] == words[100])
    check_recs(0, 3, 1)
    check_recs(5, 3, 1)
    check_recs(500, 20, 4)
    var ws = sorted(["b", "a", "c"], reverse = true)
    print(ws, sorted([3, 1, 2], reverse = true), sorted([2.5, 0.0 / 0.0, -1.0]))
