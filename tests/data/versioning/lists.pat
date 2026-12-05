"""Loops over lists of ints and floats that the compiled modes version
(the accesses unchecked behind one test before the loop), and loops
they leave as written: each prints what the interpreter prints."""

def dot(xs: list[float], ys: list[float]) -> float:
    """Dot product (reads of two lists).

    xs: a vector.
    ys: another.
    returns: the product.
    """
    var s = 0.0
    for i in range(len(xs)):
        s += xs[i] * ys[i]
    return s

def saxpy(a: float, xs: list[float], ys: var list[float]):
    """ys += a xs (a store).

    a: the factor.
    xs: the vector added.
    ys: the vector added to.
    """
    for i in range(len(xs)):
        ys[i] = ys[i] + a * xs[i]

def scale(xs: var list[int], k: int):
    """xs[i] *= k (an augmented store).

    xs: the values.
    k: the factor.
    """
    for i in range(len(xs)):
        xs[i] *= k

def strided(xs: list[int], n: int) -> int:
    """Pairs at 2 i and 2 i + 1 (scaled and offset indices).

    xs: the values.
    n: the pair count.
    returns: the sum of the differences.
    """
    var s = 0
    for i in range(n):
        s += xs[2 * i + 1] - xs[2 * i]
    return s

def wrapped(xs: list[int]) -> int:
    """xs[i - 1] from i = 0: the first index counts from the end (the
    loop as written).

    xs: the values.
    returns: the sum of the neighbours' products.
    """
    var s = 0
    for i in range(len(xs)):
        s += xs[i - 1] * xs[i]
    return s

def grown(xs: var list[int]) -> int:
    """A list appended to in the loop (not versioned).

    xs: the values.
    returns: the sum of what was read.
    """
    var s = 0
    for i in range(3):
        xs.append(i)
        s += xs[i]
    return s

def past_end(xs: list[int]) -> int:
    """Reads one past the end: the loop as written panics where it
    reaches it.

    xs: the values.
    returns: never.
    """
    var s = 0
    for i in range(len(xs) + 1):
        s += xs[i]
    return s

def main():
    """Run each loop."""
    var xs: list[float] = []
    var ys: list[float] = []
    var zs: list[int] = []
    for i in range(1000):
        xs.append(float(i % 7) / 4.0)
        ys.append(float(i % 5))
        zs.append(i % 11 - 5)
    print(dot(xs, ys))
    saxpy(0.5, xs, ys)
    print(ys[0], ys[999], dot(ys, ys))
    scale(zs, 3)
    print(zs[0], zs[10], zs[999])
    print(strided(zs, 500))
    print(wrapped(zs))
    var small = [4, 5]
    print(grown(small), small)
    print(past_end([1, 2, 3]))
