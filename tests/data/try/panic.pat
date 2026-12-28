"""A panic runs the drops of the values in use and no `finally`: raised in
the body, a handler, the else, a task or a generator."""

from std.args import argv

class Item:
    """A value that says when it is dropped.

    key: its name.
    """
    key: str

    def drop(own self):
        """Say so."""
        print("drop", self.key)

def none_of(n: int) -> int:
    """A panic for every n here.

    n: an index.
    returns: never.
    """
    var xs: list[int] = []
    return xs[n]

def ends(where: int) -> int throws ValueError:
    """Panic in one part of a try.

    where: 0 nowhere, 1 the body, 2 the handler, 3 the else.
    returns: 0.
    throws ValueError: never.
    """
    held = Item(f"held {where}")
    try:
        with inner = Item("inner"):
            try:
                if where == 1:
                    none_of(3)
                if where == 2:
                    raise ValueError("to the handler")
            except ValueError as e:
                panic(e.message())
            else:
                if where == 3:
                    none_of(4)
            finally:
                print("the inner finally")
    finally:
        print("the outer finally")
    return 0

def items(n: int) -> Iterator[int]:
    """Two items, then a panic.

    n: the panic's index.
    returns: the items.
    """
    try:
        yield 1
        yield 2
        yield none_of(n)
    finally:
        print("the generator's finally")

def drained() -> int:
    """Take every item.

    returns: never.
    """
    var total = 0
    for x in items(5):
        total += x
    return total

def main() throws ValueError:
    """The part of the first argument: 4 is a generator, 5 a task.

    throws ValueError: never.
    """
    var part = int(argv()[0])
    try:
        if part < 4:
            print(ends(part))
        if part == 4:
            print(drained())
        var t = spawn ends(1 if part == 5 else 0)
        print(t.join())
    finally:
        print("main's finally")
