"""A literal constant read by a function before its binding's statement
ran (a call in an earlier top-level statement): the NameError, as for
any binding (spec/modules.md, Namespaces)."""

def limit() -> int:
    """The limit, doubled.

    returns: it.
    """
    return LIMIT * 2

N = limit()
LIMIT = 21

def main():
    """Print what was read."""
    print(N, LIMIT)
