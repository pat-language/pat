"""Ranges whose count is near or beyond an int's range: iterated one
value at a time, indexed against their exact count, and `len()` an
overflow when the count does not fit an int."""

def main():
    """Print a huge range's values and length."""
    var lo = -9223372036854775807 - 1
    var r = range(lo, 9223372036854775807)
    print(r[-1], r[0], r[9223372036854775806], bool(r))
    var n = 0
    for x in range(0, 1000000000000000000):
        n += 1
        if n == 3:
            break
    print(n)
    for x in range(lo, 9223372036854775807, 4611686018427387904):
        print(x)
    for x in range(9223372036854775807, lo, -4611686018427387904):
        print(x)
    var big = range(0, 9223372036854775807, 3074457345618258602)
    for x in big:
        print(x)
    var m = 0
    for x in r:
        m += 1
        if m > 2:
            break
    print(m, len(range(5, -5, -3)), len(range(lo, 9223372036854775807, 3)))
    print(r == range(lo, 9223372036854775806))
    var edge = 0
    for i in range(9223372036854775804, 9223372036854775807):
        edge += 1
    for i in range(-9223372036854775805, lo, -1):
        edge += 1
    print(edge)
    print(len(r))
