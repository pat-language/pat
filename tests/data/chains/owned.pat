"""Owned operands in a comparison chain: each is released once, on the
path that ends the chain early as on the one that runs it whole."""

class D:
    """A value whose drop prints.

    n: the number.
    """
    n: int

    @trait(Ord)
    operator <(self: D, other: D) -> bool:
        """Less than.

        other: the other value.
        returns: whether self is below other.
        """
        return self.n < other.n

    @trait(Ord)
    operator >(self: D, other: D) -> bool:
        """Greater than.

        other: the other value.
        returns: whether self is above other.
        """
        return self.n > other.n

    @trait(Ord)
    operator <=(self: D, other: D) -> bool:
        """Less or equal.

        other: the other value.
        returns: whether self is not above other.
        """
        return self.n <= other.n

    @trait(Ord)
    operator >=(self: D, other: D) -> bool:
        """Greater or equal.

        other: the other value.
        returns: whether self is not below other.
        """
        return self.n >= other.n

    def drop(var self):
        """Print the number.

        self: the value.
        """
        print("  drop", self.n)

def d(n: int) -> D:
    """Make a D and say so.

    n: the number.
    returns: the D.
    """
    print("  make", n)
    return D(n)

def text(i: int) -> str:
    """A string made on each call.

    i: a number.
    returns: its text.
    """
    return "k" + str(i)

def items(n: int) -> list[int]:
    """A list made on each call.

    n: its length.
    returns: 0 to n - 1.
    """
    return [i for i in range(n)]

def main():
    """Chains of owned values, stopping at each position."""
    print("whole")
    print(d(1) < d(2) < d(3))
    print("stops at the first")
    print(d(2) < d(1) < d(3))
    print("stops at the second")
    print(d(1) < d(3) < d(2) < d(4))
    print("stops at the third")
    print(d(1) <= d(1) < d(2) > d(5) < d(9))
    print("a held value in the middle")
    var keep = D(7)
    print(d(1) < keep < d(3), d(1) < keep < d(8))
    print("a moved value not reached")
    var x = D(10)
    print(d(2) < d(1) < move x)
    print("a moved value reached")
    var y = D(11)
    print(d(2) < d(3) < move y)
    print("strings")
    var s = 0
    for i in range(300):
        if text(i) < text(i + 1) < text(i + 2) < "kz":
            s += 1
        if text(i + 1) < text(i) < text(i + 2):
            s += 10
        if "k" + str(i) == text(i) != text(i + 1) == text(i + 1):
            s += 100
    print(s)
    print("lists")
    var t = 0
    for i in range(300):
        if items(i % 4) == items(i % 4) != items(3) == items(3):
            t += 1
        if 2 in items(i % 5) not in [items(9)]:
            t += 10
    print(t)
    print("end")
