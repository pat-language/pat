"""GPU vector add with a kernel written in pat (Phase 10, level 2):
`@kernel def add` is checked like any function, lowered to WGSL
(`add__wgsl()` returns the source), compiled by wgpu and dispatched.
Not in the sweep (examples/*.pat): the interpreter does not support
std.gpu and the CI machine may have no GPU.

    patc examples/gpu/vec_add_kernel.pat -o vec_add_kernel --release && ./vec_add_kernel
"""

from std.gpu import gpu, gpu_buffer, kernel, dispatch, GpuError

@kernel
def add(a: GpuBuffer[float32], b: GpuBuffer[float32], c: var GpuBuffer[float32], id: simd[int, 4]):
    """c[i] = a[i] + b[i] for this invocation's i.

    a: the first buffer.
    b: the second.
    c: the output.
    id: the global invocation id (lane 0 is the element index).
    """
    var i = id[0]
    if i < len(c):
        c[i] = a[i] + b[i]

def main() throws GpuError:
    """Add two vectors on the GPU with a pat kernel.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    print(dev.info())
    var n = 256
    var a: list[float32] = []
    var b: list[float32] = []
    for i in range(n):
        a.append(float32(i * 1.5))
        b.append(float32(i * 0.5))
    var ba: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bb: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bc: GpuBuffer[float32] = gpu_buffer(dev, n)
    ba.write(a)
    bb.write(b)
    var k = kernel(dev, add__wgsl(), "add")
    var bufs = [ba, bb, bc]
    dispatch(k, bufs, (n + 63) / 64, 1, 1)
    var c = bufs[2].read()
    print(c[0], c[1], c[255])
    var sum = 0.0
    for x in c:
        sum = sum + float(x)
    print(sum)
