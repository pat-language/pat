"""Elided lifetimes: `-> ref T` returns borrow from the parameters (every one but `own`)."""

class Cart:
    """A shopping cart: an ordered list of item names.

    items: the lines of the cart, in insertion order.
    """
    items: list[str]

    def top(self) -> ref str:
        """Rule 2: a method's ref result borrows from self.

        returns: a borrow of the first item.
        """
        return self.items[0]

    @trait(Index)
    operator [](self, i: int) -> ref str:
        """Borrowed element access (no copy).

        i: the item's position, from 0.
        returns: a borrow of the item at i.
        """
        return self.items[i]

def first(xs: list[str]) -> ref str:
    """Rule 1: one ref parameter — the result borrows from it.

    xs: a non-empty list.
    returns: a borrow of its first element.
    """
    return xs[0]

def longer(a: str, b: str) -> ref str:
    """Rule 3: several parameters — the result borrows from all of them.

    a: one candidate.
    b: the other candidate; on a tie, b wins.
    returns: a borrow of the longer string.
    """
    if len(a) > len(b):
        return a
    return b

def pick(c: Cart, i: int) -> ref str:
    """A ref result built from another ref call.

    c: the cart to read from.
    i: the item's position, from 0.
    returns: a borrow of the item at i.
    """
    return c[i]

def main():
    """Borrowed results, used while their owners live."""
    var xs = ["apple", "fig"]
    var f = first(xs)
    print(f, len(f))
    var c = Cart(["x", "y"])
    var t = c.top()
    print(t, c[1], pick(c, 1))
    var a = "banana"
    var b = "kiwi"
    var l = longer(a, b)
    print(l)
    print(longer("ab", "abc"))
    xs.append("pear")
    print(xs)
