"""A raise or a panic in a comparison chain's operand: one to the right of
a false comparison does not happen, one to its left does. The program
ends at a panic in an operand reached."""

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

def boom(n: int) -> int throws ValueError:
    """Raise on a negative number.

    n: the number.
    returns: n.
    throws ValueError: when n is negative.
    """
    print("  boom", n)
    if n < 0:
        raise ValueError("negative")
    return n

def dboom(n: int) -> D throws ValueError:
    """A D, or a raise on a negative number.

    n: the number.
    returns: D(n).
    throws ValueError: when n is negative.
    """
    print("  dboom", n)
    if n < 0:
        raise ValueError("negative")
    return D(n)

def chains(k: int) -> bool throws ValueError:
    """A chain whose operands may raise, the raise propagated.

    k: which chain.
    returns: its value.
    throws ValueError: from an operand reached.
    """
    if k == 0:
        return 1 < 0 < boom(-1)
    if k == 1:
        return 0 < 1 < 3 > boom(5) > boom(-1)
    if k == 2:
        return 0 < 1 < boom(-1)
    if k == 3:
        return boom(-1) < 0 < 1
    if k == 4:
        return D(2) < D(1) < dboom(-1)
    if k == 5:
        return D(1) < D(2) < dboom(-1)
    return D(1) < dboom(3) < dboom(-1) < D(9)

def main():
    """Each chain, then a panic in an operand reached."""
    for k in range(7):
        try:
            print(k, chains(k))
        except ValueError as e:
            print(k, "raised", e.message())
    var xs = [1, 2, 3]
    print("an index out of range to the right of a false comparison")
    print(len(xs) < 2 < xs[10], 5 < xs[0] < xs[7] < xs[9])
    print("a division by zero to the right of a false comparison")
    var zero = 0
    print(1 > 2 > 10 // zero)
    print("an index out of range reached")
    print(0 < len(xs) < xs[10])
