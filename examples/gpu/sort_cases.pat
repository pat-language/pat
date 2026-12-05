"""std.gpu's radix sort (`GpuSorter`) against the CPU's stable sort:
uint32 and uint64 keys with uint32 values, drawn with many duplicates
(stability: each value is its pair's first place), over whole buffers of
1 to 2^20 + 3 keys (around the small kernel's 1024 and a tile's 2048)
and over segments of 1, 2, 7, 245, 1024, 1025, 2048, 20,000 and 100,000 keys
(the small kernel's and the radix passes' sides). float64 keys through
`f64_sort_key` on the CPU and `f64_keys` on the device: -0.0, +0.0,
negatives, subnormals, both infinities and NaNs of both signs, sorted as
the transform orders them (a NaN with the sign bit set first, -0.0
before +0.0, the other NaNs last) and brought back to their bits; the
kernel functions `kernel_f64_sort_key` and `kernel_f64_from_sort_key`
against the CPU's. A sort on the keys' low 1 to 63 bits (keys spread
over every bit, moved whole). The errors: values of another length, a
segment length that does not divide the keys' count, bits outside the
key. One line a case, and a last
line counting the cases that gave the CPU's order. Not in the sweep
(examples/*.pat): see vec_add.pat.

    patc examples/gpu/sort_cases.pat -o sort_cases --release && ./sort_cases
"""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer, Device, GpuSorter, gpu_sorter
from std.gpu import f64_sort_key, f64_from_sort_key, kernel_f64_sort_key, kernel_f64_from_sort_key

@kernel
def k_f64_keys(x: GpuBuffer[uint64], o: var GpuBuffer[uint64], id: simd[int, 4]):
    """Each bit pattern's key and the key's bits back.

    x: float64 bit patterns.
    o: two words an invocation: the key, then its inverse.
    id: the invocation.
    """
    var i = id[0]
    if i < len(x):
        var k = kernel_f64_sort_key(x[i])
        o[2 * i] = k
        o[2 * i + 1] = kernel_f64_from_sort_key(k)

def lcg(x: int) -> int:
    """The next draw of a 31-bit LCG.

    x: the previous draw.
    returns: the next.
    """
    return (x * 1103515245 + 12345) % 2147483648

def cpu_order(keys: list[uint64], n: int) -> list[int]:
    """Each segment of n keys' stable order: the places, segment by
    segment.

    keys: the keys.
    n: the segments' length.
    returns: the places in the whole list.
    """
    var out: list[int] = []
    var s = 0
    while s < len(keys):
        var order = sorted(range(n), key = lambda i: keys[s + i])
        for i in order:
            out.append(s + i)
        s += n
    return out

def check(name: str, keys: list[uint64], gk: list[uint64], gv: list[uint32], n: int) -> int:
    """Compare a device sort with the CPU's stable one (each value is its
    pair's first place) and print the case.

    name: the case.
    keys: the keys before the sort.
    gk: the device's keys.
    gv: the device's values.
    n: the segments' length.
    returns: 1 when equal.
    """
    var order = cpu_order(keys, n)
    var bad = 0
    var first = -1
    for i in range(len(keys)):
        if gk[i] != keys[order[i]] or gv[i] != uint32(order[i]):
            bad += 1
            if first < 0:
                first = i
    if bad == 0:
        print(name + ": ok")
        return 1
    print(name + ": " + str(bad) + " places differ, the first at " + str(first))
    return 0

def draw_keys(count: int, wide: bool, seed: int) -> list[uint64]:
    """Keys with many duplicates: a draw of 1,000 values (wide: spread
    over 64 bits, the low 16 bits from 30 values).

    count: the keys.
    wide: 64-bit keys.
    seed: the first draw.
    returns: the keys.
    """
    var out: list[uint64] = []
    var x = seed
    for i in range(count):
        x = lcg(x)
        if wide:
            var y = lcg(x)
            out.append(
                (uint64(x % 1000) * uint64(1844674407370955)) ^ (uint64(y) << 16) & uint64(0xffffffffffff0000) | uint64(y % 30),
            )
            x = y
        else:
            out.append(uint64(x % 1000))
    return out

