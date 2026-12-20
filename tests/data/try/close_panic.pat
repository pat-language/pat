"""A generator let go at a yield is closed: a panic of its finally ends
the program as any panic."""


def gen() -> Iterator[int]:
    """Two values, and a finally that panics.

    returns: the values.
    """
    try:
        yield 1
        yield 2
    finally:
        panic("closing failed")

def main():
    """Take one value, let the generator go."""
    if true:
        var g = gen()
        print(g.next())
    print("after")
