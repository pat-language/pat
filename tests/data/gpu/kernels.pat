"""A module whose kernel is named like a std function."""

from std.gpu import GpuBuffer, kernel

@kernel
def inv(a: var GpuBuffer[float32], s: float32, id: simd[int, 4]):
    """Negate a and scale it, as a kernel named like std.array's inv.

    a: the buffer.
    s: the scale.
    id: the invocation.
    """
    a[id[0]] = -a[id[0]] * s
