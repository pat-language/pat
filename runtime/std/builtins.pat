# names: __abs __min2 __max2 __min_of __max_of __min_or __max_or __min_key __max_key
# names: __sum __sum_float __any __all __sorted __sorted_key __round __round_to __enumerate __zip __zip3
"""Python's builtins over values and iterables: `abs`, `min`, `max`,
`sum`, `round`, `sorted`, `any`, `all`, `enumerate`, `zip`.

A call of one of these names lowers to the function of its form
(src/hir.rs, `Lowerer::builtin_call`): `min(a, b)` to `__min2`, `min(xs)`
to `__min_of`, `min(xs, key = f)` to `__min_key`, and so on; a
`for i, x in enumerate(xs)` loop counts in place, without a list. A
program that defines one of the names itself calls its own.
"""

def __abs[T: Ord + Neg + Clone](x: T, zero: T) -> T:
    """`abs(x)`: x without its sign (a float's -0.0 is 0.0; NaN stays
    NaN).

    x: a signed number.
    zero: T's zero.
    returns: |x|.
    """
    if x < zero:
        return -x
    if x == zero:
        return zero.clone()
    return x.clone()

def __min2[T: Ord + Clone](a: T, b: T) -> T:
    """`min(a, b)`: the smaller, a on a tie.

    a: the first value.
    b: the second.
    returns: b when b < a, else a.
    """
    if b < a:
        return b.clone()
    return a.clone()

def __max2[T: Ord + Clone](a: T, b: T) -> T:
    """`max(a, b)`: the larger, a on a tie.

    a: the first value.
    b: the second.
    returns: b when b > a, else a.
    """
    if b > a:
        return b.clone()
    return a.clone()

def __min_of[T: Ord + Clone](xs: Iterable[T]) -> T:
    """`min(xs)`: the smallest element, the first of equal ones; an empty
    xs panics (Python's ValueError).

    xs: the values.
    returns: the smallest.
    """
    var best: list[T] = []
    for x in xs:
        if best.len() == 0:
            best.append(x.clone())
        elif x < best[0]:
            best[0] = x.clone()
    if best.len() == 0:
        panic("ValueError: min() of an empty sequence")
    return best[0].clone()

def __max_of[T: Ord + Clone](xs: Iterable[T]) -> T:
    """`max(xs)`: the largest element, the first of equal ones; an empty
    xs panics (Python's ValueError).

    xs: the values.
    returns: the largest.
    """
    var best: list[T] = []
    for x in xs:
        if best.len() == 0:
            best.append(x.clone())
        elif x > best[0]:
            best[0] = x.clone()
    if best.len() == 0:
        panic("ValueError: max() of an empty sequence")
    return best[0].clone()

def __min_or[T: Ord + Clone](xs: Iterable[T], default: T) -> T:
    """`min(xs, default = d)`: the smallest element, or d when xs is
    empty.

    xs: the values.
    default: the value for an empty xs.
    returns: the smallest, or default.
    """
    var best = default.clone()
    var seen = false
    for x in xs:
        if not seen or x < best:
            best = x.clone()
            seen = true
    return best

def __max_or[T: Ord + Clone](xs: Iterable[T], default: T) -> T:
    """`max(xs, default = d)`: the largest element, or d when xs is
    empty.

    xs: the values.
    default: the value for an empty xs.
    returns: the largest, or default.
    """
    var best = default.clone()
    var seen = false
    for x in xs:
        if not seen or x > best:
            best = x.clone()
            seen = true
    return best

def __min_key[T: Clone, K: Ord + Clone](xs: Iterable[T], key: fn(T) -> K) -> T:
    """`min(xs, key = f)`: the element of smallest f(x), the first of
    equal ones; an empty xs panics.

    xs: the values.
    key: the function compared.
    returns: the element.
    """
    var best: list[T] = []
    var bk: list[K] = []
    for x in xs:
        var k = key(x)
        if best.len() == 0:
            best.append(x.clone())
            bk.append(k)
        elif k < bk[0]:
            best[0] = x.clone()
            bk[0] = k
    if best.len() == 0:
        panic("ValueError: min() of an empty sequence")
    return best[0].clone()

