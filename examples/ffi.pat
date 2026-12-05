"""FFI: calling C from pat, and exporting pat to C."""

extern "C":
    fn strlen(s: str) -> int
    fn labs(x: int) -> int
    fn sqrt(x: float) -> float
    fn malloc(size: int) -> own ptr[char]
    fn free(p: own ptr[char])

export def pat_answer() -> int:
    """A pat function callable from C.

    returns: 42, for a C caller.
    """
    return 42

export def pat_scale(x: float, k: int) -> float:
    """A pat function with arguments, callable from C.

    x: the value to scale.
    k: the factor.
    returns: x times k.
    """
    return x * float(k)

def main():
    """Call C from pat (unsafe boundary): libc and libm, raw pointers."""
    unsafe:
        var n = strlen("hello")
        print(n, labs(-7), sqrt(2.25))
        var p = malloc(16)
        print(p.is_null(), null().is_null(), p == p)
        free(p)
        var q = malloc(8)
        print(q.is_null())
    print(pat_answer(), pat_scale(1.5, 4))
