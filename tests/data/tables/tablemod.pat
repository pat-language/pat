"""A module's table, named like one of the program's."""

BITS = [16, 32, 64, 128]

def bit(i: int) -> int:
    """An element.

    i: the index.
    returns: the element.
    """
    return BITS[i]
