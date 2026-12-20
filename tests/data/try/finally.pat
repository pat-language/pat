"""A finally that raises or returns replaces the body's raise, as
Python's."""


def f(k: int) -> int throws ValueError:
    """Raise in the body, then end the finally in one of three ways.

    k: 0 ends the finally normally, 1 raises there, 2 returns there.
    returns: 5 from the finally.
    throws ValueError: the body's or the finally's.
    """
    try:
        raise ValueError("body")
    finally:
        if k == 1:
            raise ValueError("finally")
        if k == 2:
            return 5
    return 0

def main():
    """Print each outcome."""
    for k in range(3):
        try:
            print(f(k))
        except ValueError as e:
            print("caught", e.message())