def __max_key[T: Clone, K: Ord + Clone](xs: Iterable[T], key: fn(T) -> K) -> T:
    """`max(xs, key = f)`: the element of largest f(x), the first of
    equal ones; an empty xs panics.

    xs: the values.
    key: the function compared.
    returns: the element.
    """
    var best: list[T] = []
    var bk: list[K] = []
    for x in xs:
        var k = key(x)
        if best.len() == 0:
            best.append(x.clone())
            bk.append(k)
        elif k > bk[0]:
            best[0] = x.clone()
            bk[0] = k
    if best.len() == 0:
        panic("ValueError: max() of an empty sequence")
    return best[0].clone()

def __sum[T: Add + Clone](xs: Iterable[T], start: T) -> T:
    """`sum(xs)`, `sum(xs, start)`: start plus the elements, added left to
    right.

    xs: the values.
    start: the first term (T's zero by default).
    returns: the total.
    """
    var t = start.clone()
    for x in xs:
        t = t + x
    return t

def __sum_float(xs: Iterable[float], start: float) -> float:
    """`sum(xs)` of floats, as Python (3.12 on) adds them: Neumaier's
    compensated sum, the rounding error of each addition kept in a second
    term added at the end (`sum([0.1] * 10)` is 1.0). The lowering calls
    it for a `sum` whose type is `float`.

    xs: the values.
    start: the first term.
    returns: the total, Python's to the last digit.
    """
    var s = start
    var c = 0.0
    for x in xs:
        var t = s + x
        if abs(s) >= abs(x):
            c += (s - t) + x
        else:
            c += (x - t) + s
        s = t
    # an infinite or overflowed sum keeps its value (no NaN from inf - inf)
    if c != 0.0 and c - c == 0.0:
        s += c
    return s

def __any(xs: Iterable[bool]) -> bool:
    """`any(xs)`: is one element true? Stops at the first.

    xs: the truth values.
    returns: whether one is true (false when xs is empty).
    """
    for x in xs:
        if x:
            return true
    return false

def __all(xs: Iterable[bool]) -> bool:
    """`all(xs)`: are all elements true? Stops at the first false.

    xs: the truth values.
    returns: whether all are true (true when xs is empty).
    """
    for x in xs:
        if not x:
            return false
    return true

def __sorted[T: Ord + Clone](xs: Iterable[T], reverse: bool) -> list[T]:
    """`sorted(xs)`, `sorted(xs, reverse = r)`: a new sorted list of the
    elements, stable.

    xs: the values.
    reverse: descending instead of ascending.
    returns: the list.
    """
    var out = list(xs)
    if reverse:
        # descending, stable (the library's own method: the compiled modes
        # sort the values themselves)
        out.__sort_desc()
    else:
        out.sort()
    return out

def __sorted_key[T: Clone, K: Ord](xs: Iterable[T], key: fn(T) -> K, reverse: bool) -> list[T]:
    """`sorted(xs, key = f)`: a new list of the elements ordered by f(x),
    stable; f is called once per element.

    xs: the values.
    key: the function compared.
    reverse: descending instead of ascending.
    returns: the list.
    """
    var items = list(xs)
    var ks: list[K] = []
    for x in items:
        ks.append(key(x))
    # the positions in order, stable in either direction
    var perm = ks.__order(reverse)
    # the elements moved to their places (items is this call's own copy)
    items.__permute(perm)
    return items

def __round(x: float) -> int:
    """`round(x)`: the nearest integer, a tie to the even one (Python's).

    x: the value (finite).
    returns: it rounded.
    """
    var f = floor(x)
    var d = x - f
    if d > 0.5 or (d == 0.5 and int(f) % 2 != 0):
        f += 1.0
    return int(f)

