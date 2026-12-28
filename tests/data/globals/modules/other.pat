"""A module."""

var g = 1
LIMIT = 5
var names = ["o"]

def bump() -> int:
    """Its own `g`.

    returns: it.
    """
    g += 1
    mine = 50
    var total = mine
    return g + total

def reset():
    """Assign its own."""
    g = 0
    names = []
