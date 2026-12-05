"""Kernel functions examples/gpu/kernel_cases.pat imports: `blend`, and a
`kf_sign` of its own, named like the program's (each module's calls
reach its own)."""

@kernel
def kf_sign(x: float32) -> float32:
    """The sign of x as a float32 (the program's kf_sign takes an int).

    x: the value.
    returns: -1.0 or 1.0.
    """
    if x < 0.0:
        return -1.0
    return 1.0

@kernel
def blend(a: float32, b: float32, t: float32) -> float32:
    """a moved toward b by t, t's sign through this module's kf_sign.

    a: the start.
    b: the end.
    t: the fraction.
    returns: a + (b - a) * t * kf_sign(t).
    """
    return a + (b - a) * t * kf_sign(t)
