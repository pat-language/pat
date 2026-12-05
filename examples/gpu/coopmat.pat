"""GPU matrix multiply through a cooperative matrix (Phase 10, level 1
kernel with tensor cores): a 16x16 f16 matmul as one coopmat
multiply-add per workgroup. Not in the sweep (examples/*.pat): the
interpreter does not support std.gpu and the CI machine may have no
GPU — and cooperative matrices need an adapter with
VK_KHR_cooperative_matrix (full non-MIG NVIDIA T4/A10/A100/L4/L40S/H100
report f16 shapes 16x16x16, 16x8x16, 16x8x8; Apple GPUs 8x8 only,
through Metal; an adapter without the shape gets a catchable GpuError).

The host side carries the f16 data as uint16 bit patterns
(ptr[float16] is not supported in the compiled modes yet): the WGSL
bindings declare array<f16>, the buffers are GpuBuffer[uint16] of the
same byte size. f16 1.0 = 0x3C00, 2.0 = 0x4000; each c[i] is 16*2 = 32.0
= 0x5000.

    patc examples/gpu/coopmat.pat -o coopmat --release && ./coopmat
"""

from std.gpu import gpu, gpu_buffer, kernel, dispatch, GpuError

# naga/wgpu WGSL spelling: `enable wgpu_cooperative_matrix;` then
# coop_mat16x16<f16, A|B|C>, coopLoad / coopStore / coopMultiplyAdd.
WGSL = "\nenable f16;\nenable wgpu_cooperative_matrix;\n@group(0) @binding(0) var<storage, read> a: array<f16>;\n@group(0) @binding(1) var<storage, read> b: array<f16>;\n@group(0) @binding(2) var<storage, read_write> c: array<f16>;\n@compute @workgroup_size(16, 16)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {\n    var ma = coopLoad<coop_mat16x16<f16, A>>(&a[0], 16u);\n    var mb = coopLoad<coop_mat16x16<f16, B>>(&b[0], 16u);\n    var acc = coopLoad<coop_mat16x16<f16, C>>(&c[0], 16u);\n    acc = coopMultiplyAdd(ma, mb, acc);\n    coopStore(acc, &c[0], 16u);\n}\n"

F16_1 = 0x3C00
F16_2 = 0x4000

def main() throws GpuError:
    """Multiply two 16x16 f16 matrices on the GPU's tensor cores.

    throws GpuError: no device, or no cooperative-matrix support.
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
        var k = kernel(dev, WGSL, "main")
        var bufs = [ba, bb, bc]
        dispatch(k, bufs, 1, 1, 1)
        var c = bufs[2].read()
        # each c[i] is the f16 bits of 16 * 2.0 = 32.0 = 0x5000 = 20480
        print(c[0], c[255])
    except GpuError as e:
        print("GpuError:", e.message())
