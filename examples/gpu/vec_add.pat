"""GPU vector add through std.gpu (Phase 10, level 1): two float32
vectors are written to GPU buffers, a WGSL kernel adds them, and the
result is read back. Not in the sweep (examples/*.pat): the interpreter
does not support std.gpu and the CI machine may have no GPU.

    patc examples/gpu/vec_add.pat -o vec_add --release && ./vec_add
"""

from std.gpu import gpu, gpu_buffer, kernel, dispatch, GpuError

WGSL = "\n@group(0) @binding(0) var<storage, read> a: array<f32>;\n@group(0) @binding(1) var<storage, read> b: array<f32>;\n@group(0) @binding(2) var<storage, read_write> c: array<f32>;\n@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {\n    let i = id.x;\n    if (i < arrayLength(&c)) {\n        c[i] = a[i] + b[i];\n    }\n}\n"

def main() throws GpuError:
    """Add two vectors on the GPU.

    throws GpuError: no device, a WGSL error, or a failed dispatch.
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
    var k = kernel(dev, WGSL, "main")
    var bufs = [ba, bb, bc]
    dispatch(k, bufs, (n + 63) / 64, 1, 1)
    var c = bufs[2].read()
    print(c[0], c[1], c[255])
    var sum = 0.0
    for x in c:
        sum = sum + float(x)
    print(sum)
    # the result read into memory the program owns (one copy), and a
    # buffer written from it
    unsafe:
        var p: ptr[float32] = alloc(n)
        bufs[2].read_into(p)
        bufs[0].write_from(p)
        var back = bufs[0].read()
        var same = 0
        for i in range(n):
            if back[i] == p[i] and p[i] == c[i]:
                same += 1
        print("read_into / write_from:", p[0], p[1], p[255], same, "of", n)
        p.free()
