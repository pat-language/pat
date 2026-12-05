"""GPU batches (std.gpu): one saxpy kernel dispatched 1000 times into a
batch and submitted once, with a float32 vector and a u32 parameter
buffer (the length and the factor's bits) in one dispatch; the vectors
moved as ndarrays. Not in the sweep (examples/*.pat): see vec_add.pat.

    patc examples/gpu/batch.pat -o batch --release && ./batch
"""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer, GpuBatch, f32_bits

SAXPY = "@group(0) @binding(0) var<storage, read> x: array<f32>;\n@group(0) @binding(1) var<storage, read_write> y: array<f32>;\n@group(0) @binding(2) var<storage, read> p: array<u32>;\n@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {\n    let i = id.x;\n    if (i < p[0]) {\n        y[i] = y[i] + bitcast<f32>(p[1]) * x[i];\n    }\n}\n"

def main() throws GpuError:
    """Run 1000 saxpys in one batch.

    throws GpuError: GPU failure.
    """
    var dev = gpu()
    var n = 100000
    var x: GpuBuffer[float32] = gpu_buffer(dev, n)
    var y: GpuBuffer[float32] = gpu_buffer(dev, n)
    var xa: ndarray[float32, 1] = ndarray(n, float32(1.0))
    var ya: ndarray[float32, 1] = ndarray(n, float32(0.0))
    x.write_array(xa)
    y.write_array(ya)
    var k = kernel(dev, SAXPY, "main")
    var b = dev.batch()
    var t0 = perf_counter()
    var a: float32 = 0.5
    for rep in range(1000):
        b.run(k, [x.arg(), y.arg()], [uint32(n), f32_bits(float(a))], (n + 63) / 64, 1, 1)
    b.submit()
    var r = y.read_array()
    print("1000 saxpy dispatches in one batch:", r[0], r[n - 1])
    print("seconds:", perf_counter() - t0 < 30.0)
