"""Loops over lists of ints and floats indexed at positions the loop
variable does not give (read from another list, computed): the compiled
modes test each list's storage once before the loop and each index
against the length read there, an index from the end or past it going
the general way. Each prints what the interpreter prints."""

def gather(v: list[float], i: int, offs: list[int], c: list[float]) -> float:
    """One sample's sum over columns stored end to end.

    v: the columns.
    i: the sample.
    offs: the columns' starts.
    c: the coefficients.
    returns: the sum.
    """
    var s = 0.0
    for f in range(len(offs)):
        s = s + v[offs[f] + i] * c[f]
    return s

def picked(xs: list[int], idx: list[int]) -> int:
    """The elements at indices, some from the end.

    xs: the values.
    idx: the indices.
    returns: their sum.
    """
    var s = 0
    for k in range(len(idx)):
        s += xs[idx[k]]
    return s

def scatter(xs: list[float], perm: list[int], out: var list[float]):
    """out[perm[k]] = 2 xs[k] (a store at a read index).

    xs: the values.
    perm: where each goes (some from the end).
    out: the list written.
    """
    for k in range(len(xs)):
        out[perm[k]] = 2.0 * xs[k]

def histogram(vals: list[int], counts: var list[int]):
    """counts[v - 3] += 1 for each v (an augmented store; v below 3
    counts from the end).

    vals: the values.
    counts: the counts.
    """
    for k in range(len(vals)):
        counts[vals[k] - 3] += 1

def strides(xs: list[int], n: int) -> int:
    """xs[(7 k) % n]: an index computed, the only access.

    xs: the values.
    n: how many.
    returns: the weighted sum.
    """
    var s = 0
    for k in range(n):
        s += k * xs[(7 * k) % n]
    return s

def main():
    """Run each loop, the last reading past the end."""
    var n = 5
    var v: list[float] = []
    for k in range(40 * n):
        v.append(float(k % 7) + 0.5)
    var offs: list[int] = []
    var c: list[float] = []
    for f in range(12):
        offs.append(((f * 37) % 40) * n)
        c.append(float(f) / 4.0)
    var total = 0.0
    for i in range(n):
        total = total + gather(v, i, offs, c)
    print(total)
    var xs = [3, 1, 4, 1, 5, 9, 2, 6]
    print(picked(xs, [0, -1, 2, -8, 7, 3]))
    var out = [0.0, 0.0, 0.0, 0.0, 0.0]
    scatter([1.5, 2.5, 3.5, 4.5, 5.5], [4, -2, 0, 1, -3], out)
    print(out)
    var counts = [0, 0, 0, 0, 0, 0]
    histogram([3, 4, 5, 8, 2, 1, 8, 3, 0], counts)
    print(counts)
    print(strides(xs, 8))
    print(picked(xs, [1, 2, 8]))