def __round_half_even(p: float, r: int) -> float:
    """The integer nearest p + t, where t is a tiny exact term known by
    its relation to half a unit: a tie to the even integer.

    p: the scaled value, rounded to a float.
    r: where the exact value p + t lies: -2 below by exactly a half (p's
        units), -1 a little below, 0 at p, 1 a little above, 2 above by
        exactly a half.
    returns: the integer, as a float.
    """
    var f = floor(p)
    var d = p - f
    if d == 0.0 and (r == 2 or r == -2):
        # p is an integer and p + t a tie between it and its neighbour
        var g = f + 1.0 if r == 2 else f - 1.0
        if f - 2.0 * floor(f / 2.0) == 0.0:
            return f
        return g
    if d > 0.5:
        return f + 1.0
    if d < 0.5:
        return f
    if r > 0:
        return f + 1.0
    if r < 0:
        return f
    if f - 2.0 * floor(f / 2.0) != 0.0:
        return f + 1.0
    return f

def __round_to(x: float, n: int) -> float:
    """`round(x, n)`: x rounded to n decimals (n < 0: to tens, hundreds,
    ...), as Python: the double nearest the decimal that rounding the
    exact value of x gives, a tie to the even digit.

    x: the value.
    n: the decimals.
    returns: it rounded.
    """
    if isnan(x) or isinf(x) or x == 0.0 or n > 22:
        return x
    if n < -22:
        return 0.0 * x
    var s = 1.0
    for i in range(n if n >= 0 else -n):
        s *= 10.0
    # p: the scaled value, rounded; e: the rounding's exact error (fma),
    # in p's units for n >= 0, times s for n < 0
    var p = x * s
    var e = 0.0
    var half = 0.5
    if n >= 0:
        e = fma(x, s, -p)
    else:
        p = x / s
        e = fma(-p, s, x)
        half = 0.5 * s
    # from 2^53 on, the rounding moves x by less than half its spacing
    if fabs(p) >= 9007199254740992.0:
        return x
    var r = 0
    if e == half:
        r = 2
    elif e == -half:
        r = -2
    elif e > 0.0:
        r = 1
    elif e < 0.0:
        r = -1
    var q = __round_half_even(p, r)
    if n >= 0:
        return q / s
    return q * s

def __enumerate[T: Clone](xs: Iterable[T], start: int) -> list[(int, T)]:
    """`enumerate(xs)` outside a `for`: the (index, element) pairs.

    xs: the values.
    start: the first index.
    returns: the pairs.
    """
    var out: list[(int, T)] = []
    var i = start
    for x in xs:
        out.append((i, x.clone()))
        i += 1
    return out

def __zip[A: Clone, B: Clone](xs: Iterable[A], ys: Iterable[B]) -> list[(A, B)]:
    """`zip(xs, ys)`: the pairs of elements at the same position, as many
    as the shorter has.

    xs: the first values.
    ys: the second.
    returns: the pairs.
    """
    var a = list(xs)
    var b = list(ys)
    var out: list[(A, B)] = []
    for i in range(a.len() if a.len() < b.len() else b.len()):
        out.append((a[i].clone(), b[i].clone()))
    return out

def __zip3[A: Clone, B: Clone, C: Clone](
    xs: Iterable[A],
    ys: Iterable[B],
    zs: Iterable[C],
) -> list[(A, B, C)]:
    """`zip(xs, ys, zs)`: the triples of elements at the same position, as
    many as the shortest has.

    xs: the first values.
    ys: the second.
    zs: the third.
    returns: the triples.
    """
    var a = list(xs)
    var b = list(ys)
    var c = list(zs)
    var n = a.len()
    if b.len() < n:
        n = b.len()
    if c.len() < n:
        n = c.len()
    var out: list[(A, B, C)] = []
    for i in range(n):
        out.append((a[i].clone(), b[i].clone(), c[i].clone()))
    return out
