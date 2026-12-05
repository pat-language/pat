# The GPU: `std.gpu`

## Why a GPU module

For heavy vector computation (matrices, images, signals), the GPU does in a few milliseconds what a CPU would take seconds to do. Pat accesses it through **`std.gpu`**, on top of the Rust crate `wgpu` — hence portable: Vulkan, Metal, DX12 (no CUDA). The C shim (`runtime/gpu-shim`) is the unsafe core; the pat shell (`runtime/std/gpu.pat`) is safe: ownership and the error channel are applied there. **Compiled modes only**: `patc` links the shim's static library (compiled on demand, cached in `target/`), `pat run` loads the shared library for the JIT; the interpreter (`--interp`) and the wasm target do not know `std.gpu`. The shim asks the adapter for the features it has — cooperative matrices, `float16`, subgroups, 64-bit integers — and a kernel that needs one on a card that lacks it is refused at compile time, with a `GpuError`.

## Kernels in pat: `@kernel`

A compute kernel is written **in pat**, with `@kernel def`. The verifier limits the function to `GpuBuffer[T]` parameters (T of fixed width, see below), `AtomicBuffer[T]`, `Workgroup[T, N]`, scalars and at most one invocation identifier `simd[int, 4]`, with a `none` result — no `throws`, no allocation, no closure, no `unsafe` — then translates it to **WGSL**, the shader language the card actually runs. A buffer declared without `var` is **read-only** in the kernel; declared `var` (`c: var GpuBuffer[float32]`), it is bound read-write (`read_write`) and the kernel can write to it. `name__wgsl()` returns this translated source, and `kernel(dev, name__wgsl(), "name")` compiles it:

```pat
"""std.gpu: a vector add with the kernel written in pat."""

from std.gpu import dispatch, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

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
    var s = 0.0
    for x in c:
        s = s + float(x)
    print(s)
```

```sh
$ pat run gpu_kernel_pat.pat
0.0 2.0 510.0
65280.0
```

On the host side: `gpu()` opens the adapter, `gpu_buffer(dev, n)` allocates a buffer (freed on drop), `write`/`read` transfer lists (`write_array`/`read_array` with an `ndarray`), `dispatch(k, bufs, x, y, z)` runs the kernel over x×y×z workgroups and waits. The list's buffers are bound as storages at bindings 0..n-1, all of the same type T; to mix types in one run, record a **batch**: `var b = dev.batch()`, `b.run(k, [bx.arg(), bc.arg()], params, wgx, wgy, wgz)`, then `b.submit()` (waits) or `b.commit()` (does not wait).

A kernel buffer's type is a fixed-width type — `int32`, `uint32`, `float32` (4 bytes), `float16` (2 bytes) or `uint64` (8 bytes) — not `int`, which the CPU holds in 8 bytes:

```pat
"""A kernel buffer's element is a fixed-width type, not int."""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def bad(a: GpuBuffer[int], o: GpuBuffer[int32], id: simd[int, 4]):
    """o[i] = a[i] — refused: GpuBuffer[int] in a kernel.

    a: the input.
    o: the output.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        o[i] = int32(a[i])

def main() throws GpuError:
    """Run.

    throws GpuError: no device.
    """
    var dev = gpu()
```

```sh
$ pat run gpu_bad_int.pat
gpu_bad_int.pat:5:1: error: @kernel `bad`: parameter `a`: a kernel reads GpuBuffer[int] as 32-bit words: the host holds 8-byte ints, use GpuBuffer[int32]
```

In a kernel, `int` is `i32` and `float` is `f32` (WGSL has no 64 bits, except `uint64` below); integer arithmetic **wraps** (the only place where it does not panic); an integer division by zero returns the dividend and a zero remainder (`42 / 0` is 42 and `42 % 0` is 0 in a kernel); `len(buf)` is WGSL's `arrayLength`. A `simd[int, 4]` parameter named `local_id` or `group_id` gives the place in the workgroup, any other name the global identifier. The workgroup's shared memory is declared by a `Workgroup[T, N]` parameter, with `workgroup_barrier()` to synchronize, and `@kernel(WorkgroupSize[X, Y, Z])` sets the workgroup size (64 x 1 x 1 by default). `buf[i] += x`, `range(n)`, `range(lo, hi, step)`, `//`, `%`, `**` and module constants work in a kernel; `std.math` functions (`sqrt`, `exp`, `tanh`, `fma`...) are callable there, on `float32` as on `float16`.

### Scalar parameters and `__params`