def sort_case(
    dev: Device,
    s: var GpuSorter,
    count: int,
    n: int,
    wide: bool,
    seed: int,
) -> int throws GpuError:
    """Sort `count` keys by segments of n on the device and compare.

    dev: the device.
    s: the sorter.
    count: the keys.
    n: the segments' length (0: one segment).
    wide: uint64 keys (else uint32).
    seed: the draws' seed.
    returns: 1 when the device gave the CPU's order.
    throws GpuError: a dispatch failed.
    """
    var keys = draw_keys(count, wide, seed)
    var vs: list[uint32] = []
    for i in range(count):
        vs.append(uint32(i))
    var vb: GpuBuffer[uint32] = gpu_buffer(dev, count)
    vb.write(vs)
    var seg = n if n > 0 else count
    var name = (
        ("uint64" if wide else "uint32")
        + " keys, "
        + str(count)
        + (" in one segment" if n == 0 else " in segments of " + str(n))
    )
    var b = dev.batch()
    if wide:
        var kb: GpuBuffer[uint64] = gpu_buffer(dev, count)
        kb.write(keys)
        s.sort_u64(b, kb, vb, n)
        b.submit()
        return check(name, keys, kb.read(), vb.read(), max(seg, 1))
    var ks: list[uint32] = []
    for k in keys:
        ks.append(uint32(k))
    var kb32: GpuBuffer[uint32] = gpu_buffer(dev, count)
    kb32.write(ks)
    s.sort_u32(b, kb32, vb, n)
    b.submit()
    var back: list[uint64] = []
    for k in kb32.read():
        back.append(uint64(k))
    return check(name, keys, back, vb.read(), max(seg, 1))

def bits_case(
    dev: Device,
    s: var GpuSorter,
    count: int,
    n: int,
    wide: bool,
    bits: int,
    seed: int,
) -> int throws GpuError:
    """Sort `count` keys spread over every bit of their type on their low
    `bits` bits, by segments of n, and compare with the CPU's stable sort
    on those bits (the keys moved whole).

    dev: the device.
    s: the sorter.
    count: the keys.
    n: the segments' length (0: one segment).
    wide: uint64 keys (else uint32).
    bits: the low bits the order reads.
    seed: the draws' seed.
    returns: 1 when the device gave the CPU's order.
    throws GpuError: a dispatch failed.
    """
    var keys: list[uint64] = []
    var x = seed
    for i in range(count):
        x = lcg(x)
        var y = lcg(x)
        var k = (uint64(x) << uint64(33)) ^ (uint64(y) << uint64(2)) ^ uint64(i % 4)
        keys.append(k if wide else k & uint64(4294967295))
        x = y
    var mask = uint64(18446744073709551615) if bits == 64 else (uint64(1) << uint64(bits)) - uint64(1)
    var low: list[uint64] = []
    for k in keys:
        low.append(k & mask)
    var vs: list[uint32] = []
    for i in range(count):
        vs.append(uint32(i))
    var vb: GpuBuffer[uint32] = gpu_buffer(dev, count)
    vb.write(vs)
    var seg = n if n > 0 else count
    var name = (
        ("uint64" if wide else "uint32")
        + " keys on their low "
        + str(bits)
        + " bits, "
        + str(count)
        + (" in one segment" if n == 0 else " in segments of " + str(n))
    )
    var b = dev.batch()
    var got: list[uint64] = []
    if wide:
        var kb: GpuBuffer[uint64] = gpu_buffer(dev, count)
        kb.write(keys)
        s.sort_u64(b, kb, vb, n, bits)
        b.submit()
        got = kb.read()
    else:
        var ks: list[uint32] = []
        for k in keys:
            ks.append(uint32(k))
        var kb32: GpuBuffer[uint32] = gpu_buffer(dev, count)
        kb32.write(ks)
        s.sort_u32(b, kb32, vb, n, bits)
        b.submit()
        for k in kb32.read():
            got.append(uint64(k))
    var gv = vb.read()
    var order = cpu_order(low, max(seg, 1))
    var bad = 0
    for i in range(count):
        if got[i] != keys[order[i]] or gv[i] != uint32(order[i]):
            bad += 1
    if bad == 0:
        print(name + ": ok")
        return 1
    print(name + ": " + str(bad) + " places differ")
    return 0

