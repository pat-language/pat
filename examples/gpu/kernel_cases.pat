"""The constructs of a @kernel body that have a WGSL form of their own
(spec/stdlib.md, "Kernels in pat (level 2)"), each run on the device over
small buffers and computed on the CPU in plain pat on the same
fixed-width values: `range` with a step (literal, negative, read at run
time, zero), `range(n)`, a loop variable assigned in the body, a bound
the body changes, a barrier in a stepped loop, `//` and `%` with negative
operands and at the ends of int32 and uint32, an integer's `**` with a
literal exponent (negative bases), module-level constants of each kind
and std.math's pi, e and tau, the literals at the ends of int32 and
uint32, shifts, `not` of a number; scalar parameters of each type (by
`GpuBatch.run` and by `dispatch` with the words of `k__params`), and
kernel functions (an early return, a loop, a call in a call, simd, a
function two kernels call, one imported from kernels/blend.pat; kernel
functions given the kernel's buffers, Workgroup array and AtomicBuffer). A
division by zero, where the CPU stops, is compared with the values the
spec pins for a kernel. A float's `**` with an integer exponent (literal
or read at run time) is compared with the CPU's same squarings, bit for
bit (a literal 255 or 300 and a negative exponent within 4 units in the
last place); with a float exponent, exactly on the cases the kernel
settles (a zero exponent or base, a negative base, a base of 1, a result
below float32's normal range) and within 128 units in the last place
elsewhere (WGSL's `pow`). Atomics: the book's counter (245 of 0.0 to
255.0 above 10.0), a histogram, `add`'s tickets, `max` and `min` at the
ends of int32 and uint32, the bit operations, `exchange`, a float sum by
`compare_exchange` (exact on integers, within its bound on any values),
`add` and `sub` wrapping. Subgroups: every function, over the subgroups
the device forms (the CPU finds them by their first invocation and
computes each value; no size is assumed). Casts: `f32_bits`, uint32 and
int32 of each other. uint64: a kernel function, a scalar beyond 2^32,
`//` and `%`, shifts, comparisons, conversions. One buffer bound to two
parameters of a dispatch: two read-only ones and two `var` ones run, a
read-only one and a `var` one is a GpuError (WebGPU's usage conflict).
simd vectors with a scalar or a vector operand (shifts, bit operations,
arithmetic, `==` and `!=`); fixed-size arrays (`[x] * N`: a ChaCha state,
items repeated, an array in a kernel function); `Workgroup[uint64, N]`.
On the host: `read_range`, `read_range_into`, `write_range_from`, and
`GpuBatch.run_indirect` with counts a kernel wrote. A case whose feature the
device lacks (SUBGROUP, SHADER_INT64) is printed as not on this device
and left out of both counts. One line a case, and a last line counting
the cases that gave the expected values. Not in the sweep
(examples/*.pat): see vec_add.pat.

    patc examples/gpu/kernel_cases.pat -o kernel_cases --release && ./kernel_cases
"""

from std.gpu import (
    gpu,
    gpu_buffer,
    kernel,
    dispatch,
    GpuError,
    GpuBuffer,
    GpuArg,
    Device,
    Workgroup,
    WorkgroupSize,
    workgroup_barrier,
    f32_bits,
)
from std.gpu import (
    f32_from_bits,
    AtomicBuffer,
    subgroup_size,
    subgroup_invocation,
    subgroup_add,
    subgroup_mul,
    subgroup_min,
    subgroup_max,
)
from std.gpu import (
    subgroup_and,
    subgroup_or,
    subgroup_xor,
    subgroup_all,
    subgroup_any,
    subgroup_exclusive_add,
    subgroup_inclusive_add,
)
from std.gpu import (
    subgroup_exclusive_mul,
    subgroup_inclusive_mul,
    subgroup_ballot,
    subgroup_broadcast_first,
    subgroup_broadcast,
)
from std.gpu import (
    subgroup_shuffle,
    subgroup_shuffle_xor,
    subgroup_shuffle_up,
    subgroup_shuffle_down,
    subgroup_barrier,
)
from kernels.blend import blend

N = 16
M = N * 2
NEG = -7
EPS = 0.5
K = float32(0.25)
U = uint32(4000000000)
FLAG = true
SHIFT = 3
TOP64 = uint64(13835058055282163712)

# ----- the kernels -----

@kernel
def k_steps(
    lo: GpuBuffer[int32],
    hi: GpuBuffer[int32],
    st: GpuBuffer[int32],
    o: var GpuBuffer[int32],
    id: simd[int, 4],
):
    """range(lo, hi, step), the step read at run time: the passes, the
    first and the last value.

    lo: the starts.
    hi: the ends.
    st: the steps.
    o: three words an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(lo):
        var c = 0
        var first = -999
        var last = -999
        for j in range(int(lo[i]), int(hi[i]), int(st[i])):
            if c == 0:
                first = j
            c += 1
            last = j
        o[3 * i] = int32(c)
        o[3 * i + 1] = int32(first)
        o[3 * i + 2] = int32(last)

@kernel
def k_loops(n: GpuBuffer[int32], o: var GpuBuffer[int32], id: simd[int, 4]):
    """The loop forms over a start a: a literal step, a negative literal
    step, range(n), a `for var` assigned in the body, a bound the body
    changes; a sum a form.

    n: the starts (and the counts of range(n)).
    o: five words an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(n):
        var a = int(n[i])
        var s = 0
        for j in range(a, a + 10, 3):
            s += (j - a) * 10 + 1
        o[5 * i] = int32(s)
        s = 0
        for j in range(a + 10, a, -2):
            s += (a + 10 - j) * 10 + 1
        o[5 * i + 1] = int32(s)
        s = 0
        for j in range(a):
            s += j + 1
        o[5 * i + 2] = int32(s)
        s = 0
        for var j in range(0, 6):
            j = j * 10
            s += j
        o[5 * i + 3] = int32(s)
        s = 0
        var h = a
        for j in range(0, h):
            h = 20
            s += 1
        o[5 * i + 4] = int32(s)

@kernel(WorkgroupSize[8, 1, 1])
def k_barrier(
    a: GpuBuffer[float32],
    o: var GpuBuffer[float32],
    t: Workgroup[float32, 8],
    local_id: simd[int, 4],
):
    """A barrier in a loop with a negative step, the tile's length its
    type's.

    a: eight values.
    o: each invocation's sum of a[7], a[4], a[1].
    t: the tile.
    local_id: the invocation in the workgroup.
    """
    var l = local_id[0]
    t[l] = a[l]
    workgroup_barrier()
    var acc = float32(0.0)
    for r in range(len(t) - 1, -1, -3):
        acc = acc + t[r]
        workgroup_barrier()
    o[l] = acc

