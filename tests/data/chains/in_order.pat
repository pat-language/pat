"""The order of the evaluations in `x in c`: the item first, then the
container, as Python's, for every container `in` searches; a call that
prints shows when each operand is evaluated."""

class Bag:
    """A container by its own `contains`.

    n: the one item it holds.
    """
    n: int

    def contains(self, x: int) -> bool:
        """Does the bag hold the item?

        x: the item.
        returns: whether it is the bag's.
        """
        print("  contains", x)
        return x == self.n

def item[T](tag: str, x: own T) -> T:
    """Print the tag and give the item.

    tag: what to print.
    x: the item.
    returns: x.
    """
    print("  item", tag)
    return x

def box[T](tag: str, x: own T) -> T:
    """Print the tag and give the container.

    tag: what to print.
    x: the container.
    returns: x.
    """
    print("  container", tag)
    return x

def count() -> Iterator[int]:
    """One, two.

    returns: the numbers.
    """
    yield 1
    yield 2

def main():
    """Searches whose operands print."""
    print(item("class", 2) in box("class", Bag(2)))
    print(item("class", 2) not in box("class", Bag(2)))
    print(item("list", 2) in box("list", [1, 2]))
    print(item("list", 5) not in box("list", [1, 2]))
    print(item("float list", 2) in box("float list", [1.0, 2.0]))
    print(item("set", 2) in box("set", {1, 2}))
    print(item("dict", 1) in box("dict", {1: 2}))
    print(item("str", "b") in box("str", "abc"))
    print(item("char", 'b') in box("char", "abc"))
    print(item("range", 2) in box("range", range(3)))
    print(item("generator", 2) in box("generator", count()))
    print(item("tuple", 2) in (box("first", 1), box("second", 2)))
    print(item("computed", 1) + 1 in box("computed", [2]))
    print("a chain")
    print(item("a", 1) in box("b", [1]) in box("c", [[1]]))
    print("a condition, a while condition, an and")
    if item("if", 1) in box("if", Bag(1)):
        print("  yes")
    var k = 0
    while item("while", k) in box("while", [0, 1]):
        k += 1
    print(k)
    var no = false
    print(no and item("and", 1) in box("and", [1]))
    print(not no and item("and", 1) in box("and", Bag(1)))
    print([i for i in range(3) if item("filter", i) in box("filter", [1])])