A kernel accepts **scalar parameters** in its signature — `n: int`, `step: float32`, `b: bool`, `uint32`, `uint64`... — next to the buffers. The host packs them with the generated `<name>__params(...)` (one 32-bit word per scalar, two for a `uint64`), passed to `b.run(...)` or as `dispatch`'s last argument — no more hand-built `list[uint32]` with `f32_bits`. A scalar is a local variable of the kernel, rebindable (`n: var int` makes it the kernel's own).

### Kernel functions

A `@kernel def` with a **result** is a kernel function: `@kernel def sigmoid(x: float32) -> float32`, callable from a kernel (from an entry point or another kernel function), with `return` on every path; it is not compiled for the CPU. `uint64` is a true 64-bit type in a kernel: buffer element, scalar, parameter or result of a kernel function. The following example gathers these conveniences — module constant, `buf[i] += x`, `range(lo, hi, step)`, kernel-function call, `uint64` buffer:

```pat
"""std.gpu: kernel functions, scalar parameters, uint64, conveniences."""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer

K = 3

@kernel
def square_plus(x: float32, k: int) -> float32:
    """x * x + k, as a kernel function (a result, called from kernels only).

    x: the value.
    k: the constant added.
    returns: x * x + k.
    """
    return x * x + float32(k)

@kernel
def demo(
    a: var GpuBuffer[int32],
    o: var GpuBuffer[float32],
    u: var GpuBuffer[uint64],
    id: simd[int, 4],
):
    """Augmented assignment, a kernel function, a uint64 word, a stepped range.

    a: the inputs (modified in place).
    o: square_plus of each a[i] + 1; the last word holds the range's sum.
    u: each a[i] + 1 at 64 bits, times 2^40.
    id: the global invocation id.
    """
    var i = id[0]
    if i < len(a):
        a[i] += 1
        o[i] = square_plus(float32(a[i]), K)
        u[i] = uint64(a[i]) * uint64(1099511627776)
    var s = 0
    for j in range(0, 10, 3):
        s += j
    if i == 0:
        o[len(o) - 1] = float32(s)

def main() throws GpuError:
    """Run the conveniences.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 4
    var a: list[int32] = [int32(1), int32(2), int32(3), int32(4)]
    var ba: GpuBuffer[int32] = gpu_buffer(dev, n)
    var bo: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bu: GpuBuffer[uint64] = gpu_buffer(dev, n)
    ba.write(a)
    var k = kernel(dev, demo__wgsl(), "demo")
    var b = dev.batch()
    b.run(k, [ba.arg(), bo.arg(), bu.arg()], [], 1, 1, 1)
    b.submit()
    var o = bo.read()
    var u = bu.read()
    print(o)
    print(u[0])
```

```sh
$ pat run gpu_kfns.pat
[7.0, 12.0, 19.0, 18.0]
2199023255552
```

(`a[i] += 1` then `square_plus` give 2²+3=7, 3²+3=12, 4²+3=19; the last word of `o` receives the sum of `range(0, 10, 3)`, that is 0+3+6+9=18; `u[0]` is 2 × 2^40 = 2199023255552 in `uint64`.)

## Atomics and subgroups in the pat kernel

An `cnt: AtomicBuffer[uint32]` (or `int32`) parameter declares a buffer of **atomic** words (WGSL `array<atomic<T>>`): on the host you pass a plain `GpuBuffer[uint32]` (same `.arg()`), and in the kernel only the methods write — `cnt.add(i, v)`, `sub`, `max`, `min`, `bit_and`, `bit_or`, `bit_xor`, `exchange`, `compare_exchange`, `load`, `store` (`cnt[i]` directly is a compile error). The counter of the old WGSL section becomes a pat kernel, with its limit passed as a scalar:

```pat
"""std.gpu: atomics in a pat kernel — count the values above a limit."""

from std.gpu import AtomicBuffer, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def count(x: GpuBuffer[float32], cnt: AtomicBuffer[uint32], limit: float32, id: simd[int, 4]):
    """Add one to the counter word for each value above the limit.

    x: the values.
    cnt: the counter (one atomic word).
    limit: the limit, a scalar parameter.
    id: the global invocation id.
    """
    var i = id[0]
    if i < len(x) and x[i] > limit:
        cnt.add(0, uint32(1))

def main() throws GpuError:
    """Count 0.0..255.0 above 10.0.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 256
    var xs: list[float32] = []
    for i in range(n):
        xs.append(float32(i))
    var bx: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bc: GpuBuffer[uint32] = gpu_buffer(dev, 1)
    bx.write(xs)
    bc.write([uint32(0)])
    var k = kernel(dev, count__wgsl(), "count")
    var b = dev.batch()
    b.run(k, [bx.arg(), bc.arg()], count__params(float32(10.0)), (n + 63) / 64, 1, 1)
    b.submit()
    print(bc.read()[0])
```