@kernel
def k_div(
    a: GpuBuffer[int32],
    b: GpuBuffer[int32],
    ua: GpuBuffer[uint32],
    ub: GpuBuffer[uint32],
    o: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """`//` and `%`: int32 operands of both signs, int ones with literal
    divisors, uint32 ones.

    a: the dividends.
    b: the divisors.
    ua: the unsigned dividends.
    ub: the unsigned divisors.
    o: five words an invocation.
    uo: two words an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        o[5 * i] = a[i] // b[i]
        o[5 * i + 1] = a[i] % b[i]
        o[5 * i + 2] = int32(int(a[i]) // 4)
        o[5 * i + 3] = int32(int(a[i]) // -3)
        o[5 * i + 4] = int32(int(a[i]) % -3)
        uo[2 * i] = ua[i] // ub[i]
        uo[2 * i + 1] = ua[i] % ub[i]

@kernel
def k_pow(
    x: GpuBuffer[float32],
    s: GpuBuffer[int32],
    n: GpuBuffer[int32],
    u: GpuBuffer[uint32],
    o: var GpuBuffer[float32],
    io: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """`**` with a literal exponent: float32 bases of both signs (0 to
    2), int32, int and uint32 ones (0 to 16).

    x: the float bases.
    s: small int32 bases (x ** 16 fits).
    n: the int32 bases.
    u: the uint32 bases.
    o: four floats an invocation.
    io: four ints an invocation.
    uo: two words an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        o[4 * i] = x[i] ** 2
        o[4 * i + 1] = x[i] ** 0
        o[4 * i + 2] = x[i] ** 1
        o[4 * i + 3] = x[i] ** 2.0
        io[4 * i] = n[i] ** 3
        io[4 * i + 1] = n[i] ** 0
        var m = int(n[i])
        io[4 * i + 2] = int32(m ** 2)
        io[4 * i + 3] = s[i] ** 16
        uo[2 * i] = u[i] ** 2
        uo[2 * i + 1] = u[i] ** 0

@kernel
def k_consts(
    x: GpuBuffer[float32],
    o: var GpuBuffer[float32],
    io: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """Module-level constants (int, one built from another, a negative
    one, float, float32, uint32, bool) and std.math's pi, e, tau.

    x: the inputs.
    o: four floats an invocation.
    io: three ints an invocation.
    uo: one word an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        o[4 * i] = x[i] * K + float32(EPS)
        o[4 * i + 1] = float32(pi) * x[i]
        o[4 * i + 2] = float32(e) * x[i]
        o[4 * i + 3] = float32(tau) - x[i]
        io[3 * i] = int32(N + M * i)
        io[3 * i + 1] = int32(NEG // 2 + NEG % 3)
        io[3 * i + 2] = int32(1 if FLAG else 0)
        uo[i] = U + uint32(i)

@kernel
def k_bits(
    n: GpuBuffer[int32],
    sh: GpuBuffer[int32],
    x: GpuBuffer[float32],
    io: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    o: var GpuBuffer[float32],
    id: simd[int, 4],
):
    """Shifts by an int count (literal, constant, read at run time), `not`
    of a number, a negated comparison chain, the literals at the ends of
    int32 and uint32, a float literal rounded to float32.

    n: the values.
    sh: the shift counts.
    x: float inputs.
    io: six ints an invocation.
    uo: one word an invocation.
    o: two floats an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(n):
        io[6 * i] = n[i] << 3
        io[6 * i + 1] = n[i] >> 1
        io[6 * i + 2] = int32(int(n[i]) >> int(sh[i]))
        io[6 * i + 3] = int32(int(n[i]) << SHIFT)
        var t = 0
        if not n[i]:
            t += 1
        if not (0 < n[i] < 10):
            t += 10
        io[6 * i + 4] = int32(t)
        io[6 * i + 5] = int32(-2147483648) + n[i] * 0 + int32(2147483647) * int32(i % 2)
        uo[i] = uint32(3000000000) + uint32(i)
        o[2 * i] = x[i] * float32(0.1)
        o[2 * i + 1] = float32(1e-7) + float32(i)

@kernel
def k_aug(
    a: var GpuBuffer[int32],
    f: var GpuBuffer[float32],
    u: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """Augmented assignments to a buffer's elements, each operator in
    place.

    a: the ints.
    f: the floats.
    u: the unsigned ints.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        a[i] += int32(7)
        a[i] -= int32(2)
        a[i] *= int32(3)
        a[i] //= int32(4)
        a[i] %= int32(1000)
        a[i] >>= 1
        a[i] ^= int32(21845)
        a[i] |= int32(256)
        a[i] &= int32(65535)
        f[i] += float32(0.5)
        f[i] *= float32(1.5)
        f[i] -= float32(0.25)
        f[i] /= float32(2.0)
        u[i] += uint32(4000000000)
        u[i] >>= 3
        u[i] <<= 2

@kernel
def k_mod(
    a: GpuBuffer[int32],
    b: GpuBuffer[int32],
    ua: GpuBuffer[uint32],
    ub: GpuBuffer[uint32],
    o: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """`%` at the ends of int32 and uint32: divisors 1 and -1, operands
    near 2^31 (where a remainder shifted by its divisor would overflow).

    a: the dividends.
    b: the divisors.
    ua: the unsigned dividends.
    ub: the unsigned divisors.
    o: two words an invocation.
    uo: one word an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        o[2 * i] = a[i] % b[i]
        o[2 * i + 1] = int32(int(a[i]) % int(b[i]))
        uo[i] = ua[i] % ub[i]

@kernel
def k_zero(
    a: GpuBuffer[int32],
    b: GpuBuffer[int32],
    ua: GpuBuffer[uint32],
    ub: GpuBuffer[uint32],
    x: GpuBuffer[float32],
    y: GpuBuffer[float32],
    o: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    fo: var GpuBuffer[float32],
    id: simd[int, 4],
):
    """`/`, `//` and `%` by zero and int32's least value by -1, where the
    CPU stops: the values a kernel gives instead.

    a: the dividends.
    b: the divisors.
    ua: the unsigned dividends.
    ub: the unsigned divisors.
    x: the float dividends.
    y: the float divisors.
    o: three words an invocation.
    uo: three words an invocation.
    fo: one float an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        o[3 * i] = a[i] / b[i]
        o[3 * i + 1] = a[i] // b[i]
        o[3 * i + 2] = a[i] % b[i]
        uo[3 * i] = ua[i] / ub[i]
        uo[3 * i + 1] = ua[i] // ub[i]
        uo[3 * i + 2] = ua[i] % ub[i]
        fo[i] = x[i] / y[i]

@kernel
def k_fpow(
    x: GpuBuffer[float32],
    ex: GpuBuffer[int32],
    o: var GpuBuffer[float32],
    id: simd[int, 4],
):
    """A float's `**` with an integer exponent: literal (repeated
    squaring), then the same exponents read at run time (the squarings in
    a loop).

    x: the bases.
    ex: the exponents, as the literals below.
    o: twenty floats an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        o[20 * i] = x[i] ** 3
        o[20 * i + 1] = x[i] ** 5
        o[20 * i + 2] = x[i] ** 7
        o[20 * i + 3] = x[i] ** 16
        o[20 * i + 4] = x[i] ** 100
        o[20 * i + 5] = x[i] ** 255.0
        o[20 * i + 6] = x[i] ** 300
        o[20 * i + 7] = x[i] ** -1
        o[20 * i + 8] = x[i] ** -3
        o[20 * i + 9] = x[i] ** -100.0
        var y = float(x[i])
        for j in range(10):
            o[20 * i + 10 + j] = float32(y ** int(ex[j]))

@kernel
def k_fpowf(
    x: GpuBuffer[float32],
    y: GpuBuffer[float32],
    o: var GpuBuffer[float32],
    id: simd[int, 4],
):
    """A float's `**` with a float exponent read at run time: WGSL's
    `pow`, the CPU's answers where the devices differ.

    x: the bases.
    y: the exponents.
    o: one float an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        o[i] = x[i] ** y[i]

@kernel
def k_scalars(
    a: GpuBuffer[int32],
    n: int,
    x: float,
    io: var GpuBuffer[int32],
    u: uint32,
    flag: bool,
    uo: var GpuBuffer[uint32],
    h: float32,
    m: int32,
    off: bool,
    fo: var GpuBuffer[float32],
    id: simd[int, 4],
):
    """Scalar parameters of each type, declared between the buffers: the
    parameter words `k_scalars__params` builds.

    a: the inputs.
    n: an int (int32 here).
    x: a float (float32 here, the host's float rounded).
    io: three ints an invocation.
    u: a uint32.
    flag: a bool.
    uo: two words an invocation.
    h: a float32.
    m: an int32.
    off: another bool.
    fo: two floats an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        io[3 * i] = int32(n) + a[i]
        io[3 * i + 1] = m * a[i]
        io[3 * i + 2] = int32((1 if flag else 0) + (2 if off else 0))
        uo[2 * i] = u + uint32(i)
        uo[2 * i + 1] = u >> 1
        fo[2 * i] = float32(x) * float32(a[i])
        fo[2 * i + 1] = h + float32(x)

@kernel
def k_rebind(a: GpuBuffer[int32], o: var GpuBuffer[int32], n: var int, step: int, id: simd[int, 4]):
    """A `var` scalar the kernel assigns, a scalar copied into a local and rebound, an int scalar
    as a loop bound, a range's step, a divisor and an index (run by
    `dispatch` with the words).

    a: the inputs.
    o: six words an invocation.
    n: a start, changed by each invocation.
    step: the bound, the step, the divisor.
    id: the invocation.
    """
    var i = id[0]
    var step2 = step
    if i < len(a):
        n = n + i
        n *= 2
        var s = 0
        for j in range(step2):
            s += j
        var s2 = 0
        for j in range(10, 0, -step2):
            s2 += j
        var t = int(a[i])
        o[6 * i] = int32(n)
        o[6 * i + 1] = int32(s * 100 + s2)
        o[6 * i + 2] = int32(t // step2)
        o[6 * i + 3] = int32(t % step2)
        step2 = step2 - 1
        o[6 * i + 4] = a[step2]
        o[6 * i + 5] = int32(step2)

@kernel
def kf_sign(x: int) -> int:
    """The sign of x: returns early.

    x: the value.
    returns: -1, 0 or 1.
    """
    if x < 0:
        return -1
    if x == 0:
        return 0
    return 1

@kernel
def kf_mag(x: int) -> int:
    """x's magnitude, through kf_sign.

    x: the value.
    returns: |x|.
    """
    return kf_sign(x) * x

@kernel
def kf_poly(x: float32, k: int) -> float32:
    """A loop inside: k steps of acc * x + j.

    x: the point.
    k: the steps.
    returns: the value.
    """
    var acc = float32(0.0)
    for j in range(k):
        acc = acc * x + float32(j)
    return acc

@kernel
def kf_eps(x: float32) -> float32:
    """Module-level constants read by a kernel function.

    x: the value.
    returns: x * K + EPS.
    """
    return x * K + float32(EPS)

@kernel
def kf_scale(v: simd[float32, 4], s: float32) -> simd[float32, 4]:
    """A simd parameter and result.

    v: the lanes.
    s: the scale.
    returns: v * s + v.
    """
    return v * s + v

@kernel
def mix(a: int, select: int, t: bool = false) -> int:
    """Named like WGSL's mix, a parameter named like WGSL's select and
    like its caller's buffer `a`, a default.

    a: one value.
    select: the other.
    t: which.
    returns: select when t, else a.
    """
    return select if t else a

@kernel
def k_fns(
    a: GpuBuffer[int32],
    x: GpuBuffer[float32],
    io: var GpuBuffer[int32],
    fo: var GpuBuffer[float32],
    id: simd[int, 4],
):
    """Kernel functions: an early return, a call in a call, a loop inside,
    constants, a simd parameter and result, a keyword argument and a
    default, int literals for float32 parameters, a function imported
    from another module (which calls its own kf_sign).

    a: the int inputs.
    x: the float inputs.
    io: four ints an invocation.
    fo: six floats an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        var v = int(a[i])
        io[4 * i] = int32(kf_sign(v))
        io[4 * i + 1] = int32(kf_mag(kf_mag(v) - 50))
        io[4 * i + 2] = int32(mix(v, i, t = v > 0))
        io[4 * i + 3] = int32(mix(v, 9))
        fo[6 * i] = kf_poly(x[i], 4)
        fo[6 * i + 1] = kf_poly(2, 3)
        fo[6 * i + 2] = kf_eps(x[i])
        var w = kf_scale(simd([x[i], 1.0, -2.0, float32(i)]), 0.5)
        fo[6 * i + 3] = w[0]
        fo[6 * i + 4] = w.sum()
        fo[6 * i + 5] = blend(x[i], 3, 0.25)

@kernel
def k_fns2(a: GpuBuffer[int32], o: var GpuBuffer[int32], id: simd[int, 4]):
    """A second kernel calling kf_sign.

    a: the inputs.
    o: one word an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        o[i] = int32(kf_sign(int(a[i])) * 10 + kf_sign(i - 2))

@kernel
def count(x: GpuBuffer[float32], cnt: AtomicBuffer[uint32], limit: float32, id: simd[int, 4]):
    """The values above the limit, counted in one atomic word (the book's
    hand-written WGSL counter, in pat).

    x: the values.
    cnt: the counter.
    limit: the limit.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x) and x[i] > limit:
        cnt.add(0, uint32(1))

@kernel
def k_histogram(
    v: GpuBuffer[uint32],
    h: AtomicBuffer[uint32],
    s: AtomicBuffer[int32],
    t: var GpuBuffer[uint32],
    c: AtomicBuffer[uint32],
    id: simd[int, 4],
):
    """Many invocations adding to few words: a histogram of v % len(h),
    each value subtracted from the signed bin v // 16 % len(s), and a
    ticket a value (`add`'s value before: 0 to n - 1, each once).

    v: the values.
    h: the bins.
    s: the signed bins.
    t: the tickets.
    c: the ticket counter.
    id: the invocation.
    """
    var i = id[0]
    if i < len(v):
        h.add(int(v[i] % uint32(len(h))), uint32(1))
        s.sub(int(v[i] // uint32(16)) % len(s), int32(v[i]))
        t[i] = c.add(0, uint32(1))

@kernel
def k_minmax(
    a: GpuBuffer[int32],
    u: GpuBuffer[uint32],
    m: AtomicBuffer[int32],
    um: AtomicBuffer[uint32],
    bits: AtomicBuffer[uint32],
    id: simd[int, 4],
):
    """`max` and `min` of int32 values of both signs and of uint32 values
    beyond 2^31 (an unsigned comparison), and the bit operations: `bit_or`
    sets a bit an invocation, `bit_and` clears the even ones, `bit_xor`
    folds every value.

    a: the int32 values.
    u: the uint32 values.
    m: the int32 maximum, then the minimum.
    um: the uint32 maximum, then the minimum.
    bits: four words set, four cleared, one folded.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        m.max(0, a[i])
        m.min(1, a[i])
        um.max(0, u[i])
        um.min(1, u[i])
        var bit = uint32(1) << uint32(i % 32)
        bits.bit_or(i // 32, bit)
        if i % 2 == 0:
            bits.bit_and(4 + i // 32, ~bit)
        bits.bit_xor(8, u[i])

@kernel
def k_exchange(x: AtomicBuffer[int32], o: var GpuBuffer[int32], n: int, id: simd[int, 4]):
    """`exchange`: each invocation stores its value, the one before is
    its result (with the word's last value, the values a permutation of
    the first one and the stored ones).

    x: the word.
    o: the values before.
    n: the invocations that exchange.
    id: the invocation.
    """
    var i = id[0]
    if i < n:
        o[i] = x.exchange(0, int32(i) - 100)

@kernel
def k_fsum(x: GpuBuffer[float32], s: AtomicBuffer[uint32], n: int, id: simd[int, 4]):
    """A float32 sum by compare_exchange on its bits: the first n values
    into word 0, the others into word 1, each invocation looping until
    its exchange succeeds.

    x: the values.
    s: the sums' bits.
    n: the values of the first sum.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        var w = 0 if i < n else 1
        var done = false
        while not done:
            var old = s.load(w)
            done = s.compare_exchange(w, old, f32_bits(f32_from_bits(old) + x[i]))

@kernel
def k_atomic_ends(
    c: AtomicBuffer[int32],
    cu: AtomicBuffer[uint32],
    o: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """One invocation: store and load, a compare_exchange whose expected
    value is not the word's (false, the word kept), one that is (looped),
    len, and add and sub wrapping at the ends of int32 and uint32.

    c: int32 words.
    cu: uint32 words.
    o: the int32 results.
    uo: the uint32 results.
    id: the invocation.
    """
    if id[0] == 0:
        c.store(0, int32(3))
        var no = c.compare_exchange(0, int32(5), int32(7))
        o[0] = int32(1) if no else int32(0)
        o[1] = c.load(0)
        var got = false
        while not got:
            got = c.compare_exchange(0, int32(3), int32(-8))
        o[2] = c.load(0)
        o[3] = int32(len(c))
        o[4] = c.add(1, int32(1))
        o[5] = c.load(1)
        o[6] = c.sub(2, int32(1))
        o[7] = c.load(2)
        uo[0] = cu.add(0, uint32(500000000))
        uo[1] = cu.load(0)
        uo[2] = cu.sub(1, uint32(2))
        uo[3] = cu.load(1)

@kernel
def k_subgroups(
    x: GpuBuffer[int32],
    f: GpuBuffer[float32],
    o: var GpuBuffer[int32],
    b: var GpuBuffer[uint32],
    fo: var GpuBuffer[float32],
    total: AtomicBuffer[int32],
    id: simd[int, 4],
):
    """Each subgroup function over every invocation (all active: the
    buffers hold one value an invocation), with the subgroup's key (its
    first invocation's index), the place and the size, so that the CPU
    finds the subgroups and computes each value; the elected invocation
    (the first active) adds its subgroup's sum to a total.

    x: an int32 an invocation.
    f: a float32 an invocation (integers: their sums are exact).
    o: 22 words an invocation.
    b: the ballot's four words an invocation.
    fo: three floats an invocation.
    total: the sum of the subgroups' sums.
    id: the invocation.
    """
    var i = id[0]
    var v = x[i]
    var inv = subgroup_invocation()
    var size = subgroup_size()
    var key = subgroup_broadcast_first(i)
    var s = subgroup_add(v)
    var p = subgroup_mul(v)
    var lo = subgroup_min(v)
    var hi = subgroup_max(v)
    var an = subgroup_and(v)
    var orr = subgroup_or(v)
    var xo = subgroup_xor(v)
    var ex = subgroup_exclusive_add(v)
    var inc = subgroup_inclusive_add(v)
    var exm = subgroup_exclusive_mul(v)
    var incm = subgroup_inclusive_mul(v)
    var all_small = subgroup_all(v < 50)
    var any_big = subgroup_any(v > 60)
    var even = v % 2 == 0
    var bal = subgroup_ballot(even)
    var ones = subgroup_add(1 if even else 0)
    var sx = subgroup_shuffle_xor(v, 1)
    var sd = subgroup_shuffle_down(v, 1)
    var su = subgroup_shuffle_up(v, 1)
    var sh = subgroup_shuffle(v, (inv + 3) % size)
    var b3 = subgroup_broadcast(v, 3)
    var fs = subgroup_add(f[i])
    var flo = subgroup_min(f[i])
    var fhi = subgroup_max(f[i])
    subgroup_barrier()
    if inv == subgroup_broadcast_first(inv):
        total.add(0, int32(s))
    o[22 * i] = int32(key)
    o[22 * i + 1] = int32(inv)
    o[22 * i + 2] = int32(size)
    o[22 * i + 3] = s
    o[22 * i + 4] = p
    o[22 * i + 5] = lo
    o[22 * i + 6] = hi
    o[22 * i + 7] = an
    o[22 * i + 8] = orr
    o[22 * i + 9] = xo
    o[22 * i + 10] = ex
    o[22 * i + 11] = inc
    o[22 * i + 12] = exm
    o[22 * i + 13] = incm
    o[22 * i + 14] = int32(1) if all_small else int32(0)
    o[22 * i + 15] = int32(1) if any_big else int32(0)
    o[22 * i + 16] = int32(ones)
    o[22 * i + 17] = sx
    o[22 * i + 18] = sd
    o[22 * i + 19] = su
    o[22 * i + 20] = sh
    o[22 * i + 21] = b3
    b[4 * i] = bal[0]
    b[4 * i + 1] = bal[1]
    b[4 * i + 2] = bal[2]
    b[4 * i + 3] = bal[3]
    fo[3 * i] = fs
    fo[3 * i + 1] = flo
    fo[3 * i + 2] = fhi

@kernel
def k_casts(
    x: GpuBuffer[float32],
    y: GpuBuffer[float32],
    a: GpuBuffer[int32],
    u: GpuBuffer[uint32],
    o: var GpuBuffer[uint32],
    io: var GpuBuffer[int32],
    id: simd[int, 4],
):
    """f32_bits of float32 values (the ends of the type, a subnormal, the
    infinities, NaN), of computed normal values and of a kernel's
    `float`; f32_from_bits back; uint32 of a negative int32 and int32 of
    a uint32 beyond 2^31.

    x: any float32 values.
    y: normal values.
    a: int32 values.
    u: uint32 values.
    o: five words an invocation.
    io: one word an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        o[5 * i] = f32_bits(x[i])
        o[5 * i + 1] = f32_bits(-y[i])
        o[5 * i + 2] = f32_bits(f32_from_bits(f32_bits(y[i])) * float32(2.0))
        var g = float(a[i])
        o[5 * i + 3] = f32_bits(g)
        o[5 * i + 4] = uint32(a[i])
        io[i] = int32(u[i])

@kernel
def k_float_ints(
    x: GpuBuffer[float32],
    io: var GpuBuffer[int32],
    uo: var GpuBuffer[uint32],
    id: simd[int, 4],
):
    """int32 and uint32 of float32 values, in their ranges and beyond them
    (held within the range, at its float32 nearest inside it).

    x: the values.
    io: int32 of each.
    uo: uint32 of each.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        io[i] = int32(x[i])
        uo[i] = uint32(x[i])

@kernel
def kf_mix64(x: uint64, k: uint64) -> uint64:
    """A 64-bit mixing step: shifts, xors and a multiplication (x and k
    below 2^32: the product fits).

    x: the word.
    k: the multiplier.
    returns: the mixed word.
    """
    var y = (x ^ (x >> 17)) * k
    return y ^ (y << 23) ^ (y >> 41)

@kernel
def k_u64(
    w: GpuBuffer[uint64],
    v: GpuBuffer[uint64],
    o: var GpuBuffer[uint64],
    b: var GpuBuffer[uint32],
    s: uint64,
    k: uint64,
    n: int,
    id: simd[int, 4],
):
    """uint64 words: a kernel function, a scalar beyond 2^32, a constant
    beyond 2^63, `//` and `%` (and by zero), shifts by literal and run-time
    counts, comparisons beyond 2^63, the bit operators, min and max, a
    conditional, the conversions from int and to uint32, int and
    float32.

    w: the first words.
    v: the second words.
    o: 16 words an invocation.
    b: 8 flags or words an invocation.
    s: a word beyond 2^32.
    k: the mixing multiplier.
    n: a shift count added to the invocation's.
    id: the invocation.
    """
    var i = id[0]
    if i < len(w):
        var x = w[i]
        var y = v[i]
        o[16 * i] = kf_mix64(x & uint64(4294967295), k)
        o[16 * i + 1] = (x >> 2) + s
        o[16 * i + 2] = x // y
        o[16 * i + 3] = x % y
        o[16 * i + 4] = x >> 37 | y << 5
        o[16 * i + 5] = x << (n + i % 64)
        o[16 * i + 6] = x >> (n + 63 - i % 64)
        o[16 * i + 7] = min(x, y)
        o[16 * i + 8] = max(x, y)
        o[16 * i + 9] = x if x > y else TOP64
        o[16 * i + 10] = ~x ^ (y & uint64(81985529216486895))
        o[16 * i + 11] = uint64(int(a64(i)))
        o[16 * i + 12] = uint64(f64s(i))
        o[16 * i + 13] = (x | y) - (x & y)
        o[16 * i + 14] = x * uint64(0) + y // uint64(3) + uint64(5)
        o[16 * i + 15] = uint64(i) ** 3
        b[8 * i] = uint32(1) if x < y else uint32(0)
        b[8 * i + 1] = uint32(1) if x == y else uint32(0)
        b[8 * i + 2] = uint32(1) if x >= TOP64 else uint32(0)
        b[8 * i + 3] = uint32(1) if not x else uint32(0)
        b[8 * i + 4] = uint32(x)
        b[8 * i + 5] = uint32(int(x))
        b[8 * i + 6] = f32_bits(float32(x))
        b[8 * i + 7] = uint32(y >> 32)

@kernel
def k_alias_reads(
    a: GpuBuffer[int32],
    b: GpuBuffer[int32],
    o: var GpuBuffer[int32],
    id: simd[int, 4],
):
    """o = a + b: a and b may be one buffer, bound twice read-only.

    a: the first operand.
    b: the second.
    o: the sums.
    id: the global invocation id.
    """
    var i = id[0]
    if i < len(o):
        o[i] = a[i] + b[i]

@kernel
def k_alias_writes(o: var GpuBuffer[int32], p: var GpuBuffer[int32], id: simd[int, 4]):
    """7 at the even elements through o, 9 at the odd ones through p: o
    and p may be one buffer, bound twice read_write (each element is
    written through one of them).

    o: the even elements.
    p: the odd ones.
    id: the global invocation id.
    """
    var i = id[0]
    if i < len(o):
        if i % 2 == 0:
            o[i] = int32(7)
        else:
            p[i] = int32(9)

@kernel
def a64(i: int) -> int:
    """A value of both signs for uint64's conversion of an int.

    i: the invocation.
    returns: the value.
    """
    return 1000 * i - 2147483000 if i % 2 == 0 else 1000 * i

@kernel
def f64s(i: int) -> float32:
    """A float32 for uint64's conversion of a float (in range, and beyond
    it in the cases the spec pins).

    i: the invocation.
    returns: the value.
    """
    if i % 4 == 0:
        return float32(i) * float32(1234.75)
    if i % 4 == 1:
        return float32(i) * float32(3.0e17)
    if i % 4 == 2:
        return float32(-2.5)
    return float32(3.0e19)

@kernel
def k_vec_ops(
    a: GpuBuffer[uint32],
    c: GpuBuffer[uint32],
    o: var GpuBuffer[uint32],
    oi: var GpuBuffer[int32],
    id: simd[int, 4],
):
    """A simd vector with a scalar or a vector operand: shifts by a
    literal, by a count read at run time and by a vector of counts, the
    bit operations and the arithmetic with the scalar on either side,
    `==` and `!=`, and the vectors kept in a fixed-size array.

    a: four words an invocation (and the scalar operands).
    c: the shift counts, one an invocation.
    o: 51 words an invocation.
    oi: 12 words an invocation (int32 lanes).
    id: the invocation.
    """
    var i = id[0]
    if i < len(c):
        var r: simd[uint32, 4] = simd([a[4 * i], a[4 * i + 1], a[4 * i + 2], a[4 * i + 3]])
        var n = c[i]
        var s = a[(4 * i + 5) % len(a)]
        var res = [r] * 12
        res[0] = (r << uint32(7)) | (r >> uint32(25))
        res[1] = r << n
        res[2] = r >> n
        res[3] = r ^ s
        res[4] = (r & s) | uint32(252645135)
        res[5] = s ^ r
        res[6] = s << (r & uint32(31))
        res[7] = r >> (r & uint32(31))
        res[8] = r + s
        res[9] = s - r
        res[10] = r * s
        res[11] = r / (s | uint32(1))
        for j in range(len(res)):
            var v = res[j]
            for k in range(4):
                o[51 * i + 4 * j + k] = v[k]
        o[51 * i + 48] = uint32(1) if r == r else uint32(0)
        o[51 * i + 49] = uint32(1) if r != res[0] else uint32(0)
        var sv: simd[uint32, 4] = simd(s)
        o[51 * i + 50] = uint32(1) if r == sv else uint32(0)
        var ri: simd[int32, 4] = simd(
            [int32(a[4 * i]), int32(a[4 * i + 1]), int32(a[4 * i + 2]), int32(a[4 * i + 3])],
        )
        var x = ri >> int32(n)
        var y = ri << int32(3)
        var z = ri * int32(-3) + int32(1)
        for k in range(4):
            oi[12 * i + k] = x[k]
            oi[12 * i + 4 + k] = y[k]
            oi[12 * i + 8 + k] = z[k]

@kernel
def kf_array_mix(x: uint32) -> uint32:
    """A kernel function's fixed-size array, of two items repeated.

    x: the seed.
    returns: a hash of the array's words.
    """
    var t = [x, x ^ uint32(2654435769)] * 4
    var acc = uint32(0)
    for j in range(len(t)):
        acc = ((acc << uint32(3)) | (acc >> uint32(29))) ^ (t[j] + uint32(j))
    return acc

@kernel
def k_array(a: GpuBuffer[uint32], o: var GpuBuffer[uint32], id: simd[int, 4]):
    """Fixed-size arrays: a ChaCha state of 16 words through two column
    rounds and two diagonal rounds (indices computed), a float32 array of
    two items repeated, an array filled again, and one in a kernel
    function.

    a: the words the states start from.
    o: 18 words an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < 64:
        var s = [uint32(0)] * 16
        for j in range(16):
            s[j] = a[(i + j * 7) % len(a)]
        for rd in range(4):
            for q in range(4):
                var p0 = q
                var p1 = 4 + (q + rd % 2) % 4
                var p2 = 8 + (q + 2 * (rd % 2)) % 4
                var p3 = 12 + (q + 3 * (rd % 2)) % 4
                s[p0] += s[p1]
                s[p3] ^= s[p0]
                s[p3] = (s[p3] << uint32(16)) | (s[p3] >> uint32(16))
                s[p2] += s[p3]
                s[p1] ^= s[p2]
                s[p1] = (s[p1] << uint32(12)) | (s[p1] >> uint32(20))
                s[p0] += s[p1]
                s[p3] ^= s[p0]
                s[p3] = (s[p3] << uint32(8)) | (s[p3] >> uint32(24))
                s[p2] += s[p3]
                s[p1] ^= s[p2]
                s[p1] = (s[p1] << uint32(7)) | (s[p1] >> uint32(25))
        var f = [float32(1.5), float32(-2.0)] * 3
        f[i % 6] = float32(i)
        var fs = float32(0)
        for j in range(len(f)):
            fs += f[j]
        var z = [uint32(5)] * 2
        z[1] += uint32(1)
        var z0 = z[0] + z[1]
        z = [uint32(9)] * 2
        for j in range(16):
            o[18 * i + j] = s[j]
        o[18 * i + 16] = f32_bits(fs)
        o[18 * i + 17] = kf_array_mix(s[i % 16]) + z0 + z[0] + z[1]

@kernel
def k_wg64(
    x: GpuBuffer[uint64],
    o: var GpuBuffer[uint64],
    w: Workgroup[uint64, 64],
    w2: Workgroup[uint64, 128],
    k: uint64,
    id: simd[int, 4],
    local_id: simd[int, 4],
):
    """Workgroup memory of uint64: each invocation stores a word, then
    reads two others' after the barrier; the half of `w2` nobody writes
    reads zero.

    x: the words.
    o: one word an invocation.
    w: the workgroup's words.
    w2: written below 64 only.
    k: mixed into each word.
    id: the invocation.
    local_id: the invocation in its workgroup.
    """
    var g = id[0]
    var l = local_id[0]
    w[l] = x[g] ^ k
    w2[l] = x[g]
    workgroup_barrier()
    o[g] = w[63 - l] ^ (w[(l + 1) % 64] >> uint64(3)) ^ w2[64 + l] ^ (w2[(l + 5) % 64] << uint64(1))

@kernel
def k_groups(n: GpuBuffer[uint32], counts: var GpuBuffer[uint32], id: simd[int, 4]):
    """The workgroup counts of a later dispatch: (n + 63) / 64 groups of
    64 at word 0, none at word 4.

    n: the item count.
    counts: x, y, z at words 0 to 2 and 4 to 6.
    id: the invocation.
    """
    if id[0] == 0:
        counts[0] = (n[0] + uint32(63)) / uint32(64)
        counts[1] = uint32(1)
        counts[2] = uint32(1)
        counts[4] = uint32(0)
        counts[5] = uint32(1)
        counts[6] = uint32(1)

@kernel
def k_fill(o: var GpuBuffer[uint32], add: uint32, id: simd[int, 4]):
    """o[i] = 3 i + add for each invocation inside o.

    o: the words.
    add: the offset.
    id: the invocation.
    """
    var i = id[0]
    if i < len(o):
        o[i] = uint32(3 * i) + add

@kernel
def kb_pick(a: GpuBuffer[uint32], b: GpuBuffer[uint32], j: int, which: int) -> uint32:
    """A kernel function reading its caller's buffers: b[j] when which is
    1, else a[j] plus a's length.

    a: one buffer.
    b: the other.
    j: the element.
    which: 1 for b.
    returns: the value.
    """
    if which == 1:
        return b[j]
    return a[j] + uint32(len(a))

@kernel
def kb_twice(a: GpuBuffer[uint32], b: GpuBuffer[uint32], j: int) -> uint32:
    """Buffers passed on to another kernel function, in both orders.

    a: one buffer.
    b: the other.
    j: the element.
    returns: kb_pick(a, b, j, 0) * 3 + kb_pick(b, a, j, 1).
    """
    return kb_pick(a, b, j, 0) * uint32(3) + kb_pick(b, a, j, 1)

@kernel
def kb_put(o: var GpuBuffer[uint32], j: int, v: uint32) -> int:
    """A kernel function writing its caller's buffer.

    o: the buffer.
    j: the element.
    v: its value.
    returns: the next element, j + 1.
    """
    o[j] = v
    return j + 1

@kernel
def kb_wset(w: Workgroup[uint32, 64], l: int, v: uint32) -> int:
    """A kernel function writing its caller's workgroup array.

    w: the array.
    l: the element.
    v: its value.
    returns: 0.
    """
    w[l] = v
    return 0

@kernel
def kb_wsum(w: Workgroup[uint32, 64], n: int) -> uint32:
    """The sum of a workgroup array's first n elements.

    w: the array.
    n: the count.
    returns: the sum.
    """
    var s = uint32(0)
    for k in range(n):
        s += w[k]
    return s

@kernel
def kb_tick(c: AtomicBuffer[uint32], k: int) -> uint32:
    """An atomic add on its caller's AtomicBuffer.

    c: the words.
    k: the word.
    returns: its value before.
    """
    return c.add(k, uint32(1))

@kernel
def k_bufs(
    a: GpuBuffer[uint32],
    b: GpuBuffer[uint32],
    o: var GpuBuffer[uint32],
    c: AtomicBuffer[uint32],
    w: Workgroup[uint32, 64],
    which: int,
    id: simd[int, 4],
    local_id: simd[int, 4],
):
    """Kernel functions given the kernel's memory: buffers read (in both
    orders, one buffer twice, passed on), a buffer written, a workgroup
    array written then summed, an AtomicBuffer.

    a: 64 words.
    b: 64 words.
    o: six words an invocation.
    c: four counters.
    w: the workgroup's words.
    which: kb_pick's choice.
    id: the invocation.
    local_id: the invocation in the workgroup.
    """
    var i = id[0]
    var l = local_id[0]
    _ = kb_wset(w, l, a[i] ^ uint32(l))
    workgroup_barrier()
    var n = kb_put(o, 6 * i, kb_pick(a, b, i, which))
    n = kb_put(o, n, kb_pick(b, a, i, which))
    n = kb_put(o, n, kb_twice(a, b, i))
    n = kb_put(o, n, kb_wsum(w, l + 1))
    n = kb_put(o, n, kb_pick(a, a, i, 1))
    # each counter's value before is one of 0 to 15
    var before = kb_tick(c, i % 4)
    o[n] = uint32(n) if before < uint32(16) else uint32(0)

@kernel
def kb_shadow(a: GpuBuffer[uint32], j: int) -> uint32:
    """Locals named as its caller's buffers (k_bufs2's x and y).

    a: the buffer.
    j: the element.
    returns: a[j] * 2 + a[0].
    """
    var x = a[j] * uint32(2)
    var y = x + a[0]
    return y

@kernel
def k_bufs2(x: GpuBuffer[uint32], y: var GpuBuffer[uint32], id: simd[int, 4]):
    """A second kernel giving kb_twice, kb_shadow and kb_put its own
    buffers.

    x: the words.
    y: one word an invocation.
    id: the invocation.
    """
    var i = id[0]
    if i < len(y):
        _ = kb_put(y, i, kb_twice(x, x, i) + kb_shadow(x, i))

@kernel
def kb_key(
    keys: GpuBuffer[uint64],
    k32: GpuBuffer[uint32],
    j: int,
    packed: int,
    shift: int,
    kbase: uint64,
) -> uint64:
    """A sort key read from the uint64 keys or from the packed uint32
    ones (a tree-walking kernel's).

    keys: the uint64 keys.
    k32: the packed keys.
    j: the element.
    packed: 1 for the packed keys.
    shift: the packed keys' shift.
    kbase: the packed keys' base.
    returns: the key.
    """
    if packed == 1:
        return kbase + uint64(k32[j] >> uint32(shift))
    return keys[j]

@kernel
def k_keys(
    keys: GpuBuffer[uint64],
    k32: GpuBuffer[uint32],
    o: var GpuBuffer[uint64],
    packed: int,
    shift: int,
    kbase: uint64,
    id: simd[int, 4],
):
    """o[i] = the key at i plus the key at 0, by kb_key.

    keys: the uint64 keys.
    k32: the packed keys.
    o: one key an invocation.
    packed: 1 for the packed keys.
    shift: the packed keys' shift.
    kbase: the packed keys' base.
    id: the invocation.
    """
    var i = id[0]
    if i < len(o):
        o[i] = (
            kb_key(keys, k32, i, packed, shift, kbase)
            + kb_key(keys, k32, 0, packed, shift, kbase)
        )

# ----- the CPU's values: the same computations in plain pat -----

def squarings(x: float32, k: int) -> float32:
    """x ** k by the kernel's repeated squaring, in float32: from the
    exponent's low bit, r = r * b where the bit is set (r starts at 1),
    then b = b * b while bits remain; a negative k gives 1 / r.

    x: the base.
    k: the exponent.
    returns: the power.
    """
    var m = k if k >= 0 else -k
    var b = x
    var r = float32(1.0)
    while m > 0:
        if m % 2 == 1:
            r = r * b
        m = m // 2
        if m > 0:
            b = b * b
    return float32(1.0) / r if k < 0 else r

def bits_equal(a: float32, b: float32) -> bool:
    """Are a and b the same float, bit for bit (any NaN is a NaN)?

    a: one.
    b: the other.
    returns: whether they are.
    """
    return (a != a and b != b) or f32_bits(float(a)) == f32_bits(float(b))

def within(g: float32, c: float32, ulps: float) -> bool:
    """Is g within `ulps` units in the last place of c (relative to c, of
    c's sign)?

    g: the device's value.
    c: the CPU's.
    ulps: the tolerance.
    returns: whether it is.
    """
    if bits_equal(g, c):
        return true
    var d = float(g) - float(c)
    if d < 0.0:
        d = -d
    var m = float(c)
    if m < 0.0:
        m = -m
    return (float(g) < 0.0) == (float(c) < 0.0) and d <= m * ulps / 8388608.0

def steps_cpu(lo: int32, hi: int32, st: int32) -> list[int32]:
    """The passes, first and last value of range(lo, hi, step); a zero
    step runs no pass (a kernel's rule: the CPU's range stops the program).

    lo: the start.
    hi: the end.
    st: the step.
    returns: the three words.
    """
    var c = 0
    var first = -999
    var last = -999
    if st != 0:
        for j in range(int(lo), int(hi), int(st)):
            if c == 0:
                first = j
            c += 1
            last = j
    return [int32(c), int32(first), int32(last)]

def loops_cpu(n: int32) -> list[int32]:
    """k_loops's five sums.

    n: the start.
    returns: the five words.
    """
    var out: list[int32] = []
    var a = int(n)
    var s = 0
    for j in range(a, a + 10, 3):
        s += (j - a) * 10 + 1
    out.append(int32(s))
    s = 0
    for j in range(a + 10, a, -2):
        s += (a + 10 - j) * 10 + 1
    out.append(int32(s))
    s = 0
    for j in range(a):
        s += j + 1
    out.append(int32(s))
    s = 0
    for var j in range(0, 6):
        j = j * 10
        s += j
    out.append(int32(s))
    s = 0
    var h = a
    for j in range(0, h):
        h = 20
        s += 1
    out.append(int32(s))
    return out

def rebind_cpu(a: list[int32], i: int, n: int, step: int) -> list[int32]:
    """k_rebind's six words for invocation i.

    a: the inputs.
    i: the invocation.
    n: the start.
    step: the bound, the step, the divisor.
    returns: the six words.
    """
    var n2 = (n + i) * 2
    var s = 0
    for j in range(step):
        s += j
    var s2 = 0
    for j in range(10, 0, -step):
        s2 += j
    var t = int(a[i])
    return [
        int32(n2),
        int32(s * 100 + s2),
        int32(t // step),
        int32(t % step),
        a[step - 1],
        int32(step - 1),
    ]

def sign_cpu(x: int) -> int:
    """kf_sign.

    x: the value.
    returns: -1, 0 or 1.
    """
    if x < 0:
        return -1
    if x == 0:
        return 0
    return 1

def poly_cpu(x: float32, k: int) -> float32:
    """kf_poly.

    x: the point.
    k: the steps.
    returns: the value.
    """
    var acc = float32(0.0)
    for j in range(k):
        acc = acc * x + float32(j)
    return acc

def same_i32(name: str, g: list[int32], c: list[int32]) -> int:
    """Print the case's line.

    name: the case.
    g: the device's values.
    c: the CPU's.
    returns: 1 when they are the same, else 0.
    """
    for i in range(len(c)):
        if g[i] != c[i]:
            print(name + ": index", i, "GPU", g[i], "CPU", c[i])
            return 0
    print(name + ": ok")
    return 1

def same_u32(name: str, g: list[uint32], c: list[uint32]) -> int:
    """Print the case's line.

    name: the case.
    g: the device's values.
    c: the CPU's.
    returns: 1 when they are the same, else 0.
    """
    for i in range(len(c)):
        if g[i] != c[i]:
            print(name + ": index", i, "GPU", g[i], "CPU", c[i])
            return 0
    print(name + ": ok")
    return 1

def same_f32(name: str, g: list[float32], c: list[float32]) -> int:
    """Print the case's line.

    name: the case.
    g: the device's values.
    c: the CPU's.
    returns: 1 when they are the same (bit for bit, a zero's sign
        included; any NaN is a NaN), else 0.
    """
    for i in range(len(c)):
        var nan_both = g[i] != g[i] and c[i] != c[i]
        if not nan_both and f32_bits(float(g[i])) != f32_bits(float(c[i])):
            print(name + ": index", i, "GPU", g[i], "CPU", c[i])
            return 0
    print(name + ": ok")
    return 1

def i32_buffer(dev: Device, xs: list[int32]) -> GpuBuffer[int32] throws GpuError:
    """A buffer holding xs.

    dev: the device.
    xs: the values.
    returns: the buffer.
    throws GpuError: the allocation failed.
    """
    var b: GpuBuffer[int32] = gpu_buffer(dev, len(xs))
    b.write(xs)
    return b

def u32_buffer(dev: Device, xs: list[uint32]) -> GpuBuffer[uint32] throws GpuError:
    """A buffer holding xs.

    dev: the device.
    xs: the values.
    returns: the buffer.
    throws GpuError: the allocation failed.
    """
    var b: GpuBuffer[uint32] = gpu_buffer(dev, len(xs))
    b.write(xs)
    return b

def f32_buffer(dev: Device, xs: list[float32]) -> GpuBuffer[float32] throws GpuError:
    """A buffer holding xs.

    dev: the device.
    xs: the values.
    returns: the buffer.
    throws GpuError: the allocation failed.
    """
    var b: GpuBuffer[float32] = gpu_buffer(dev, len(xs))
    b.write(xs)
    return b

def run(
    dev: Device,
    src: str,
    entry: str,
    args: list[GpuArg],
    params: list[uint32] = [],
) throws GpuError:
    """Compile a kernel and run one workgroup of it.

    dev: the device.
    src: its WGSL.
    entry: its name.
    args: its buffers.
    params: its parameter words.
    throws GpuError: the kernel or the dispatch failed.
    """
    var k = kernel(dev, src, entry)
    var b = dev.batch()
    b.run(k, args, params, 1, 1, 1)
    b.submit()

def run_groups(
    dev: Device,
    src: str,
    entry: str,
    args: list[GpuArg],
    params: list[uint32],
    groups: int,
) throws GpuError:
    """Compile a kernel and run `groups` workgroups of it.

    dev: the device.
    src: its WGSL.
    entry: its name.
    args: its buffers.
    params: its parameter words.
    groups: the workgroups.
    throws GpuError: the kernel or the dispatch failed.
    """
    var k = kernel(dev, src, entry)
    var b = dev.batch()
    b.run(k, args, params, groups, 1, 1)
    b.submit()

def on_device(dev: Device, src: str, entry: str, what: str) -> bool throws GpuError:
    """Does the device compile the kernel? A kernel that needs a feature
    the device lacks (subgroups, 64-bit integers) is refused with naga's
    message naming the capability: the case is then printed as not on
    this device; any other refusal is the program's error.

    dev: the device.
    src: the kernel's WGSL.
    entry: its name.
    what: the case's name.
    returns: whether it compiles.
    throws GpuError: another refusal.
    """
    try:
        var k = kernel(dev, src, entry)
        return true
    except GpuError as e:
        var m = e.message()
        for feature in ["SUBGROUP", "SHADER_INT64"]:
            if feature in m:
                print(what + ": not on this device (" + feature + ")")
                return false
        raise e

def same_u64(name: str, g: list[uint64], c: list[uint64]) -> int:
    """Print the case's line.

    name: the case.
    g: the device's values.
    c: the CPU's.
    returns: 1 when they are the same, else 0.
    """
    for i in range(len(c)):
        if g[i] != c[i]:
            print(name + ": index", i, "GPU", g[i], "CPU", c[i])
            return 0
    print(name + ": ok")
    return 1

def u64_buffer(dev: Device, xs: list[uint64]) -> GpuBuffer[uint64] throws GpuError:
    """A buffer holding xs.

    dev: the device.
    xs: the values.
    returns: the buffer.
    throws GpuError: the allocation failed.
    """
    var b: GpuBuffer[uint64] = gpu_buffer(dev, len(xs))
    b.write(xs)
    return b

def lcg(x: int) -> int:
    """The next value of a 31-bit linear congruential sequence.

    x: the value.
    returns: the next one.
    """
    return (x * 1103515245 + 12345) % 2147483648

def wrap32(v: int) -> int32:
    """v as a kernel's int32 arithmetic leaves it: its low 32 bits, two's
    complement.

    v: the value.
    returns: the int32.
    """
    var w = v & 4294967295
    return int32(w - 4294967296 if w >= 2147483648 else w)

def same_set(name: str, g: list[int], c: list[int]) -> int:
    """Print the case's line: the same values, in any order.

    name: the case.
    g: the device's values.
    c: the CPU's.
    returns: 1 when they are the same, else 0.
    """
    var gs = sorted(g)
    var cs = sorted(c)
    for i in range(len(cs)):
        if gs[i] != cs[i]:
            print(name + ": sorted index", i, "GPU", gs[i], "CPU", cs[i])
            return 0
    print(name + ": ok")
    return 1

def subgroups_cpu(
    xs: list[int32],
    fs: list[float32],
    o: list[int32],
    b: list[uint32],
    fo: list[float32],
    total: int32,
) -> int:
    """Check k_subgroups' values: find each subgroup by its key (the index
    of its first invocation), check the places and the size, compute
    each function over the subgroup, and compare; the shuffles and the
    broadcast are compared where their source invocation is in the
    subgroup (elsewhere WGSL leaves the value open). Prints the case's
    line.

    xs: the int32 values.
    fs: the float32 values.
    o: the device's 22 words an invocation.
    b: its ballots.
    fo: its float values.
    total: its total.
    returns: 1 when every value is the CPU's, else 0.
    """
    var name = "subgroups: each function over subgroups the device forms (the ballot's bits, the prefixes, the shuffles, the elected total)"
    var n = len(xs)
    var groups: dict[int, list[int]] = {}
    for i in range(n):
        var key = int(o[22 * i])
        if key not in groups:
            groups[key] = []
        groups[key].append(i)
    var sum_all = 0
    for key in groups:
        var members = groups[key]
        # the place of each member, and the member at each place
        var at: dict[int, int] = {}
        for m in members:
            var inv = int(o[22 * m + 1])
            var size = int(o[22 * m + 2])
            if inv < 0 or inv >= size or inv in at or len(members) > size:
                print(
                    name + ": invocation",
                    m,
                    "place",
                    inv,
                    "size",
                    size,
                    "in a subgroup of",
                    len(members),
                )
                return 0
            at[inv] = m
        if 0 not in at or at[0] != key:
            print(name + ": the key", key, "is not its subgroup's place 0")
            return 0
        var s = 0
        var p = 0
        var lo = 0
        var hi = 0
        var an = 0
        var orr = 0
        var xo = 0
        var all_small = true
        var any_big = false
        var ones = 0
        var bal: list[int] = [0, 0, 0, 0]
        var fsum = 0.0
        var flo = fs[members[0]]
        var fhi = fs[members[0]]
        var first = true
        for m in members:
            var v = int(xs[m])
            s += v
            p = int(wrap32(p * v)) if not first else v
            lo = v if first or v < lo else lo
            hi = v if first or v > hi else hi
            an = v if first else an & v
            orr = v if first else orr | v
            xo = v if first else xo ^ v
            first = false
            all_small = all_small and v < 50
            any_big = any_big or v > 60
            if v % 2 == 0:
                ones += 1
                var inv = int(o[22 * m + 1])
                bal[inv // 32] = bal[inv // 32] | (1 << (inv % 32))
            fsum += float(fs[m])
            if fs[m] < flo:
                flo = fs[m]
            if fs[m] > fhi:
                fhi = fs[m]
        sum_all += s
        for m in members:
            var inv = int(o[22 * m + 1])
            var size = int(o[22 * m + 2])
            # the prefixes: the members of a lesser place
            var ex = 0
            var exm = 1
            for q in range(inv):
                if q in at:
                    ex += int(xs[at[q]])
                    exm = int(wrap32(exm * int(xs[at[q]])))
            var v = int(xs[m])
            var want: list[int] = [
                s,
                p,
                lo,
                hi,
                an,
                orr,
                xo,
                ex,
                ex + v,
                exm,
                int(wrap32(exm * v)),
                1 if all_small else 0,
                1 if any_big else 0,
                ones,
            ]
            for j in range(len(want)):
                if int(o[22 * m + 3 + j]) != int(wrap32(want[j])):
                    print(
                        name + ": invocation",
                        m,
                        "word",
                        3 + j,
                        "GPU",
                        o[22 * m + 3 + j],
                        "CPU",
                        want[j],
                    )
                    return 0
            # shuffles: from the place inv ^ 1, inv + 1, inv - 1, (inv + 3) % size, 3
            var srcs: list[int] = [inv ^ 1, inv + 1, inv - 1, (inv + 3) % size, 3]
            for j in range(5):
                if srcs[j] in at and int(o[22 * m + 17 + j]) != int(xs[at[srcs[j]]]):
                    print(
                        name + ": invocation",
                        m,
                        "shuffle",
                        j,
                        "GPU",
                        o[22 * m + 17 + j],
                        "CPU",
                        xs[at[srcs[j]]],
                    )
                    return 0
            for w in range(4):
                if int(b[4 * m + w]) != bal[w]:
                    print(
                        name + ": invocation",
                        m,
                        "ballot word",
                        w,
                        "GPU",
                        b[4 * m + w],
                        "CPU",
                        bal[w],
                    )
                    return 0
            var fw: list[float32] = [float32(fsum), flo, fhi]
            for j in range(3):
                if not bits_equal(fo[3 * m + j], fw[j]):
                    print(name + ": invocation", m, "float", j, "GPU", fo[3 * m + j], "CPU", fw[j])
                    return 0
    if int(total) != sum_all:
        print(name + ": the elected total", total, "CPU", sum_all)
        return 0
    print(name + ": ok")
    return 1

def mix64_cpu(x: uint64, k: uint64) -> uint64:
    """kf_mix64.

    x: the word (below 2^32).
    k: the multiplier (below 2^32).
    returns: the mixed word.
    """
    var y = (x ^ (x >> 17)) * k
    return y ^ (y << 23) ^ (y >> 41)

def a64_cpu(i: int) -> int:
    """a64.

    i: the invocation.
    returns: the value.
    """
    return 1000 * i - 2147483000 if i % 2 == 0 else 1000 * i

def f64s_cpu(i: int) -> float32:
    """f64s.

    i: the invocation.
    returns: the value.
    """
    if i % 4 == 0:
        return float32(i) * float32(1234.75)
    if i % 4 == 1:
        return float32(i) * float32(3.0e17)
    if i % 4 == 2:
        return float32(-2.5)
    return float32(3.0e19)

def f32_bits_of_u64(x: uint64) -> uint32:
    """The bits of x rounded once to float32 (to the nearest, ties to
    even), the kernel's float32(x): the CPU's float32 of a uint64 rounds
    through float first.

    x: the word.
    returns: the bits.
    """
    if x < uint64(16777216):
        return f32_bits(float(int(x)))
    var p: int = 63
    while (x >> p) == uint64(0):
        p -= 1
    var shift = p - 23
    var mant = x >> shift
    var rest = x & ((uint64(1) << shift) - uint64(1))
    var half = uint64(1) << (shift - 1)
    if rest > half or (rest == half and mant & uint64(1) == uint64(1)):
        mant += uint64(1)
    if mant == uint64(16777216):
        mant = uint64(8388608)
        p += 1
    var frac = int(mant & uint64(8388607))
    var e = p + 127
    return uint32(e * 8388608 + frac)

def u64_cpu(x: uint64, y: uint64, s: uint64, k: uint64, n: int, i: int) -> list[uint64]:
    """k_u64's 16 words of an invocation, with the values the spec pins
    where the CPU stops: `//` and `%` by zero give the dividend and 0, a
    shift count is taken mod 64, uint64 of a negative int is its two's
    complement, of a float below 0 is 0 and beyond the range the
    largest float32 below 2^64.

    x: the first word.
    y: the second.
    s: the scalar.
    k: the multiplier.
    n: the shift count added.
    i: the invocation.
    returns: the words.
    """
    var out: list[uint64] = []
    out.append(mix64_cpu(x & uint64(4294967295), k))
    out.append((x >> 2) + s)
    out.append(x // y if y != uint64(0) else x)
    out.append(x % y if y != uint64(0) else uint64(0))
    out.append(x >> 37 | y << 5)
    out.append(x << ((n + i % 64) % 64))
    out.append(x >> ((n + 63 - i % 64) % 64))
    out.append(min(x, y))
    out.append(max(x, y))
    out.append(x if x > y else TOP64)
    out.append(~x ^ (y & uint64(81985529216486895)))
    var a = a64_cpu(i)
    out.append(uint64(a) if a >= 0 else uint64(18446744073709551615) - uint64(-a - 1))
    var f = f64s_cpu(i)
    if f < float32(0.0):
        out.append(uint64(0))
    elif float(f) >= 18446744073709551616.0:
        out.append(uint64(18446742974197923840))
    else:
        out.append(uint64(f))
    out.append((x | y) - (x & y))
    out.append(y // uint64(3) + uint64(5))
    out.append(uint64(i) * uint64(i) * uint64(i))
    return out

def u64_flags_cpu(x: uint64, y: uint64) -> list[uint32]:
    """k_u64's 8 words of an invocation: the comparisons, the narrowing
    conversions (the low 32 bits, where the CPU stops beyond the type),
    float32 of x rounded once.

    x: the first word.
    y: the second.
    returns: the words.
    """
    var low = uint32(x & uint64(4294967295))
    var out: list[uint32] = [
        uint32(1) if x < y else uint32(0),
        uint32(1) if x == y else uint32(0),
        uint32(1) if x >= TOP64 else uint32(0),
        uint32(1) if x == uint64(0) else uint32(0),
        low,
        low,
        f32_bits_of_u64(x),
        uint32(y >> 32),
    ]
    return out

def append_lanes(out: var list[uint32], v: simd[uint32, 4]):
    """Append a vector's lanes.

    out: the words.
    v: the vector.
    """
    for k in range(4):
        out.append(v[k])

def vec_ops_cpu(a: list[uint32], c: list[uint32], i: int) -> list[uint32]:
    """k_vec_ops's 51 words of invocation i (a count read at run time
    taken mod 32, the kernel's rule).

    a: the words.
    c: the counts.
    i: the invocation.
    returns: the words.
    """
    var r: simd[uint32, 4] = simd([a[4 * i], a[4 * i + 1], a[4 * i + 2], a[4 * i + 3]])
    var n = c[i] & uint32(31)
    var s = a[(4 * i + 5) % len(a)]
    var rot = (r << uint32(7)) | (r >> uint32(25))
    var out: list[uint32] = []
    append_lanes(out, rot)
    append_lanes(out, r << n)
    append_lanes(out, r >> n)
    append_lanes(out, r ^ s)
    append_lanes(out, (r & s) | uint32(252645135))
    append_lanes(out, s ^ r)
    append_lanes(out, s << (r & uint32(31)))
    append_lanes(out, r >> (r & uint32(31)))
    append_lanes(out, r + s)
    append_lanes(out, s - r)
    append_lanes(out, r * s)
    append_lanes(out, r / (s | uint32(1)))
    out.append(uint32(1) if r == r else uint32(0))
    out.append(uint32(1) if r != rot else uint32(0))
    var sv: simd[uint32, 4] = simd(s)
    out.append(uint32(1) if r == sv else uint32(0))
    return out

def vec_ops_i32_cpu(a: list[uint32], c: list[uint32], i: int) -> list[int32]:
    """k_vec_ops's 12 int32 words of invocation i.

    a: the words.
    c: the counts.
    i: the invocation.
    returns: the words.
    """
    var ri: simd[int32, 4] = simd(
        [
            wrap32(int(a[4 * i])),
            wrap32(int(a[4 * i + 1])),
            wrap32(int(a[4 * i + 2])),
            wrap32(int(a[4 * i + 3])),
        ],
    )
    var n = c[i] & uint32(31)
    var x = ri >> int32(n)
    var y = ri << int32(3)
    var z = ri * int32(-3) + int32(1)
    var out: list[int32] = []
    for k in range(4):
        out.append(x[k])
    for k in range(4):
        out.append(y[k])
    for k in range(4):
        out.append(z[k])
    return out

def rotl_cpu(x: uint32, k: uint32) -> uint32:
    """x rotated left by k (1 to 31).

    x: the word.
    k: the count.
    returns: the rotated word.
    """
    return (x << k) | (x >> (uint32(32) - k))

def array_cpu(a: list[uint32], i: int) -> list[uint32]:
    """k_array's 18 words of invocation i.

    a: the words.
    i: the invocation.
    returns: the words.
    """
    var s = [uint32(0)] * 16
    for j in range(16):
        s[j] = a[(i + j * 7) % len(a)]
    for rd in range(4):
        for q in range(4):
            var p0 = q
            var p1 = 4 + (q + rd % 2) % 4
            var p2 = 8 + (q + 2 * (rd % 2)) % 4
            var p3 = 12 + (q + 3 * (rd % 2)) % 4
            s[p0] = s[p0].wrapping_add(s[p1])
            s[p3] = rotl_cpu(s[p3] ^ s[p0], uint32(16))
            s[p2] = s[p2].wrapping_add(s[p3])
            s[p1] = rotl_cpu(s[p1] ^ s[p2], uint32(12))
            s[p0] = s[p0].wrapping_add(s[p1])
            s[p3] = rotl_cpu(s[p3] ^ s[p0], uint32(8))
            s[p2] = s[p2].wrapping_add(s[p3])
            s[p1] = rotl_cpu(s[p1] ^ s[p2], uint32(7))
    var f = [float32(1.5), float32(-2.0)] * 3
    f[i % 6] = float32(i)
    var fs = float32(0)
    for j in range(len(f)):
        fs += f[j]
    var x = s[i % 16]
    var t = [x, x ^ uint32(2654435769)] * 4
    var acc = uint32(0)
    for j in range(len(t)):
        acc = rotl_cpu(acc, uint32(3)) ^ t[j].wrapping_add(uint32(j))
    var out = s.clone()
    out.append(f32_bits(float(fs)))
    out.append(acc.wrapping_add(uint32(11 + 18)))
    return out

def wg64_cpu(x: list[uint64], k: uint64, g: int) -> uint64:
    """k_wg64's word of invocation g (workgroups of 64).

    x: the words.
    k: the mixed-in word.
    g: the invocation.
    returns: the word.
    """
    var base = g - g % 64
    var l = g % 64
    var a = x[base + 63 - l] ^ k
    var b = x[base + (l + 1) % 64] ^ k
    var c = x[base + (l + 5) % 64]
    return a ^ (b >> uint64(3)) ^ (c << uint64(1))

def partial_cases(dev: Device) -> list[int] throws GpuError:
    """Reads and writes of part of a buffer, and indirect dispatches.

    dev: the device.
    returns: [the cases that gave the CPU's values, the cases].
    throws GpuError: a failed read or dispatch.
    """
    var ok = 0
    var cases = 0
    var xs: list[uint32] = []
    for j in range(1000):
        xs.append(uint32(j * 7919 % 100003))
    var b = u32_buffer(dev, xs)
    ok += same_u32("read_range: elements 123 to 199 of 1000", b.read_range(123, 77), xs[123:200])
    var last = b.read_range(999, 1)
    var empty = b.read_range(1000, 0)
    ok += same_u32("read_range: the last element, and none at the end", [last[0], uint32(len(empty))], [xs[999], uint32(0)])
    var refused = 0
    for r in [[-1, 2], [999, 2], [0, 1001], [5, -1]]:
        try:
            var bad = b.read_range(r[0], r[1])
        except GpuError:
            refused += 1
    ok += same_u32("read_range outside the buffer: a GpuError", [uint32(refused)], [uint32(4)])
    var hs: list[uint16] = []
    for j in range(8):
        hs.append(uint16(1000 + j))
    var hb: GpuBuffer[uint16] = gpu_buffer(dev, 8)
    hb.write(hs)
    var h3 = hb.read_range(3, 3)
    ok += same_u32("read_range of 2-byte elements from an odd element", [uint32(h3[0]), uint32(h3[1]), uint32(h3[2])], [uint32(1003), uint32(1004), uint32(1005)])
    var ws: list[uint64] = [uint64(1), uint64(18446744073709551615), uint64(4294967296), uint64(77)]
    var wb: GpuBuffer[uint64] = gpu_buffer(dev, 4)
    wb.write(ws)
    var w2 = wb.read_range(1, 2)
    ok += same_u32("read_range of uint64 elements", [uint32(w2[0] >> uint64(32)), uint32(w2[1] >> uint64(32)), uint32(w2[1] & uint64(4294967295))], [uint32(4294967295), uint32(1), uint32(0)])
    unsafe:
        var p: ptr[uint32] = alloc(10)
        b.read_range_into(p, 500, 10)
        var got: list[uint32] = []
        for j in range(10):
            got.append(p[j])
            p[j] = uint32(j + 1)
        ok += same_u32("read_range_into: elements 500 to 509", got, xs[500:510])
        b.write_range_from(p, 20, 10)
        p.free()
    var want = xs.clone()
    for j in range(10):
        want[20 + j] = uint32(j + 1)
    ok += same_u32("write_range_from: elements 20 to 29", b.read(), want)
    cases += 7
    # indirect dispatch: a kernel writes the workgroup counts, the next
    # dispatch reads them (200 items: 4 groups of 64 fill 256 of 300
    # words); counts of 0 run nothing
    var nb = u32_buffer(dev, [uint32(200)])
    var counts: GpuBuffer[uint32] = gpu_buffer(dev, 8)
    var fill: list[uint32] = []
    for j in range(300):
        fill.append(uint32(4294967295))
    var ob = u32_buffer(dev, fill)
    var kg = kernel(dev, k_groups__wgsl(), "k_groups")
    var kfill = kernel(dev, k_fill__wgsl(), "k_fill")
    var batch = dev.batch()
    batch.run(kg, [nb.arg(), counts.arg()], [], 1, 1, 1)
    batch.run_indirect(kfill, [ob.arg()], k_fill__params(uint32(5)), counts.arg(), 0)
    batch.run_indirect(kfill, [ob.arg()], k_fill__params(uint32(9)), counts.arg(), 16)
    batch.submit()
    var wantf: list[uint32] = []
    for j in range(300):
        wantf.append(uint32(3 * j + 5) if j < 256 else uint32(4294967295))
    ok += same_u32("run_indirect: workgroup counts a kernel wrote (4 groups, then none)", ob.read(), wantf)
    # across committed batches: the counts written by one batch, read by
    # the next
    var b1 = dev.batch()
    b1.run(kg, [nb.arg(), counts.arg()], [], 1, 1, 1)
    b1.commit()
    var b2 = dev.batch()
    b2.run_indirect(kfill, [ob.arg()], k_fill__params(uint32(1)), counts.arg(), 0)
    b2.submit()
    for j in range(256):
        wantf[j] = uint32(3 * j + 1)
    ok += same_u32("run_indirect: counts written by a committed batch", ob.read(), wantf)
    var bad_offset = ""
    try:
        batch.run_indirect(kfill, [ob.arg()], k_fill__params(uint32(1)), counts.arg(), 24)
    except GpuError as e:
        bad_offset = e.message()
    ok += same_u32("run_indirect: counts past the buffer's end, a GpuError", [uint32(1 if bad_offset != "" else 0)], [uint32(1)])
    cases += 3
    return [ok, cases]

def main() throws GpuError:
    """Run every case on the device and on the CPU.

    throws GpuError: no device, a kernel refused, a failed dispatch.
    """
    var dev = gpu()
    var ok = 0
    var cases = 0

    # range(lo, hi, step), the step read at run time
    var los: list[int32] = [
        0,
        10,
        0,
        10,
        -5,
        0,
        3,
        0,
        2147483640,
        -2147483648,
        2147483647,
        0,
        5,
        -2147483648,
    ]
    var his: list[int32] = [
        10,
        0,
        10,
        0,
        -20,
        10,
        3,
        1,
        2147483647,
        2147483647,
        -2147483648,
        10,
        -5,
        2147483647,
    ]
    var sts: list[int32] = [
        3,
        -3,
        -1,
        2,
        -4,
        0,
        1,
        7,
        5,
        1073741824,
        -2147483648,
        1,
        -1,
        2147483647,
    ]
    var lo = i32_buffer(dev, los)
    var hi = i32_buffer(dev, his)
    var st = i32_buffer(dev, sts)
    var so: GpuBuffer[int32] = gpu_buffer(dev, 3 * len(los))
    run(dev, k_steps__wgsl(), "k_steps", [lo.arg(), hi.arg(), st.arg(), so.arg()])
    var want: list[int32] = []
    for i in range(len(los)):
        want.extend(steps_cpu(los[i], his[i], sts[i]))
    ok += same_i32("range(lo, hi, step), the step at run time (positive, negative, zero, at int32's ends)", so.read(), want)
    cases += 1

    # the loop forms
    var ns: list[int32] = [0, 4, -3, 9, 1]
    var nb = i32_buffer(dev, ns)
    var lo2: GpuBuffer[int32] = gpu_buffer(dev, 5 * len(ns))
    run(dev, k_loops__wgsl(), "k_loops", [nb.arg(), lo2.arg()])
    want = []
    for v in ns:
        want.extend(loops_cpu(v))
    ok += same_i32("range with literal steps (3, -2), range(n), a `for var` assigned, a bound changed", lo2.read(), want)
    cases += 1

    # a barrier in a loop with a negative step
    var tile: list[float32] = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0]
    var ta = f32_buffer(dev, tile)
    var to: GpuBuffer[float32] = gpu_buffer(dev, 8)
    run(dev, k_barrier__wgsl(), "k_barrier", [ta.arg(), to.arg()])
    var tw: list[float32] = []
    for l in range(8):
        var acc = float32(0.0)
        for r in range(8 - 1, -1, -3):
            acc = acc + tile[r]
        tw.append(acc)
    ok += same_f32("a barrier in range(len(t) - 1, -1, -3), len of a Workgroup", to.read(), tw)
    cases += 1

    # `//` and `%`
    var da: list[int32] = [7, -7, 7, -7, 6, -6, 0, -2147483648, 2147483647, -1, 1, -2147483647]
    var db: list[int32] = [2, 2, -2, -2, 3, 3, 5, 2, -3, 7, -7, 2147483647]
    var ua: list[uint32] = [7, 0, 4000000000, 3, 4294967295, 10, 9, 1, 2, 3, 4, 5]
    var ub: list[uint32] = [2, 5, 3, 4000000000, 2, 10, 4, 1, 3, 3, 3, 3]
    var dab = i32_buffer(dev, da)
    var dbb = i32_buffer(dev, db)
    var uab = u32_buffer(dev, ua)
    var ubb = u32_buffer(dev, ub)
    var dio: GpuBuffer[int32] = gpu_buffer(dev, 5 * len(da))
    var duo: GpuBuffer[uint32] = gpu_buffer(dev, 2 * len(da))
    run(
        dev,
        k_div__wgsl(),
        "k_div",
        [dab.arg(), dbb.arg(), uab.arg(), ubb.arg(), dio.arg(), duo.arg()],
    )
    var dw: list[int32] = []
    var duw: list[uint32] = []
    for i in range(len(da)):
        dw.append(da[i] // db[i])
        dw.append(da[i] % db[i])
        dw.append(int32(int(da[i]) // 4))
        dw.append(int32(int(da[i]) // -3))
        dw.append(int32(int(da[i]) % -3))
        duw.append(ua[i] // ub[i])
        duw.append(ua[i] % ub[i])
    ok += same_i32("// and % of int32 and int, negative operands", dio.read(), dw)
    ok += same_u32("// and % of uint32", duo.read(), duw)
    cases += 2

    # `**` with a literal exponent
    var px: list[float32] = [-2.0, -1.1, -0.75, 0.0, 0.1, 1.0, -3.3, 123.456]
    var ps: list[int32] = [-2, 2, 1, -1, 0, 3, -3, 1]
    var pn: list[int32] = [-3, 7, -1290, 0, 1, -1, 1290, 2]
    var pu: list[uint32] = [0, 7, 65535, 3, 1, 2, 100, 4]
    var pxb = f32_buffer(dev, px)
    var psb = i32_buffer(dev, ps)
    var pnb = i32_buffer(dev, pn)
    var pub = u32_buffer(dev, pu)
    var pfo: GpuBuffer[float32] = gpu_buffer(dev, 4 * len(px))
    var pio: GpuBuffer[int32] = gpu_buffer(dev, 4 * len(px))
    var puo: GpuBuffer[uint32] = gpu_buffer(dev, 2 * len(px))
    run(
        dev,
        k_pow__wgsl(),
        "k_pow",
        [pxb.arg(), psb.arg(), pnb.arg(), pub.arg(), pfo.arg(), pio.arg(), puo.arg()],
    )
    var pfw: list[float32] = []
    var piw: list[int32] = []
    var puw: list[uint32] = []
    for i in range(len(px)):
        pfw.append(px[i] ** 2)
        pfw.append(px[i] ** 0)
        pfw.append(px[i] ** 1)
        pfw.append(px[i] ** 2.0)
        piw.append(pn[i] ** 3)
        piw.append(pn[i] ** 0)
        var m = int(pn[i])
        piw.append(int32(m ** 2))
        piw.append(ps[i] ** 16)
        puw.append(pu[i] ** 2)
        puw.append(pu[i] ** 0)
    ok += same_f32("** of float32, negative bases, exponents 0 to 2", pfo.read(), pfw)
    ok += same_i32("** of int32 and int, negative bases, exponents 0 to 16", pio.read(), piw)
    ok += same_u32("** of uint32", puo.read(), puw)
    cases += 3

    # module-level constants, std.math's constants
    var cx: list[float32] = [0.0, 1.0, -2.5, 3.0, 0.125]
    var cxb = f32_buffer(dev, cx)
    var cfo: GpuBuffer[float32] = gpu_buffer(dev, 4 * len(cx))
    var cio: GpuBuffer[int32] = gpu_buffer(dev, 3 * len(cx))
    var cuo: GpuBuffer[uint32] = gpu_buffer(dev, len(cx))
    run(dev, k_consts__wgsl(), "k_consts", [cxb.arg(), cfo.arg(), cio.arg(), cuo.arg()])
    var cfw: list[float32] = []
    var ciw: list[int32] = []
    var cuw: list[uint32] = []
    for i in range(len(cx)):
        cfw.append(cx[i] * K + float32(EPS))
        cfw.append(float32(pi) * cx[i])
        cfw.append(float32(e) * cx[i])
        cfw.append(float32(tau) - cx[i])
        ciw.append(int32(N + M * i))
        ciw.append(int32(NEG // 2 + NEG % 3))
        ciw.append(int32(1 if FLAG else 0))
        cuw.append(U + uint32(i))
    ok += same_f32("constants: float, float32, pi, e, tau", cfo.read(), cfw)
    ok += same_i32("constants: int, built from another, negative, bool", cio.read(), ciw)
    ok += same_u32("constants: uint32", cuo.read(), cuw)
    cases += 3

    # shifts, `not` of a number, the literals at the ends
    var bn: list[int32] = [0, 5, -1290, 12, -1, 268435455]
    var bs: list[int32] = [0, 1, 4, 31, 2, 30]
    var bx: list[float32] = [1.0, -3.0, 0.5, 100.0, 7.0, 0.0]
    var bnb = i32_buffer(dev, bn)
    var bsb = i32_buffer(dev, bs)
    var bxb = f32_buffer(dev, bx)
    var bio: GpuBuffer[int32] = gpu_buffer(dev, 6 * len(bn))
    var buo: GpuBuffer[uint32] = gpu_buffer(dev, len(bn))
    var bfo: GpuBuffer[float32] = gpu_buffer(dev, 2 * len(bn))
    run(
        dev,
        k_bits__wgsl(),
        "k_bits",
        [bnb.arg(), bsb.arg(), bxb.arg(), bio.arg(), buo.arg(), bfo.arg()],
    )
    var biw: list[int32] = []
    var buw: list[uint32] = []
    var bfw: list[float32] = []
    for i in range(len(bn)):
        biw.append(bn[i] << 3)
        biw.append(bn[i] >> 1)
        biw.append(int32(int(bn[i]) >> int(bs[i])))
        biw.append(int32(int(bn[i]) << SHIFT))
        var t = 0
        if not bn[i]:
            t += 1
        # (the chain written out: the compiled CPU code has none of int32)
        if not (0 < bn[i] and bn[i] < 10):
            t += 10
        biw.append(int32(t))
        biw.append(int32(-2147483648) + int32(2147483647) * int32(i % 2))
        buw.append(uint32(3000000000) + uint32(i))
        bfw.append(bx[i] * float32(0.1))
        bfw.append(float32(1e-7) + float32(i))
    ok += same_i32("shifts, not of an int32, a negated chain, int32's ends", bio.read(), biw)
    ok += same_u32("uint32 literal beyond int32", buo.read(), buw)
    ok += same_f32("float literals rounded to float32", bfo.read(), bfw)
    cases += 3

    # `%` at the ends of int32 and uint32
    var ma: list[int32] = [
        -2147483648,
        -2147483648,
        -2147483648,
        2147483647,
        2147483647,
        5,
        -5,
        5,
        -5,
        7,
        -7,
        -2147483648,
        2147483647,
        0,
    ]
    var mb: list[int32] = [
        -1,
        1,
        2147483647,
        -1,
        1,
        2147483647,
        -2147483647,
        -2147483648,
        2147483647,
        -1,
        1,
        -2147483648,
        -2147483648,
        -2147483648,
    ]
    var mua: list[uint32] = [
        100000000,
        4294967295,
        4294967295,
        7,
        0,
        4200000000,
        3,
        4294967294,
        2147483648,
        1,
        9,
        4000000000,
        5,
        6,
    ]
    var mub: list[uint32] = [
        4200000000,
        4294967294,
        1,
        4294967295,
        4294967295,
        4200000000,
        4000000000,
        4294967295,
        2147483649,
        1,
        4,
        3,
        2147483648,
        4294967295,
    ]
    var mab = i32_buffer(dev, ma)
    var mbb = i32_buffer(dev, mb)
    var muab = u32_buffer(dev, mua)
    var mubb = u32_buffer(dev, mub)
    var mio: GpuBuffer[int32] = gpu_buffer(dev, 2 * len(ma))
    var muo: GpuBuffer[uint32] = gpu_buffer(dev, len(ma))
    run(
        dev,
        k_mod__wgsl(),
        "k_mod",
        [mab.arg(), mbb.arg(), muab.arg(), mubb.arg(), mio.arg(), muo.arg()],
    )
    var miw: list[int32] = []
    var muw: list[uint32] = []
    for i in range(len(ma)):
        miw.append(ma[i] % mb[i])
        miw.append(int32(int(ma[i]) % int(mb[i])))
        muw.append(mua[i] % mub[i])
    ok += same_i32("% of int32 and int at the ends (divisors 1, -1, operands near 2^31)", mio.read(), miw)
    ok += same_u32("% of uint32 at the ends (divisors beyond 2^31)", muo.read(), muw)
    cases += 2

    # augmented assignments to a buffer's elements
    var ga: list[int32] = [0, 1, -1, 7, -7, 1000, -1000, 9999, -9999, 123, -456, 31]
    var gf: list[float32] = []
    var gu: list[uint32] = []
    for i in range(len(ga)):
        gf.append(float32(i) * float32(0.25) - float32(1.0))
        gu.append(uint32(i * 83))
    var gab = i32_buffer(dev, ga)
    var gfb = f32_buffer(dev, gf)
    var gub = u32_buffer(dev, gu)
    run(dev, k_aug__wgsl(), "k_aug", [gab.arg(), gfb.arg(), gub.arg()])
    var gaw: list[int32] = []
    var gfw: list[float32] = []
    var guw: list[uint32] = []
    for i in range(len(ga)):
        var x = ga[i]
        x += int32(7)
        x -= int32(2)
        x *= int32(3)
        x //= int32(4)
        x %= int32(1000)
        x >>= 1
        x ^= int32(21845)
        x |= int32(256)
        x &= int32(65535)
        gaw.append(x)
        var y = gf[i]
        y += float32(0.5)
        y *= float32(1.5)
        y -= float32(0.25)
        y /= float32(2.0)
        gfw.append(y)
        var z = gu[i]
        z += uint32(4000000000)
        z >>= 3
        z <<= 2
        guw.append(z)
    ok += same_i32("augmented assignments to an int32 buffer's elements", gab.read(), gaw)
    ok += same_f32("augmented assignments to a float32 buffer's elements", gfb.read(), gfw)
    ok += same_u32("augmented assignments to a uint32 buffer's elements", gub.read(), guw)
    cases += 3

    # by zero, and int32's least value by -1: the CPU stops; a kernel gives
    # the dividend for `/` and `//`, 0 for `%` (and int32's least value
    # % -1 is 0, the CPU's value), a float's IEEE value (the CPU's)
    var za: list[int32] = [7, -7, 0, -2147483648, 2147483647, -2147483648]
    var zb: list[int32] = [0, 0, 0, 0, 0, -1]
    var zua: list[uint32] = [7, 0, 4294967295, 1, 2, 3]
    var zub: list[uint32] = [0, 0, 0, 0, 0, 0]
    var zx: list[float32] = [1.0, -1.0, 0.0, -0.0, 1.0, 1e30]
    var zy: list[float32] = [0.0, 0.0, 0.0, 0.0, -0.0, 1e-30]
    var zab = i32_buffer(dev, za)
    var zbb = i32_buffer(dev, zb)
    var zuab = u32_buffer(dev, zua)
    var zubb = u32_buffer(dev, zub)
    var zxb = f32_buffer(dev, zx)
    var zyb = f32_buffer(dev, zy)
    var zio: GpuBuffer[int32] = gpu_buffer(dev, 3 * len(za))
    var zuo: GpuBuffer[uint32] = gpu_buffer(dev, 3 * len(za))
    var zfo: GpuBuffer[float32] = gpu_buffer(dev, len(za))
    run(
        dev,
        k_zero__wgsl(),
        "k_zero",
        [
            zab.arg(),
            zbb.arg(),
            zuab.arg(),
            zubb.arg(),
            zxb.arg(),
            zyb.arg(),
            zio.arg(),
            zuo.arg(),
            zfo.arg(),
        ],
    )
    var ziw: list[int32] = []
    var zuw: list[uint32] = []
    var zfw: list[float32] = []
    for i in range(len(za)):
        ziw.append(za[i])
        ziw.append(za[i])
        ziw.append(int32(0))
        zuw.append(zua[i])
        zuw.append(zua[i])
        zuw.append(uint32(0))
        zfw.append(zx[i] / zy[i])
    ok += same_i32("int32 / // % by zero and least / -1: the dividend, the dividend, 0", zio.read(), ziw)
    ok += same_u32("uint32 / // % by zero: the dividend, the dividend, 0", zuo.read(), zuw)
    ok += same_f32("float32 / by zero: the CPU's infinities and NaN", zfo.read(), zfw)
    cases += 3

    # a float's ** with an integer exponent, literal and read at run time:
    # the CPU's same squarings in float32, bit for bit (a literal one to
    # 100, one read at run time to 300); a literal 255 or 300, and the
    # reciprocal of a negative exponent, within 4 units in the last place
    # (Metal reorders a long product; the reciprocal is the device's
    # division)
    var fx: list[float32] = [-1.5, 1.1, -0.9, 0.5, -2.0, 1.01, -1.0, 0.0, 3.0, -0.99]
    var lits = [3, 5, 7, 16, 100, 255, 300, -1, -3, -100]
    var fe: list[int32] = []
    for k in lits:
        fe.append(int32(k))
    var fxb = f32_buffer(dev, fx)
    var feb = i32_buffer(dev, fe)
    var fpo: GpuBuffer[float32] = gpu_buffer(dev, 20 * len(fx))
    run(dev, k_fpow__wgsl(), "k_fpow", [fxb.arg(), feb.arg(), fpo.arg()])
    var fp = fpo.read()
    var exact_g: list[float32] = []
    var exact_c: list[float32] = []
    var lit_g: list[float32] = []
    var loop_g: list[float32] = []
    var near = 1
    for i in range(len(fx)):
        for j in range(10):
            var c = squarings(fx[i], lits[j])
            var g_lit = fp[20 * i + j]
            var g_loop = fp[20 * i + 10 + j]
            if lits[j] > 0 and lits[j] <= 100:
                exact_g.append(g_lit)
                exact_c.append(c)
            if lits[j] > 0:
                exact_g.append(g_loop)
                exact_c.append(c)
            if lits[j] <= 100:
                lit_g.append(g_lit)
                loop_g.append(g_loop)
            if lits[j] > 100 or lits[j] < 0:
                if not within(g_lit, c, 4.0) or not within(g_loop, c, 4.0):
                    print(
                        "float ** an integer: index",
                        i,
                        fx[i],
                        "**",
                        lits[j],
                        "GPU",
                        g_lit,
                        g_loop,
                        "CPU",
                        c,
                    )
                    near = 0
    ok += same_f32("float ** an integer, literal (to 100) or read at run time (to 300): the CPU's same squarings", exact_g, exact_c)
    ok += same_f32("float ** an integer, the literal form and the loop (3 to 100, -1, -3, -100): the same bits", lit_g, loop_g)
    if near == 1:
        print(
            "float ** an integer, a literal 255 or 300, a negative one: within 4 units in the last place: ok",
        )
    ok += near
    cases += 3

    # a float's ** with a float exponent: WGSL's pow, the CPU's answers
    # where the devices differ (exactly), the rest within 128 units in the
    # last place (relative 2^-16)
    var z = float32(0.0)
    var nan = z / z
    var px3: list[float32] = [
        z,
        -z,
        nan,
        -2.0,
        -2.0,
        -0.0,
        -0.0,
        z,
        z,
        -0.0,
        -0.0,
        -0.0,
        z,
        float32(1.0),
        float32(1e-20),
        -1.5,
        -2.0,
        -2.0,
        2.0,
        3.0,
        10.0,
        1.1,
        0.5,
        7.0,
        100.0,
    ]
    var py3: list[float32] = [
        z,
        z,
        z,
        0.5,
        -2.5,
        3.0,
        2.0,
        3.0,
        -1.0,
        -1.0,
        -2.0,
        -0.5,
        2.5,
        nan,
        2.0,
        5.0,
        2.0,
        -3.0,
        0.5,
        3.0,
        -1.5,
        100.0,
        2.5,
        float32(1.0) / float32(3.0),
        0.25,
    ]
    var exact = 15
    var p3x = f32_buffer(dev, px3)
    var p3y = f32_buffer(dev, py3)
    var p3o: GpuBuffer[float32] = gpu_buffer(dev, len(px3))
    run(dev, k_fpowf__wgsl(), "k_fpowf", [p3x.arg(), p3y.arg(), p3o.arg()])
    var p3 = p3o.read()
    var settled = 1
    var close = 1
    for i in range(len(px3)):
        var c = px3[i] ** py3[i]
        if i == 14:
            # below float32's normal range: a kernel's pow gives 0.0
            c = float32(0.0)
        if i < exact and not bits_equal(p3[i], c):
            print("float ** float, settled: index", i, px3[i], "**", py3[i], "GPU", p3[i], "CPU", c)
            settled = 0
        if i >= exact and not within(p3[i], c, 128.0):
            print("float ** float, pow: index", i, px3[i], "**", py3[i], "GPU", p3[i], "CPU", c)
            close = 0
    if settled == 1:
        print(
            "float32 ** float32, settled (zero exponent and base, negative base, base 1, below normal): the CPU's values: ok",
        )
    if close == 1:
        print(
            "float32 ** float32 by pow (positive and negative bases): within 128 units in the last place: ok",
        )
    ok += settled + close
    cases += 2

    # scalar parameters of each type, between the buffers
    var sa: list[int32] = [0, 1, -2, 7, 100, -715827882]
    var sab = i32_buffer(dev, sa)
    var sio: GpuBuffer[int32] = gpu_buffer(dev, 3 * len(sa))
    var suo: GpuBuffer[uint32] = gpu_buffer(dev, 2 * len(sa))
    var sfo: GpuBuffer[float32] = gpu_buffer(dev, 2 * len(sa))
    var words = k_scalars__params(
        -7,
        0.1,
        uint32(3000000000),
        true,
        float32(2.75),
        int32(-3),
        false,
    )
    run(dev, k_scalars__wgsl(), "k_scalars", [sab.arg(), sio.arg(), suo.arg(), sfo.arg()], words)
    var siw: list[int32] = []
    var suw: list[uint32] = []
    var sfw: list[float32] = []
    for i in range(len(sa)):
        siw.append(int32(-7) + sa[i])
        siw.append(int32(-3) * sa[i])
        siw.append(int32(1))
        suw.append(uint32(3000000000) + uint32(i))
        suw.append(uint32(3000000000) >> 1)
        sfw.append(float32(0.1) * float32(sa[i]))
        sfw.append(float32(2.75) + float32(0.1))
    ok += same_i32("scalars: a negative int, an int32, both bools", sio.read(), siw)
    ok += same_u32("scalars: a uint32 beyond 2^31", suo.read(), suw)
    ok += same_f32("scalars: a float rounded to float32, a float32", sfo.read(), sfw)
    cases += 3

    # a `var` scalar, a rebound one, an int scalar as bound, step, divisor
    # and index; `dispatch` with the words
    var ra: list[int32] = [-7, 5, 13, -20, 0, 100]
    var rab = i32_buffer(dev, ra)
    var rob: GpuBuffer[int32] = gpu_buffer(dev, 6 * len(ra))
    var rk = kernel(dev, k_rebind__wgsl(), "k_rebind")
    var rbufs = [rab, rob]
    dispatch(rk, rbufs, 1, 1, 1, k_rebind__params(-5, 3))
    var rw: list[int32] = []
    for i in range(len(ra)):
        rw.extend(rebind_cpu(ra, i, -5, 3))
    ok += same_i32("a var scalar assigned, a scalar rebound, as bound, step, divisor, index; dispatch's words", rbufs[1].read(), rw)
    cases += 1

    # kernel functions
    var fa: list[int32] = [-3, 0, 4, 51, -60, 2]
    var fx3: list[float32] = [1.5, -2.25, 0.5, 3.0, 0.0, -1.0]
    var fab = i32_buffer(dev, fa)
    var fxb3 = f32_buffer(dev, fx3)
    var fio: GpuBuffer[int32] = gpu_buffer(dev, 4 * len(fa))
    var ffo: GpuBuffer[float32] = gpu_buffer(dev, 6 * len(fa))
    run(dev, k_fns__wgsl(), "k_fns", [fab.arg(), fxb3.arg(), fio.arg(), ffo.arg()])
    var fiw: list[int32] = []
    var ffw: list[float32] = []
    for i in range(len(fa)):
        var v = int(fa[i])
        fiw.append(int32(sign_cpu(v)))
        var mag = sign_cpu(v) * v - 50
        fiw.append(int32(sign_cpu(mag) * mag))
        fiw.append(int32(i if v > 0 else v))
        fiw.append(int32(v))
        ffw.append(poly_cpu(fx3[i], 4))
        ffw.append(poly_cpu(float32(2), 3))
        ffw.append(fx3[i] * K + float32(EPS))
        var lanes: list[float32] = [fx3[i], 1.0, -2.0, float32(i)]
        var wsum = float32(0.0)
        for l in lanes:
            wsum = wsum + (l * float32(0.5) + l)
        ffw.append(fx3[i] * float32(0.5) + fx3[i])
        ffw.append(wsum)
        ffw.append(fx3[i] + (float32(3) - fx3[i]) * float32(0.25) * float32(1.0))
    ok += same_i32("kernel functions: early returns, a call in a call, a keyword and a default", fio.read(), fiw)
    ok += same_f32("kernel functions: a loop, literals, constants, simd, one imported", ffo.read(), ffw)
    var f2o: GpuBuffer[int32] = gpu_buffer(dev, len(fa))
    run(dev, k_fns2__wgsl(), "k_fns2", [fab.arg(), f2o.arg()])
    var f2w: list[int32] = []
    for i in range(len(fa)):
        f2w.append(int32(sign_cpu(int(fa[i])) * 10 + sign_cpu(i - 2)))
    ok += same_i32("a kernel function two kernels call", f2o.read(), f2w)
    cases += 3

    # atomics: the book's counter, 256 floats 0.0 to 255.0 above 10.0
    var cx2: list[float32] = []
    for v in range(256):
        cx2.append(float32(v))
    var cxb3 = f32_buffer(dev, cx2)
    var cnt = u32_buffer(dev, [uint32(0)])
    run_groups(
        dev,
        count__wgsl(),
        "count",
        [cxb3.arg(), cnt.arg()],
        count__params(float32(10.0)),
        4,
    )
    var above = 0
    for v in cx2:
        if v > float32(10.0):
            above += 1
    ok += same_u32("atomics: the values above a limit counted in one word (245)", cnt.read(), [uint32(above)])
    cases += 1

    # a histogram, signed bins, tickets: 1000 invocations on few words
    var hv: list[uint32] = []
    var seed = 7
    for j in range(1000):
        seed = lcg(seed)
        hv.append(uint32(seed % 1048576))
    var hvb = u32_buffer(dev, hv)
    var zeros16: list[uint32] = []
    for j in range(16):
        zeros16.append(uint32(0))
    var hb = u32_buffer(dev, zeros16)
    var sb = i32_buffer(
        dev,
        [int32(0), int32(0), int32(0), int32(0), int32(0), int32(0), int32(0), int32(0)],
    )
    var tb: GpuBuffer[uint32] = gpu_buffer(dev, 1000)
    var tc = u32_buffer(dev, [uint32(0)])
    run_groups(
        dev,
        k_histogram__wgsl(),
        "k_histogram",
        [hvb.arg(), hb.arg(), sb.arg(), tb.arg(), tc.arg()],
        [],
        16,
    )
    var hw: list[uint32] = []
    var sw: list[int32] = []
    var hcount: list[int] = []
    var scount: list[int] = []
    for j in range(16):
        hcount.append(0)
    for j in range(8):
        scount.append(0)
    for v in hv:
        hcount[int(v) % 16] += 1
        scount[int(v) // 16 % 8] -= int(v)
    for c in hcount:
        hw.append(uint32(c))
    for c in scount:
        sw.append(int32(c))
    ok += same_u32("atomics: a histogram of 1000 values in 16 bins (add)", hb.read(), hw)
    ok += same_i32("atomics: values subtracted from 8 signed bins (sub)", sb.read(), sw)
    var tickets: list[int] = []
    var order: list[int] = []
    for t in tb.read():
        tickets.append(int(t))
    for j in range(1000):
        order.append(j)
    order.append(1000)
    tickets.append(int(tc.read()[0]))
    ok += same_set("atomics: add's value before, a ticket each (0 to 999 once, then 1000)", tickets, order)
    cases += 3

    # max and min (int32 of both signs, uint32 beyond 2^31), bit operations
    var ma2: list[int32] = [int32(-5), int32(7), int32(-2147483647), int32(2147483646)]
    var mu: list[uint32] = [uint32(3000000000), uint32(5), uint32(4294967294), uint32(1)]
    seed = 11
    while len(ma2) < 128:
        seed = lcg(seed)
        ma2.append(wrap32(seed * 2 - 2147483648))
        seed = lcg(seed)
        mu.append(uint32(seed * 2 + 1))
    var mab2 = i32_buffer(dev, ma2)
    var mub2 = u32_buffer(dev, mu)
    var mm = i32_buffer(dev, [int32(-2147483648), int32(2147483647)])
    var mum = u32_buffer(dev, [uint32(0), uint32(4294967295)])
    var ones: list[uint32] = []
    for j in range(9):
        ones.append(uint32(0) if j < 4 or j == 8 else uint32(4294967295))
    var mbits = u32_buffer(dev, ones)
    run_groups(
        dev,
        k_minmax__wgsl(),
        "k_minmax",
        [mab2.arg(), mub2.arg(), mm.arg(), mum.arg(), mbits.arg()],
        [],
        2,
    )
    var imax = ma2[0]
    var imin = ma2[0]
    var umax = mu[0]
    var umin = mu[0]
    var fold = 0
    for j in range(128):
        imax = ma2[j] if ma2[j] > imax else imax
        imin = ma2[j] if ma2[j] < imin else imin
        umax = mu[j] if mu[j] > umax else umax
        umin = mu[j] if mu[j] < umin else umin
        fold = fold ^ int(mu[j])
    ok += same_i32("atomics: max and min of int32 values of both signs", mm.read(), [imax, imin])
    ok += same_u32("atomics: max and min of uint32 values beyond 2^31 (unsigned)", mum.read(), [umax, umin])
    var bw: list[uint32] = []
    for j in range(9):
        bw.append(uint32(4294967295) if j < 4 else (uint32(2863311530) if j < 8 else uint32(fold)))
    ok += same_u32("atomics: bit_or a bit each, bit_and clearing the even ones, bit_xor of every value", mbits.read(), bw)
    cases += 3

    # exchange: the values before and the last, a permutation
    var xw = i32_buffer(dev, [int32(12345)])
    var xo: GpuBuffer[int32] = gpu_buffer(dev, 100)
    run_groups(
        dev,
        k_exchange__wgsl(),
        "k_exchange",
        [xw.arg(), xo.arg()],
        k_exchange__params(100),
        2,
    )
    var got: list[int] = []
    for v in xo.read():
        got.append(int(v))
    got.append(int(xw.read()[0]))
    var put: list[int] = [12345]
    for j in range(100):
        put.append(j - 100)
    ok += same_set("atomics: exchange's values before and the word's last: the values stored, once each", got, put)
    cases += 1

    # a float32 sum by compare_exchange: integers (every partial sum exact,
    # in any order: the CPU's sum exactly), then any values, within the
    # bound of a sum in any order, (n - 1) 2^-24 times the sum of the
    # magnitudes
    var fx2: list[float32] = []
    for j in range(256):
        fx2.append(float32((j * 37) % 1000 - 500))
    for j in range(256):
        fx2.append(float32(0.1) * float32(j % 17) - float32(0.37) + float32(j) * float32(0.001))
    var fxb2 = f32_buffer(dev, fx2)
    var fsb = u32_buffer(dev, [uint32(0), uint32(0)])
    run_groups(dev, k_fsum__wgsl(), "k_fsum", [fxb2.arg(), fsb.arg()], k_fsum__params(256), 8)
    var fsums = fsb.read()
    var exact2 = 0.0
    var any = 0.0
    var mag = 0.0
    for j in range(256):
        exact2 += float(fx2[j])
        any += float(fx2[256 + j])
        mag += float(fx2[256 + j]) if fx2[256 + j] > float32(0.0) else -float(fx2[256 + j])
    ok += same_f32("atomics: a float32 sum by compare_exchange on its bits, of integers (exact in any order)", [f32_from_bits(fsums[0])], [float32(exact2)])
    var dev_any = float(f32_from_bits(fsums[1]))
    var bound = 255.0 * mag / 16777216.0
    var err = dev_any - any if dev_any > any else any - dev_any
    if err <= bound:
        print(
            "atomics: a float32 sum by compare_exchange of any values, within (n - 1) 2^-24 of the magnitudes: ok",
        )
        ok += 1
    else:
        print(
            "atomics: a float32 sum by compare_exchange: GPU",
            dev_any,
            "CPU",
            any,
            "beyond",
            bound,
        )
    cases += 2

    # store, load, a failing and a looped compare_exchange, len, and add and
    # sub at the ends of the types (they wrap: the CPU's Atomic stops)
    var ce = i32_buffer(dev, [int32(0), int32(2147483647), int32(-2147483648), int32(0)])
    var cue = u32_buffer(dev, [uint32(4000000000), uint32(1)])
    var ceo: GpuBuffer[int32] = gpu_buffer(dev, 8)
    var cueo: GpuBuffer[uint32] = gpu_buffer(dev, 4)
    run(dev, k_atomic_ends__wgsl(), "k_atomic_ends", [ce.arg(), cue.arg(), ceo.arg(), cueo.arg()])
    var cew: list[int32] = [
        int32(0),
        int32(3),
        int32(-8),
        int32(4),
        int32(2147483647),
        int32(2147483647).wrapping_add(int32(1)),
        int32(-2147483648),
        int32(-2147483648).wrapping_sub(int32(1)),
    ]
    var cuew: list[uint32] = [
        uint32(4000000000),
        uint32(4000000000).wrapping_add(uint32(500000000)),
        uint32(1),
        uint32(1).wrapping_sub(uint32(2)),
    ]
    ok += same_i32("atomics: store, load, compare_exchange (false, then looped), len, add and sub wrapping at int32's ends", ceo.read(), cew)
    ok += same_u32("atomics: add and sub wrapping at uint32's ends", cueo.read(), cuew)
    cases += 2

    # subgroups: every function, over the subgroups the device forms
    var sgx: list[int32] = []
    var sgf: list[float32] = []
    seed = 5
    for j in range(128):
        seed = lcg(seed)
        sgx.append(int32(seed % 111 - 40))
        sgf.append(float32(seed % 2001 - 1000))
    var sgcase = "subgroups: each function over subgroups the device forms (the ballot's bits, the prefixes, the shuffles, the elected total)"
    if on_device(dev, k_subgroups__wgsl(), "k_subgroups", sgcase):
        var sgxb = i32_buffer(dev, sgx)
        var sgfb = f32_buffer(dev, sgf)
        var sgo: GpuBuffer[int32] = gpu_buffer(dev, 22 * 128)
        var sgb: GpuBuffer[uint32] = gpu_buffer(dev, 4 * 128)
        var sgfo: GpuBuffer[float32] = gpu_buffer(dev, 3 * 128)
        var sgt = i32_buffer(dev, [int32(0)])
        run_groups(
            dev,
            k_subgroups__wgsl(),
            "k_subgroups",
            [sgxb.arg(), sgfb.arg(), sgo.arg(), sgb.arg(), sgfo.arg(), sgt.arg()],
            [],
            2,
        )
        ok += subgroups_cpu(sgx, sgf, sgo.read(), sgb.read(), sgfo.read(), sgt.read()[0])
        cases += 1

    # f32_bits; uint32 of a negative int32, int32 of a uint32 beyond 2^31
    var cxs: list[float32] = [
        float32(0.0),
        float32(-0.0),
        float32(1.0),
        float32(-2.5),
        float32(3.4028234663852886e38),
        float32(1.401298464324817e-45),
        float32(1e300),
        float32(-1e300),
        f32_from_bits(uint32(2143289344)),
        float32(0.1),
    ]
    var cys: list[float32] = [
        float32(1.5),
        float32(-3.25),
        float32(0.1),
        float32(1.1754943508222875e-38),
        float32(1.7014118346046923e38),
        float32(-7.0),
        float32(123456.789),
        float32(2.0),
        float32(-0.001),
        float32(65504.0),
    ]
    var cas: list[int32] = [
        int32(-1),
        int32(-7),
        int32(-2147483648),
        int32(2147483647),
        int32(0),
        int32(16777217),
        int32(-16777219),
        int32(123456789),
        int32(5),
        int32(-1000000001),
    ]
    var cus: list[uint32] = [
        uint32(2147483648),
        uint32(3000000000),
        uint32(4294967295),
        uint32(0),
        uint32(2147483647),
        uint32(1),
        uint32(4294967289),
        uint32(2147483649),
        uint32(77),
        uint32(4000000000),
    ]
    var cxb2 = f32_buffer(dev, cxs)
    var cyb = f32_buffer(dev, cys)
    var cab = i32_buffer(dev, cas)
    var cub = u32_buffer(dev, cus)
    var co: GpuBuffer[uint32] = gpu_buffer(dev, 5 * len(cxs))
    var cio2: GpuBuffer[int32] = gpu_buffer(dev, len(cxs))
    run(
        dev,
        k_casts__wgsl(),
        "k_casts",
        [cxb2.arg(), cyb.arg(), cab.arg(), cub.arg(), co.arg(), cio2.arg()],
    )
    var cw: list[uint32] = []
    var ciw2: list[int32] = []
    for j in range(len(cxs)):
        cw.append(f32_bits(float(cxs[j])))
        cw.append(f32_bits(-float(cys[j])))
        cw.append(f32_bits(float(cys[j] * float32(2.0))))
        cw.append(f32_bits(float(int(cas[j]))))
        cw.append(uint32(int(cas[j]) & 4294967295))
        ciw2.append(wrap32(int(cus[j])))
    ok += same_u32("casts: f32_bits of float32 values (the ends, a subnormal, the infinities, NaN), computed ones, a kernel's float; uint32 of a negative int32", co.read(), cw)
    ok += same_i32("casts: int32 of a uint32 beyond 2^31 (the same 32 bits)", cio2.read(), ciw2)
    cases += 2

    # int32 and uint32 of floats: truncated; beyond the range (where the
    # CPU stops) the type's end at its float32 nearest inside it
    var fis: list[float32] = [
        float32(2.75),
        float32(-2.75),
        float32(-0.5),
        float32(5e9),
        float32(-1e10),
        float32(2147483520.0),
        float32(4294967040.0),
        float32(1e20),
        float32(-2.5),
        float32(3e9),
        float32(1e300),
        float32(-1e300),
    ]
    var fib = f32_buffer(dev, fis)
    var fio2: GpuBuffer[int32] = gpu_buffer(dev, len(fis))
    var fiu: GpuBuffer[uint32] = gpu_buffer(dev, len(fis))
    run(dev, k_float_ints__wgsl(), "k_float_ints", [fib.arg(), fio2.arg(), fiu.arg()])
    var fiw2: list[int32] = []
    var fuw: list[uint32] = []
    for v in fis:
        var t = float(v)
        fiw2.append(
            int32(-2147483648) if t <= -2147483648.0 else (int32(2147483520) if t >= 2147483520.0 else int32(int(t))),
        )
        fuw.append(
            uint32(0) if t <= 0.0 else (uint32(4294967040) if t >= 4294967040.0 else uint32(int(t))),
        )
    ok += same_i32("casts: int32 of floats, truncated, held within int32 beyond it", fio2.read(), fiw2)
    ok += same_u32("casts: uint32 of floats, truncated, held within uint32 beyond it", fiu.read(), fuw)
    cases += 2

    # uint64: two dispatches, shift counts 0 to 63 then 64 to 127
    var uw: list[uint64] = [
        uint64(0),
        uint64(1),
        uint64(18446744073709551615),
        uint64(9223372036854775808),
        uint64(4294967296),
        uint64(4294967295),
        uint64(9223372586610589697),
        uint64(12345678901234567890),
    ]
    var uv: list[uint64] = [
        uint64(5),
        uint64(0),
        uint64(18446744073709551615),
        uint64(9223372036854775807),
        uint64(4294967297),
        uint64(1),
        uint64(3),
        uint64(12345678901234567890),
    ]
    var useed = 99
    while len(uw) < 64:
        useed = lcg(useed)
        var hi2 = useed
        useed = lcg(useed)
        uw.append((uint64(hi2) << 33) ^ uint64(useed))
        useed = lcg(useed)
        uv.append(uint64(useed) << (useed % 40))
    var us = uint64(81985529216486895)
    var uk = uint64(2654435761)
    var u64case = "uint64: a kernel function, a scalar beyond 2^32, // and %, shifts, comparisons, conversions"
    if on_device(dev, k_u64__wgsl(), "k_u64", u64case):
        var uwb = u64_buffer(dev, uw)
        var uvb = u64_buffer(dev, uv)
        for shift in [0, 64]:
            var uo: GpuBuffer[uint64] = gpu_buffer(dev, 16 * 64)
            var ub2: GpuBuffer[uint32] = gpu_buffer(dev, 8 * 64)
            run(
                dev,
                k_u64__wgsl(),
                "k_u64",
                [uwb.arg(), uvb.arg(), uo.arg(), ub2.arg()],
                k_u64__params(us, uk, shift),
            )
            var want64: list[uint64] = []
            var want32: list[uint32] = []
            for j in range(64):
                want64.extend(u64_cpu(uw[j], uv[j], us, uk, shift, j))
                want32.extend(u64_flags_cpu(uw[j], uv[j]))
            var tag = " (shift counts " + str(shift) + " to " + str(shift + 63) + ")"
            ok += same_u64(u64case + tag, uo.read(), want64)
            ok += same_u32("uint64: comparisons, the narrowing conversions, float32 of a uint64 rounded once" + tag, ub2.read(), want32)
            cases += 2

    # one buffer bound to two parameters of a dispatch: two read-only ones
    # and two `var` ones run; a read-only one and a `var` one is a
    # GpuError (WebGPU's usage conflict, wgpu's message)
    var js: list[int32] = []
    var twice: list[int32] = []
    var parity: list[int32] = []
    for j in range(64):
        js.append(int32(j))
        twice.append(int32(2 * j))
        parity.append(int32(7) if j % 2 == 0 else int32(9))
    var jb = i32_buffer(dev, js)
    var sb2: GpuBuffer[int32] = gpu_buffer(dev, 64)
    run(dev, k_alias_reads__wgsl(), "k_alias_reads", [jb.arg(), jb.arg(), sb2.arg()])
    ok += same_i32("one buffer bound to two read-only parameters", sb2.read(), twice)
    run(dev, k_alias_writes__wgsl(), "k_alias_writes", [sb2.arg(), sb2.arg()])
    ok += same_i32("one buffer bound to two var parameters", sb2.read(), parity)
    var refused = ""
    try:
        run(dev, k_alias_reads__wgsl(), "k_alias_reads", [jb.arg(), sb2.arg(), jb.arg()])
    except GpuError as e:
        refused = e.message()
    var conflict = "one buffer bound to a read-only and a var parameter: a GpuError"
    if refused != "":
        print(conflict + ": ok")
        ok += 1
    else:
        print(conflict + ": got " + refused)
    cases += 3

    # simd vectors with scalar and vector operands; fixed-size arrays
    var va: list[uint32] = []
    var vseed = 4242
    while len(va) < 256:
        vseed = lcg(vseed)
        va.append(uint32(vseed) ^ (uint32(vseed % 4096) << uint32(20)))
    var vcount: list[uint32] = []
    for j in range(64):
        vcount.append(uint32(j * 37 % 100))
    va[4] = va[5]
    var vab = u32_buffer(dev, va)
    var vcb = u32_buffer(dev, vcount)
    var vo: GpuBuffer[uint32] = gpu_buffer(dev, 51 * 64)
    var voi: GpuBuffer[int32] = gpu_buffer(dev, 12 * 64)
    run(dev, k_vec_ops__wgsl(), "k_vec_ops", [vab.arg(), vcb.arg(), vo.arg(), voi.arg()])
    var vwant: list[uint32] = []
    var vwanti: list[int32] = []
    for j in range(64):
        vwant.extend(vec_ops_cpu(va, vcount, j))
        vwanti.extend(vec_ops_i32_cpu(va, vcount, j))
    ok += same_u32("simd[uint32, 4] with a scalar or a vector: shifts (literal, read at run time, by lanes), & | ^ + - * /, == and !=", vo.read(), vwant)
    ok += same_i32("simd[int32, 4]: >> read at run time, << a literal, * and + a scalar", voi.read(), vwanti)
    var arr: GpuBuffer[uint32] = gpu_buffer(dev, 18 * 64)
    run(dev, k_array__wgsl(), "k_array", [vab.arg(), arr.arg()])
    var awant: list[uint32] = []
    for j in range(64):
        awant.extend(array_cpu(va, j))
    ok += same_u32("fixed-size arrays: a ChaCha state of 16 words, float32 items repeated, an array filled again, one in a kernel function", arr.read(), awant)
    cases += 3
    var wgcase = "Workgroup[uint64, N]: words stored, a barrier, others' read; the half never written reads 0"
    if on_device(dev, k_wg64__wgsl(), "k_wg64", wgcase):
        var x64: list[uint64] = []
        var s64 = 777
        while len(x64) < 256:
            s64 = lcg(s64)
            var hi64 = s64
            s64 = lcg(s64)
            x64.append((uint64(hi64) << uint64(33)) ^ uint64(s64))
        var xb64 = u64_buffer(dev, x64)
        var ob64: GpuBuffer[uint64] = gpu_buffer(dev, 256)
        var k64 = uint64(12297829382473034410)
        run_groups(dev, k_wg64__wgsl(), "k_wg64", [xb64.arg(), ob64.arg()], k_wg64__params(k64), 4)
        var want64: list[uint64] = []
        for g in range(256):
            want64.append(wg64_cpu(x64, k64, g))
        ok += same_u64(wgcase, ob64.read(), want64)
        cases += 1
    # kernel functions given the kernel's memory
    var ba: list[uint32] = []
    var bb: list[uint32] = []
    var bseed = 4242
    while len(ba) < 64:
        bseed = lcg(bseed)
        ba.append(uint32(bseed % 100000))
        bseed = lcg(bseed)
        bb.append(uint32(bseed % 100000))
    var bab = u32_buffer(dev, ba)
    var bbb = u32_buffer(dev, bb)
    for which in range(2):
        var bo: GpuBuffer[uint32] = gpu_buffer(dev, 6 * 64)
        var bc = u32_buffer(dev, [uint32(0)] * 4)
        run(
            dev,
            k_bufs__wgsl(),
            "k_bufs",
            [bab.arg(), bbb.arg(), bo.arg(), bc.arg()],
            k_bufs__params(which),
        )
        var bufw: list[uint32] = []
        var bsum = uint32(0)
        for i in range(64):
            bsum += ba[i] ^ uint32(i)
            bufw.append(bb[i] if which == 1 else ba[i] + uint32(64))
            bufw.append(ba[i] if which == 1 else bb[i] + uint32(64))
            bufw.append((ba[i] + uint32(64)) * uint32(3) + ba[i])
            bufw.append(bsum)
            bufw.append(ba[i])
            bufw.append(uint32(6 * i + 5))
        var bwhat = "kernel functions given the kernel's buffers (read, in both orders, passed on, written), a Workgroup array, an AtomicBuffer"
        var bgot = bo.read()
        bgot.extend(bc.read())
        bufw.extend([uint32(16)] * 4)
        ok += same_u32(bwhat + ", which=" + str(which), bgot, bufw)
        cases += 1
    var by: GpuBuffer[uint32] = gpu_buffer(dev, 64)
    run(dev, k_bufs2__wgsl(), "k_bufs2", [bbb.arg(), by.arg()])
    var byw: list[uint32] = []
    for i in range(64):
        byw.append((bb[i] + uint32(64)) * uint32(3) + bb[i] + bb[i] * uint32(2) + bb[0])
    ok += same_u32("kernel functions given another kernel's buffers, one buffer for both parameters, locals named as the buffers", by.read(), byw)
    cases += 1
    var keycase = "a kernel function reading uint64 keys or packed uint32 ones (a sort key's read)"
    if on_device(dev, k_keys__wgsl(), "k_keys", keycase):
        var kk: list[uint64] = []
        var k32: list[uint32] = []
        var kseed = 99
        while len(kk) < 64:
            kseed = lcg(kseed)
            var khi = kseed
            kseed = lcg(kseed)
            kk.append((uint64(khi) << uint64(31)) ^ uint64(kseed))
            k32.append(uint32(kseed))
        var kkb = u64_buffer(dev, kk)
        var k32b = u32_buffer(dev, k32)
        var kbase = uint64(10000000000)
        for packed in range(2):
            var ko: GpuBuffer[uint64] = gpu_buffer(dev, 64)
            run(
                dev,
                k_keys__wgsl(),
                "k_keys",
                [kkb.arg(), k32b.arg(), ko.arg()],
                k_keys__params(packed, 3, kbase),
            )
            var kw: list[uint64] = []
            for i in range(64):
                if packed == 1:
                    kw.append(
                        kbase + uint64(k32[i] >> uint32(3)) + kbase + uint64(k32[0] >> uint32(3)),
                    )
                else:
                    kw.append(kk[i] + kk[0])
            ok += same_u64(keycase + ", packed=" + str(packed), ko.read(), kw)
            cases += 1
    var pc = partial_cases(dev)
    ok += pc[0]
    cases += pc[1]
    print(
        "kernel cases:",
        ok,
        "of",
        cases,
        "the CPU's values (the pinned ones where the CPU stops; within the stated units in the last place for pow, long products and reciprocals, within (n - 1) 2^-24 of the magnitudes for a float sum by compare_exchange)",
    )
