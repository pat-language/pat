"""A kernel named like a std function."""

from std.gpu import GpuBuffer, kernel
from kernels import inv__wgsl, inv__params

@kernel
def matmul(a: GpuBuffer[float32], out: var GpuBuffer[float32], n: int, id: simd[int, 4]):
    """Copy a to out below n, as a kernel named like std.array's matmul.

    a: the input.
    out: the output.
    n: the elements copied.
    id: the invocation.
    """
    if id[0] < n:
        out[id[0]] = a[id[0]]

def main():
    """Print the kernels' WGSL entry points and their parameter words."""
    var src = matmul__wgsl()
    print(src.contains("fn matmul("), len(src) > 10)
    var other = inv__wgsl()
    print(other.contains("fn inv("), len(other) > 10)
    print(matmul__params(-1), inv__params(float32(2.0)))
