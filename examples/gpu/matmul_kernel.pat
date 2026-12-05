"""GPU 16x16 f16 matrix multiply with a pat kernel on tensor cores
(Phase 10, level 3): a `@kernel def` using `CoopMat` — loaded from
GpuBuffers with `coop_load`, multiplied with `coop_mul_add`, stored
with `coop_store`. Not in the sweep (examples/*.pat): the interpreter
does not support std.gpu and the CI machine may have no GPU — and
cooperative matrices need an adapter with VK_KHR_cooperative_matrix
(full non-MIG NVIDIA, Apple M3+/RDNA3+; a miss is a catchable
GpuError at kernel compile).

The host side carries the f16 data as uint16 bit patterns
(ptr[float16] is not supported in the compiled modes yet); the kernel
binds the same bytes as array<f16> (GpuBuffer[float16] parameter).
f16 1.0 = 0x3C00, 2.0 = 0x4000; each c[i] is 16*2 = 32.0 = 0x5000.

    patc examples/gpu/matmul_kernel.pat -o matmul_kernel --release && ./matmul_kernel
"""

from std.gpu import gpu, gpu_buffer, kernel, dispatch, GpuError

@kernel
def matmul(
    a: GpuBuffer[float16],
    b: GpuBuffer[float16],
    c: var GpuBuffer[float16],
    id: simd[int, 4],
):
    """c = a * b as one 16x16 f16 cooperative matrix per workgroup.

    a: the left matrix.
    b: the right matrix.
    c: the output.
    id: the global invocation id.
    """
    var ma: CoopMat[16, 16, float16, A] = coop_load(a, 0, 16)
    var mb: CoopMat[16, 16, float16, B] = coop_load(b, 0, 16)
    var acc: CoopMat[16, 16, float16, C] = coop_mat()
    acc = coop_mul_add(ma, mb, acc)
    coop_store(c, 0, 16, acc)

F16_1 = 0x3C00
F16_2 = 0x4000

def main() throws GpuError:
    """Multiply two 16x16 f16 matrices on the GPU with a pat kernel.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    print(dev.info())
    var n = 256
    var a: list[uint16] = []
    var b: list[uint16] = []
    for i in range(n):
        a.append(uint16(F16_1))
        b.append(uint16(F16_2))
    var ba: GpuBuffer[uint16] = gpu_buffer(dev, n)
    var bb: GpuBuffer[uint16] = gpu_buffer(dev, n)
    var bc: GpuBuffer[uint16] = gpu_buffer(dev, n)
    ba.write(a)
    bb.write(b)
    try:
        var k = kernel(dev, matmul__wgsl(), "matmul")
        var bufs = [ba, bb, bc]
        dispatch(k, bufs, 1, 1, 1)
        var c = bufs[2].read()
        # f16 bits of 16 * 2.0 = 32.0 = 0x5000 = 20480
        print(c[0], c[255])
    except GpuError as e:
        print("GpuError:", e.message())
