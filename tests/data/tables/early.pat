"""A table read before its binding's statement ran (a function an
earlier top-level statement calls): the NameError, as for a list."""

def count() -> int:
    """Read the table through a function defined after it.

    returns: what first returns.
    """
    return first()

N = count()
LATE = [1, 2, 3]

def first() -> int:
    """The table's length and an element.

    returns: their sum.
    """
    return len(LATE) + LATE[1]

def main():
    """Print what was read."""
    print(N, LATE[0])
