"""A function that raises, where the error is carried or caught."""

def half(n: int) -> int throws ValueError:
    """Half of an even number.

    n: the number.
    returns: its half.
    throws ValueError: it is odd.
    """
    if n % 2 == 1:
        raise ValueError(f"{n} is odd")
    return n // 2

class Pair:
    """Two numbers.

    a: the first.
    b: the second.
    """
    a: int
    b: int

    def each(self, f: fn(int) throws ValueError -> int) -> int throws ValueError:
        """The sum of what a function gives of each.

        f: the function.
        returns: the sum.
        throws ValueError: the function's.
        """
        g = f
        return f(self.a) + g(self.b)

def main():
    """Say what came of each."""
    xs = [2, 3, 4]
    print(xs.map(lambda x: try half(x) except 0))
    print(sorted(xs, key = lambda x: try half(x) except 9))
    print(xs.filter(lambda x: (try half(x) except 0) > 0))
    try:
        print([half(x) for x in xs])
    except ValueError as e:
        print("comprehension", e)
    try:
        print(par_map(xs, lambda x: half(x)))
    except ValueError as e:
        print("par_map", e)
    try:
        print(Pair(2, 4).each(half))
        print(Pair(2, 5).each(lambda x: half(x)))
    except ValueError as e:
        print("method", e)
    try:
        g = lambda x: half(x)
        print(g(8))
        print(g(7))
    except ValueError as e:
        print("name", e)
