"""A C function declared `-> Never` that does return."""

extern "C":
    fn abs(x: int32) -> Never

def pick(n: int) -> int:
    """n, or a call that should not come back.

    n: a number
    returns: n
    """
    unsafe:
        return n if n > 0 else abs(int32(1))

def main():
    """Two calls."""
    print(pick(2))
    print(pick(0))
