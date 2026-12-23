"""A receiver handed to an `own self` method: a temporary, a moved local, a
method's result; the method returns, raises, gives it back or panics, or
a later argument raises. Each is dropped once."""

class Item:
    """An item.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

    def eat(own self, i: int) -> int:
        """Return, the receiver owned.

        i: an index.
        returns: an element.
        """
        var xs = [self.n]
        return xs[i]

    def tried(own self, i: int) -> int throws ValueError:
        """Raise when i is 1.

        i: a number.
        returns: the number.
        throws ValueError: i is 1.
        """
        if i == 1:
            raise ValueError("one")
        return self.n + i

    def pass_on(own self) -> Item:
        """Give the receiver back.

        returns: the receiver.
        """
        return move self

class Plain:
    """No drop.

    s: a text.
    """
    s: str

    def take(own self) -> str:
        """The text.

        returns: the text.
        """
        return self.s + "!"

def make(n: int) -> Item:
    """A fresh one.

    n: its number.
    returns: the item.
    """
    return Item(n)

def bad(n: int) -> int throws ValueError:
    """Raise.

    n: a number.
    returns: never.
    throws ValueError: always.
    """
    raise ValueError(f"bad {n}")

def main():
    """Run."""
    print(Item(1).eat(0))
    print(make(2).eat(0))
    var it = Item(3)
    print((move it).eat(0))
    print(Item(4).pass_on().pass_on().eat(0))
    print(Plain("p" + str(5)).take())
    try:
        print(Item(6).tried(0))
        print(Item(7).tried(1))
    except ValueError as e:
        print(e)
    try:
        print(Item(8).eat(bad(8)))
    except ValueError as e:
        print(e)
    print(Item(9).eat(5))