```sh
$ pat run gpu_count.pat
245
```

**Subgroups** — the set of invocations of a workgroup that the card executes together — have their functions in the kernel: `subgroup_add(x)`, `subgroup_mul`, `subgroup_min`, `subgroup_max`, `subgroup_and`/`or`/`xor`, `subgroup_all`/`any`, the exclusive and inclusive scans, `subgroup_ballot(c)`, the `subgroup_broadcast*` and `subgroup_shuffle*`, plus `subgroup_size()` and `subgroup_invocation()`; `subgroup_barrier()` synchronizes. A subgroup's size is the card's (32 here) and pat assumes no size. A subgroup reduction, written by the first invocation of each subgroup:

```pat
"""std.gpu: subgroup reductions in a pat kernel."""

from std.gpu import (
    gpu,
    gpu_buffer,
    kernel,
    dispatch,
    GpuError,
    GpuBuffer,
    subgroup_add,
    subgroup_invocation,
    subgroup_size,
)

@kernel(WorkgroupSize[32, 1, 1])
def k_sum(x: GpuBuffer[int32], o: var GpuBuffer[int32], id: simd[int, 4]):
    """Each subgroup sums its values; the first invocation of each writes.

    x: one value per invocation.
    o: the subgroup sums, at the first invocation's index.
    id: the global invocation id.
    """
    var i = id[0]
    var s = subgroup_add(x[i])
    if subgroup_invocation() == 0:
        o[i] = int32(s)
        o[i + 1] = int32(subgroup_size())

def main() throws GpuError:
    """Sum 0..31 in one workgroup.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 32
    var xs: list[int32] = []
    for i in range(n):
        xs.append(int32(i))
    var bx: GpuBuffer[int32] = gpu_buffer(dev, n)
    var bo: GpuBuffer[int32] = gpu_buffer(dev, n)
    bx.write(xs)
    var k = kernel(dev, k_sum__wgsl(), "k_sum")
    var bufs = [bx, bo]
    dispatch(k, bufs, 1, 1, 1)
    var o = bufs[1].read()
    print(o[0], o[1])
```

```sh
$ pat run gpu_subgroup.pat
496 32
```

