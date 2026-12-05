"""Tuples and by-value classes holding references (lists, class
instances): built from fresh values and from borrowed ones, read back,
copied, dropped."""

@clone
class T:
    """A tensor.

    data: values.
    shape: extents.
    """
    data: list[float]
    shape: list[int]

def two(n: int) -> (T, T):
    """Two.

    n: size.
    returns: a pair.
    """
    var s = [n]
    var a = T([1.0], s.clone())
    return (a.clone(), T([2.0, 3.0], s))

def main():
    """Run."""
    var total = 0
    for i in range(1000):
        var p = two(i)
        var q = p[1]
        var c = T(q.data.clone(), [i])
        total += c.shape[0] + p[0].shape[0] + q.data.len()
    print(total)
