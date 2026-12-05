"""An owned value goes where its owner lets go, on a call's every path:
an `own` parameter is the callee's and is dropped when the callee's body
ends unless it is handed on, and the arguments evaluated
before one that raises are dropped during the unwinding.
The four modes print the same text, the expected one."""

class Item:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("drop", self.key)

class Box:
    """A pair.

    a: the item.
    b: the int.
    """
    a: Item
    b: int

    def __init__(own self, a: own Item, b: int):
        """Build.

        a: the item.
        b: the int.
        """
        self.a = a
        self.b = b

def take(xs: own list[Item]):
    """Take a list and let it go at the end of the body.

    xs: the list.
    """
    print("  in take", len(xs))

def pass_on(xs: own list[Item]):
    """Hand the list on; it goes with the callee, not here.

    xs: the list.
    """
    take(xs)
    print("  pass_on: after take")

def fails(n: int) -> int throws ValueError:
    """Raise.

    n: a value.
    returns: never.
    throws ValueError: always.
    """
    raise ValueError("boom")

def caught() -> int:
    """A named item, then an argument that raises: caught here.

    returns: the count caught.
    """
    y = Item(1)
    try:
        var b = Box(y, fails(1))
    except ValueError:
        print("caught: named")
    print("caught: end")
    return 0

def propagated() throws ValueError:
    """A named item, then an argument that raises: the error goes on.

    throws ValueError: from fails.
    """
    y = Item(2)
    var b = Box(y, fails(1))
    print("never")

def temporary() throws ValueError:
    """A fresh temporary before the raising argument.

    throws ValueError: from fails.
    """
    var n = take2(Item(3), fails(1))
    print("never")

def take2(a: own Item, b: int) -> int:
    """Take an item.

    a: the item.
    b: an int.
    returns: b.
    """
    print("  took", a.key, b)
    return b

def main():
    """Run."""
    var ys = [Item(4)]
    pass_on(ys)
    print("after pass_on")
    caught()
    try:
        propagated()
    except ValueError:
        print("main: caught propagated")
    try:
        temporary()
    except ValueError:
        print("main: caught temporary")
    print("end")
