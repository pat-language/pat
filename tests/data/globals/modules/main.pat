"""An importer whose names are its own."""

import other
import third

var mine = "entry"

def local() -> int:
    """Locals named as the module's.

    returns: a sum.
    """
    g = 7
    names = 3
    LIMIT = 8

    def inner() -> int:
        """A nested one.

        returns: a local.
        """
        g2 = g + 1
        return g2

    def add(n: int) -> int:
        """Add.

        n: a number.
        returns: a sum.
        """
        return n + g
    return g + names + LIMIT + inner() + add(1)

def main():
    """Run."""
    print(local(), other.g, other.names, other.LIMIT)
    print(other.bump(), mine)
    other.g = 7
    other.names.append("p")
    print(other.g, other.names)
    print(third.set_all(), other.g, third.g)
    other.reset()
    print(other.g, other.names, third.g, mine)