(0+1+…+31 = 496, and this card's subgroup size is 32.)

## Cooperative matrices: `CoopMat` in a pat kernel

To multiply tiles on the **tensor cores**, the pat kernel has `CoopMat[M, N, T, Role]` (8x8 or 16x16, `float16` or `float32`, role `A`, `B` or `C`); `coop_load(buf, offset, stride)` reads the tile, `coop_mul_add(a, b, c)` computes `c + a * b`, `coop_store` writes it back. The emitter adds the needed `enable`s and aligns the workgroup on the tile:

```pat
"""std.gpu level 3: an 8x8 f16 matmul on the tensor cores, in a pat kernel."""

from std.gpu import dispatch, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def matmul8(
    a: GpuBuffer[float16],
    b: GpuBuffer[float16],
    c: var GpuBuffer[float16],
    id: simd[int, 4],
):
    """c = a * b as one 8x8 f16 cooperative matrix per workgroup.

    a: the left matrix.
    b: the right matrix.
    c: the output.
    id: the global invocation id.
    """
    var ma: CoopMat[8, 8, float16, A] = coop_load(a, 0, 8)
    var mb: CoopMat[8, 8, float16, B] = coop_load(b, 0, 8)
    var acc: CoopMat[8, 8, float16, C] = coop_mat()
    acc = coop_mul_add(ma, mb, acc)
    coop_store(c, 0, 8, acc)

F16_1 = 0x3C00
F16_2 = 0x4000

def main() throws GpuError:
    """Multiply two 8x8 f16 matrices of 1.0 by 2.0.

    throws GpuError: no device, or no cooperative-matrix support.
    """
    var dev = gpu()
    var n = 64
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
    var k = kernel(dev, matmul8__wgsl(), "matmul8")
    var bufs = [ba, bb, bc]
    dispatch(k, bufs, 1, 1, 1)
    var c = bufs[2].read()
    print(c[0], c[63])
```

```sh
$ pat run gpu_coopmat.pat
19456 19456
```

Each element of `c` is 8 × 1.0 × 2.0 = 16.0, whose f16 bits are 0x4C00 = 19456. On the host side, f16 data travels as `uint16` patterns (1.0 = 0x3C00, 2.0 = 0x4000) in `GpuBuffer[uint16]`, which the kernel binds as an `array<f16>` of the same byte size. `kernel(...)` compares the kernel's matrices with those the card announces, and a missing one is a `GpuError` naming them — asking for 16x16 on an Apple card (8x8 only) gives:

```sh
$ pat run gpu_coop16.pat
GpuError: this device has no cooperative matrix coop_mat16x16<f16, A>: it multiplies 8 x 8 by 8 x 8 of F32 into F32, 8 x 8 by 8 x 8 of F16 into F16, 8 x 8 by 8 x 8 of F16 into F32
```

(the `matmul16` kernel is the same as above with `CoopMat[16, 16, ...]`; `examples/gpu/matmul_kernel.pat` is the complete version, `examples/gpu/tiled_matmul.pat` goes through workgroup memory for the edges). See also `examples/gpu/coopmat.pat` for the same multiplication written in pure WGSL.

## WGSL: writing the kernel in the GPU's language

Everything above is written in pat. **WGSL** remains available to write the kernel directly in the shader language: `kernel(dev, wgsl, "main")` compiles it as is. The source goes in a multi-line string `"""..."""` — the same vector add as at the start of the chapter, written in WGSL:

```pat
"""std.gpu: the same vector add, written in WGSL (triple-quoted source)."""

from std.gpu import dispatch, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

WGSL = "\n@group(0) @binding(0) var<storage, read> a: array<f32>;\n@group(0) @binding(1) var<storage, read> b: array<f32>;\n@group(0) @binding(2) var<storage, read_write> c: array<f32>;\n@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {\n    let i = id.x;\n    if (i < arrayLength(&c)) {\n        c[i] = a[i] + b[i];\n    }\n}\n"

def main() throws GpuError:
    """Add two vectors on the GPU with a WGSL kernel.

    throws GpuError: no device, a WGSL error, or a failed dispatch.
    """
    var dev = gpu()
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
    var s = 0.0
    for x in c:
        s = s + float(x)
    print(s)
```

```sh
$ pat run gpu_wgsl.pat
0.0 2.0 510.0
65280.0
```

You reach for it for total control — experimental extensions, several entry points, hand optimizations. Atomics, subgroups and bitcasts no longer need it: they are written in pat (`AtomicBuffer`, `subgroup_*`, `f32_bits`/`f32_from_bits` in the kernel). `examples/gpu/vec_add.pat` and `examples/gpu/coopmat.pat` are other pure-WGSL kernels.

## Errors and availability

All GPU errors — no adapter, WGSL error, missing cooperative-matrix shape, failed dispatch — are **declared `GpuError`s**, catchable with `try`/`except` (errors chapter):

```pat
"""Probe: is there a GPU adapter here?"""

from std.gpu import gpu, GpuError

def main():
    """Try to open the default device."""
    try:
        var dev = gpu()
        print("device:", dev.info())
    except GpuError as e:
        print("no GPU:", e.message())
```

```sh
$ pat run gpu_probe.pat
device: Apple M2 Pro (Metal)
```

(`dev.info()` describes the card of the machine running — here an Apple M2 Pro via Metal; without an adapter, the `except` branch runs.)

## Summary

- A kernel is written in pat with `@kernel def`, translated to WGSL then compiled by `kernel(dev, name__wgsl(), "name")`; pure WGSL remains possible (`kernel(dev, wgsl, "main")`, `"""..."""` string).
- Kernel buffers in fixed-width types: `int32`, `uint32`, `float32`, `float16`, `uint64` (`GpuBuffer[int]` is refused, with a message); a buffer without `var` is read-only in the kernel, `var` makes it rewritable (`c: var GpuBuffer[...]`); scalars in the signature, packed by `<name>__params(...)` for `b.run`/`dispatch`; kernel functions with a result (`@kernel def f(...) -> ...`); 64-bit `uint64` in the kernel; `buf[i] += x`, stepped `range`, `//`, `%`, `**`, module constants.
- Atomics (`AtomicBuffer[T]` + `add`/`exchange`/...) and subgroups (`subgroup_add`, `subgroup_ballot`, ...) are written in the pat kernel.
- `CoopMat` + `coop_load`/`coop_mul_add`/`coop_store` for the tensor cores; the shapes are compared with the card's at compile time, with a naming `GpuError` otherwise.
- Host side: `gpu()`, `gpu_buffer(dev, n)`, `write`/`read` (or `write_array`/`read_array`), `dispatch(k, bufs, x, y, z)`, batches `dev.batch()` / `b.run(...)` / `submit()`.
- Compiled modes only; all GPU errors are declared `GpuError`s, catchable.