def specials() -> list[float]:
    """The float64 values whose order the transform settles.

    returns: them.
    """
    var nan = float_from_bits(uint64(0x7ff8000000000000))
    var negnan = float_from_bits(uint64(0xfff8000000000000))
    var nan2 = float_from_bits(uint64(0x7ff0000000000001))
    var negnan2 = float_from_bits(uint64(0xfff0000000000001))
    var inf = float_from_bits(uint64(0x7ff0000000000000))
    return [
        0.0,
        -0.0,
        1.0,
        -1.0,
        inf,
        -inf,
        nan,
        negnan,
        nan2,
        negnan2,
        5e-324,
        -5e-324,
        2.2250738585072014e-308,
        -2.2250738585072014e-308,
        1.7976931348623157e308,
        -1.7976931348623157e308,
        0.5,
        -0.5,
        3.0,
        -3.0,
    ]

def main() throws GpuError:
    """Run every case.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var s = gpu_sorter(dev)
    var ok = 0
    var cases = 0
    var seed = 1
    for count in [1, 2, 7, 245, 1023, 1024, 1025, 2047, 2048, 2049, 4097, 20000, 100003, 1048579]:
        for wide in [false, true]:
            ok += sort_case(dev, s, count, 0, wide, seed)
            cases += 1
            seed += 1
    for n_segs in [
        (1, 50),
        (2, 64),
        (7, 300),
        (245, 41),
        (1024, 9),
        (1025, 7),
        (2048, 5),
        (20000, 6),
        (100000, 3),
    ]:
        for wide in [false, true]:
            ok += sort_case(dev, s, n_segs[0] * n_segs[1], n_segs[0], wide, seed)
            cases += 1
            seed += 1

    # a sort on the keys' low bits: 1 to 4 radix passes (an odd count ends
    # by a copy), the small kernel, uint64 keys beyond 32 bits
    for bits in [8, 12, 16, 24, 32]:
        for wide in [false, true]:
            for count_n in [(100003, 0), (245 * 41, 245), (20000 * 6, 20000)]:
                ok += bits_case(dev, s, count_n[0], count_n[1], wide, bits, seed)
                cases += 1
                seed += 1
    for bits in [1, 40, 63]:
        ok += bits_case(dev, s, 50021, 0, true, bits, seed)
        ok += bits_case(dev, s, 1000 * 7, 1000, true, bits, seed + 1)
        cases += 2
        seed += 2

    # float64 keys: the specials, then random values among them, by
    # segments of 245 and 20,000 and in one
    for n_segs in [(245, 4), (20000, 2), (60000, 1)]:
        var count = n_segs[0] * n_segs[1]
        var sp = specials()
        var xs: list[float] = []
        var x = 99 + count
        for i in range(count):
            x = lcg(x)
            if x % 3 == 0:
                xs.append(sp[x % len(sp)])
            else:
                var y = lcg(x)
                xs.append(float(x % 2000 - 1000) * float(y % 1000) / 7.0)
                x = y
        var bits: list[uint64] = []
        var keys: list[uint64] = []
        for v in xs:
            bits.append(v.to_bits())
            keys.append(f64_sort_key(v.to_bits()))
        var kb: GpuBuffer[uint64] = gpu_buffer(dev, count)
        kb.write(bits)
        var vs: list[uint32] = []
        for i in range(count):
            vs.append(uint32(i))
        var vb: GpuBuffer[uint32] = gpu_buffer(dev, count)
        vb.write(vs)
        var b = dev.batch()
        s.f64_keys(b, kb)
        b.submit()
        var dk = kb.read()
        var dsame = 0
        for i in range(count):
            if dk[i] == keys[i]:
                dsame += 1
        if dsame == count:
            print("f64_keys on the device: f64_sort_key's keys, " + str(count) + " values: ok")
            ok += 1
        else:
            print("f64_keys on the device: " + str(count - dsame) + " keys differ")
        s.sort_u64(b, kb, vb, n_segs[0])
        b.submit()
        ok += check("float64 keys, " + str(count) + " in segments of " + str(n_segs[0]), keys, kb.read(), vb.read(), n_segs[0])
        s.f64_keys(b, kb, true)
        b.submit()
        var back = kb.read()
        var gv = vb.read()
        var same = 0
        for i in range(count):
            if back[i] == bits[int(gv[i])]:
                same += 1
        cases += 3
        if same == count:
            print("f64_keys inverse: the sorted keys back to their bit patterns: ok")
            ok += 1
        else:
            print("f64_keys inverse: " + str(count - same) + " patterns differ")

    # the transform's order is the float order (NaNs aside), -0.0 before
    # +0.0, the sign-bit NaNs first and the others last
    var sp = specials()
    var order_ok = true
    for a in sp:
        for c in sp:
            var ka = f64_sort_key(a.to_bits())
            var kc = f64_sort_key(c.to_bits())
            if a == a and c == c and a < c and not (ka < kc):
                order_ok = false
            if f64_from_sort_key(ka) != a.to_bits():
                order_ok = false
    var nk = f64_sort_key(float_from_bits(uint64(0xfff8000000000000)).to_bits())
    var pk = f64_sort_key(float_from_bits(uint64(0x7ff8000000000000)).to_bits())
    var inf_k = f64_sort_key(float_from_bits(uint64(0x7ff0000000000000)).to_bits())
    var mz = f64_sort_key((-0.0).to_bits())
    var pz = f64_sort_key((0.0).to_bits())
    if not (nk < f64_sort_key((-1.7976931348623157e308).to_bits()) and pk > inf_k and mz < pz and mz + uint64(1) == pz):
        order_ok = false
    cases += 1
    if order_ok:
        print(
            "f64_sort_key orders the floats, -0.0 just before +0.0, sign-bit NaNs first, the others last: ok",
        )
        ok += 1
    else:
        print("f64_sort_key's order: WRONG")

    # the kernel functions
    var kbits: list[uint64] = []
    for v in sp:
        kbits.append(v.to_bits())
    var xb: GpuBuffer[uint64] = gpu_buffer(dev, len(kbits))
    xb.write(kbits)
    var ob: GpuBuffer[uint64] = gpu_buffer(dev, 2 * len(kbits))
    var kk = kernel(dev, k_f64_keys__wgsl(), "k_f64_keys")
    var kb2 = dev.batch()
    kb2.run(kk, [xb.arg(), ob.arg()], [], 1, 1, 1)
    kb2.submit()
    var got = ob.read()
    var kf_ok = true
    for i in range(len(kbits)):
        if got[2 * i] != f64_sort_key(kbits[i]) or got[2 * i + 1] != kbits[i]:
            kf_ok = false
    cases += 1
    if kf_ok:
        print("kernel_f64_sort_key and kernel_f64_from_sort_key give the CPU's: ok")
        ok += 1
    else:
        print("kernel_f64_sort_key: WRONG")

    # the errors
    var k3: GpuBuffer[uint32] = gpu_buffer(dev, 10)
    var v3: GpuBuffer[uint32] = gpu_buffer(dev, 9)
    var v4: GpuBuffer[uint32] = gpu_buffer(dev, 10)
    var eb = dev.batch()
    var msgs: list[str] = []
    try:
        s.sort_u32(eb, k3, v3)
    except GpuError as e:
        msgs.append(e.message())
    try:
        s.sort_u32(eb, k3, v4, 3)
    except GpuError as e:
        msgs.append(e.message())
    try:
        s.sort_u32(eb, k3, v4, 0, 33)
    except GpuError as e:
        msgs.append(e.message())
    try:
        s.sort_u32(eb, k3, v4, 0, 0)
    except GpuError as e:
        msgs.append(e.message())
    cases += 1
    if (
        len(msgs) == 4
        and "differ in length" in msgs[0]
        and "does not divide" in msgs[1]
        and "bits is 33" in msgs[2]
        and "bits is 0" in msgs[3]
    ):
        print(
            "values of another length, a segment that does not divide the count, bits 33 and 0 of uint32 keys: GpuErrors: ok",
        )
        ok += 1
    else:
        print("the errors: got", msgs)
    print("sort cases:", ok, "of", cases, "the CPU's stable order")
