"""A tiled matrix product written in pat (Phase 10, level 2): a @kernel
with a 16 x 16 workgroup (`@kernel(WorkgroupSize[16, 16, 1])`), two tiles in
workgroup memory (`Workgroup[float32, 256]`), the local invocation id
(`local_id`) and `workgroup_barrier()`; the shapes come in a u32 buffer
beside the float32 ones, dispatched through a GpuBatch. Not in the sweep
(examples/*.pat): see vec_add.pat.

    patc examples/gpu/tiled_matmul.pat -o tiled_matmul --release && ./tiled_matmul
"""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer, Workgroup, WorkgroupSize, workgroup_barrier

@kernel(WorkgroupSize[16, 16, 1])
def tiled(
    a: GpuBuffer[float32],
    b: GpuBuffer[float32],
    c: var GpuBuffer[float32],
    p: GpuBuffer[uint32],
    ta: Workgroup[float32, 256],
    tb: Workgroup[float32, 256],
    id: simd[int, 4],
    local_id: simd[int, 4],
):
    """c (m x n) = a (m x k) b (k x n), 16 x 16 tiles through workgroup
    memory.

    a: the left matrix.
    b: the right matrix.
    c: the product.
    p: m, n, k.
    ta: a's tile.
    tb: b's tile.
    id: the global invocation id (column, row).
    local_id: the invocation's place in its workgroup.
    """
    var m = int(p[0])
    var n = int(p[1])
    var k = int(p[2])
    var row = id[1]
    var col = id[0]
    var lx = local_id[0]
    var ly = local_id[1]
    var s: float32 = 0.0
    var tiles = (k + 15) / 16
    for t in range(0, tiles):
        var ka = t * 16 + lx
        var av: float32 = 0.0
        if row < m and ka < k:
            av = a[row * k + ka]
        ta[ly * 16 + lx] = av
        var kb = t * 16 + ly
        var bv: float32 = 0.0
        if kb < k and col < n:
            bv = b[kb * n + col]
        tb[ly * 16 + lx] = bv
        workgroup_barrier()
        for q in range(0, 16):
            s = s + ta[ly * 16 + q] * tb[q * 16 + lx]
        workgroup_barrier()
    if row < m and col < n:
        c[row * n + col] = s

def main() throws GpuError:
    """Multiply a 100 x 70 by a 70 x 50 matrix on the GPU and check it
    against the CPU.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var m = 100
    var n = 50
    var k = 70
    var av: ndarray[float32, 1] = ndarray(m * k, float32(0.0))
    var bv: ndarray[float32, 1] = ndarray(k * n, float32(0.0))
    for i in range(m * k):
        av[i] = float32(float(i % 7) - 3.0)
    for i in range(k * n):
        bv[i] = float32(float(i % 5) * 0.5)
    var a: GpuBuffer[float32] = gpu_buffer(dev, m * k)
    var b: GpuBuffer[float32] = gpu_buffer(dev, k * n)
    var c: GpuBuffer[float32] = gpu_buffer(dev, m * n)
    var p: GpuBuffer[uint32] = gpu_buffer(dev, 3)
    a.write_array(av)
    b.write_array(bv)
    p.write([uint32(m), uint32(n), uint32(k)])
    var kern = kernel(dev, tiled__wgsl(), "tiled")
    var batch = dev.batch()
    batch.run(kern, [a.arg(), b.arg(), c.arg(), p.arg()], [], (n + 15) / 16, (m + 15) / 16, 1)
    batch.submit()
    var got = c.read_array()
    var want = matmul(av.reshape((m, k)), bv.reshape((k, n)))
    var worst = 0.0
    for i in range(m):
        for j in range(n):
            var d = fabs(float(got[i * n + j]) - float(want[i, j]))
            if d > worst:
                worst = d
    print("100 x 70 x 50 product, largest difference from the CPU's:", worst)
