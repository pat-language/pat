"""A third, with names of its own."""

import other

var g = "third"
LIMIT = 6

def set_all() -> str:
    """Assign its own, and the other's through the module.

    returns: its own.
    """
    g = "changed"
    other.g = 70
    names = [1.5]
    return f"{g} {names} {LIMIT}"
