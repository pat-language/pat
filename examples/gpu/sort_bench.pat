"""Time std.gpu's radix sort against pat's CPU sorts on the same keys:
10,000 segments of 20,000 uint64 keys with uint32 values (a GA
generation's ROC walks: a model's scores sorted on their own), by parts
of at most 2^27 keys (1 GiB of keys), and one
sort of 2^24 keys. The keys are 64 hashed bits; the GPU's are made on
the device, the CPU's by the same hash, and a few segments of the
device's result are checked against the CPU's order. The CPU sorts on
8 tasks (`par_map` over the segments): the stable key/value sort a
program writes (`sorted(range(n), key = ...)` then the values in that
order) and the keys alone (`list.sort()`). Times: the median of 3 runs,
the device's from recording the batch to the end of its wait (the keys
already on the device), after a second of sorting (a device idle while
the CPU sorted runs its first sorts at a lower clock: 5 times slower on
an RTX 3060). Not in the sweep (examples/*.pat): see vec_add.pat.

    patc examples/gpu/sort_bench.pat -o sort_bench --release && ./sort_bench [segments [segment]]
"""

from std.gpu import (
    gpu,
    gpu_buffer,
    kernel,
    GpuError,
    GpuBuffer,
    Device,
    GpuSorter,
    gpu_sorter,
    Kernel,
)
from std.task import par_map, set_threads
from std.time import perf_counter
from std.args import argv

@kernel(WorkgroupSize[256, 1, 1])
def k_fill(
    keys: var GpuBuffer[uint32],
    vals: var GpuBuffer[uint32],
    first: int,
    count: int,
    nx: int,
    words: int,
    lmask: uint32,
    hmask: uint32,
    id: simd[int, 4],
):
    """Hashed keys (`words` words each: a uint64 key two, its low word
    first; masked) and their places in the part as values.

    keys: the keys' words.
    vals: the values.
    first: the first key's index in the whole set.
    count: the keys.
    nx: the workgroups in x.
    words: 1 (uint32 keys) or 2 (uint64).
    lmask: the low word's bits kept.
    hmask: the high word's bits kept.
    id: the invocation.
    """
    var i = id[1] * nx * 256 + id[0]
    if i < count:
        var g = first + i
        keys[words * i] = hash32(uint32(2 * g + 1)) & lmask
        if words == 2:
            keys[2 * i + 1] = hash32(uint32(2 * g)) & hmask
        vals[i] = uint32(i)

@kernel
def hash32(x: uint32) -> uint32:
    """A 32-bit mix of x (wrapping).

    x: the word.
    returns: its hash.
    """
    var h = x ^ (x >> uint32(16))
    h = h * uint32(73244475)
    h = h ^ (h >> uint32(16))
    h = h * uint32(73244475)
    return h ^ (h >> uint32(16))

def hash_cpu(x: int) -> int:
    """hash32 on the CPU (x below 2^32).

    x: the word.
    returns: its hash.
    """
    var m = 4294967295
    var h = x ^ (x >> 16)
    h = (h * 73244475) & m
    h = h ^ (h >> 16)
    h = (h * 73244475) & m
    return h ^ (h >> 16)

def key_cpu(g: int, lmask: int, hmask: int) -> uint64:
    """The key of index g (k_fill's, its high word 0 for uint32 keys).

    g: the index in the whole set.
    lmask: the low word's bits kept.
    hmask: the high word's bits kept.
    returns: the key.
    """
    return (
        (uint64(hash_cpu((2 * g) & 4294967295) & hmask) << 32)
        | uint64(hash_cpu((2 * g + 1) & 4294967295) & lmask)
    )

def segment_keys(s: int, n: int, lmask: int, hmask: int) -> list[uint64]:
    """Segment s's keys.

    s: the segment.
    n: its length.
    lmask: the low word's bits kept.
    hmask: the high word's bits kept.
    returns: the keys.
    """
    var out: list[uint64] = []
    out.reserve(n)
    for i in range(n):
        out.append(key_cpu(s * n + i, lmask, hmask))
    return out

def sort_pairs(keys: list[uint64]) -> list[uint32]:
    """The stable key/value sort: the places in key order, then the
    values (the places themselves) in that order.

    keys: a segment's keys.
    returns: its values sorted.
    """
    var order = sorted(range(len(keys)), key = lambda i: keys[i])
    var out: list[uint32] = []
    out.reserve(len(keys))
    for i in order:
        out.append(uint32(i))
    return out

def sort_keys(keys: list[uint64]) -> uint64:
    """The keys alone sorted (a copy).

    keys: a segment's keys.
    returns: the least key.
    """
    var c = keys.clone()
    c.sort()
    return c[0]

def median(xs: list[float]) -> float:
    """The median of 3 times.

    xs: the times.
    returns: the middle one.
    """
    var c = sorted(xs)
    return c[len(c) // 2]

def gpu_sort(
    dev: Device,
    s: var GpuSorter,
    fill: Kernel,
    segs: int,
    n: int,
    runs: int,
    words: int,
    bits: int,
) -> list[float] throws GpuError:
    """Sort segs segments of n keys (`words` words each, spanning their
    low `bits` bits) on the device by parts of at most 2^27 keys, on
    those bits; each run's seconds (sorting only).

    dev: the device.
    s: the sorter.
    fill: k_fill.
    segs: the segments.
    n: their length.
    runs: the timed runs.
    words: 1 (uint32 keys) or 2 (uint64).
    bits: the keys' bits.
    returns: a time a timed run.
    throws GpuError: a dispatch failed.
    """
    var lmask = 4294967295 if bits >= 32 else (1 << bits) - 1
    var hmask = 0 if bits <= 32 else (4294967295 if bits >= 64 else (1 << (bits - 32)) - 1)
    var per = max(1, 134217728 // n)
    var part = min(per, segs)
    var kb = keys_on(dev, part * n, words)
    var vb: GpuBuffer[uint32] = gpu_buffer(dev, part * n)
    var times: list[float] = []
    var spent = 0.0
    var r = -1
    while len(times) < runs:
        r += 1
        var total = 0.0
        var a = 0
        while a < segs:
            var m = min(part, segs - a)
            var count = m * n
            var b = dev.batch()
            var groups = (count + 255) // 256
            var nx = min(groups, 32768)
            b.run(
                fill,
                [kb.arg(), vb.arg()],
                k_fill__params(a * n, count, nx, words, uint32(lmask), uint32(hmask)),
                nx,
                (groups + nx - 1) // nx,
                1,
            )
            b.submit()
            var t0 = perf_counter()
            if count == part * n:
                kb.sort(s, b, vb, n, bits)
            else:
                var kb2 = keys_on(dev, count, words)
                var vb2: GpuBuffer[uint32] = gpu_buffer(dev, count)
                b.copy(kb.arg(), 0, kb2.arg(), 0, count * 4 * words)
                b.copy(vb.arg(), 0, vb2.arg(), 0, count * 4)
                b.submit()
                t0 = perf_counter()
                kb2.sort(s, b, vb2, n, bits)
                b.submit()
                total += perf_counter() - t0
                if r == 0:
                    check(kb2, vb2, a, m, n, lmask, hmask)
                a += m
                continue
            b.submit()
            total += perf_counter() - t0
            if r == 0:
                check(kb, vb, a, m, n, lmask, hmask)
            a += m
        # run 0 checks; the device then sorts for a second at least (its
        # clocks up from idle) before the timed runs
        spent += total
        if r > 0 and spent >= 1.0:
            times.append(total)
    return times

class Keys:
    """A part's keys on the device: uint32 or uint64 (the other buffer
    holds one element).

    words: 1 (uint32 keys) or 2 (uint64).
    k32: the uint32 keys.
    k64: the uint64 keys.
    """
    words: int
    k32: GpuBuffer[uint32]
    k64: GpuBuffer[uint64]

    def arg(self) -> GpuArg:
        """The keys' buffer as a binding.

        returns: it.
        """
        return self.k32.arg() if self.words == 1 else self.k64.arg()

    def sort(
        self,
        s: var GpuSorter,
        b: var GpuBatch,
        vb: GpuBuffer[uint32],
        n: int,
        bits: int,
    ) throws GpuError:
        """Record the sort of the keys and `vb` by segments of n on the
        keys' low `bits` bits.

        s: the sorter.
        b: the batch.
        vb: the values.
        n: the segments' length.
        bits: the low bits the order reads.
        throws GpuError: a dispatch failed.
        """
        if self.words == 1:
            s.sort_u32(b, self.k32, vb, n, bits)
        else:
            s.sort_u64(b, self.k64, vb, n, bits)

    def read_range(self, first: int, count: int) -> list[uint64] throws GpuError:
        """Keys first to first + count - 1.

        first: the first key.
        count: the keys.
        returns: them, as uint64.
        throws GpuError: the read failed.
        """
        if self.words == 2:
            return self.k64.read_range(first, count)
        var out: list[uint64] = []
        for k in self.k32.read_range(first, count):
            out.append(uint64(k))
        return out

def keys_on(dev: Device, count: int, words: int) -> Keys throws GpuError:
    """Room for `count` keys.

    dev: the device.
    count: the keys.
    words: 1 (uint32 keys) or 2 (uint64).
    returns: the keys.
    throws GpuError: the allocation failed.
    """
    var k32: GpuBuffer[uint32] = gpu_buffer(dev, count if words == 1 else 1)
    var k64: GpuBuffer[uint64] = gpu_buffer(dev, count if words == 2 else 1)
    return Keys(words, k32, k64)

def check(
    kb: Keys,
    vb: GpuBuffer[uint32],
    a: int,
    m: int,
    n: int,
    lmask: int,
    hmask: int,
) throws GpuError:
    """Compare the first and last segments of a part with the CPU's
    stable order; panic on a difference.

    kb: the part's sorted keys.
    vb: its values.
    a: its first segment.
    m: its segments.
    n: their length.
    lmask: the low word's bits kept.
    hmask: the high word's bits kept.
    throws GpuError: a read failed.
    """
    for j in [0, m - 1]:
        var keys = segment_keys(a + j, n, lmask, hmask)
        var want = sort_pairs(keys)
        var gk = kb.read_range(j * n, n)
        var gv = vb.read_range(j * n, n)
        for i in range(n):
            if gv[i] != want[i] + uint32(j * n) or gk[i] != keys[int(want[i])]:
                panic("segment " + str(a + j) + " differs from the CPU's at " + str(i))

def main() throws GpuError:
    """Run the measurements.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var segs = 10000
    var n = 20000
    var args = argv()
    if len(args) > 0:
        segs = int(args[0])
    if len(args) > 1:
        n = int(args[1])
    var cpu = len(args) < 3 or args[2] != "gpu"
    set_threads(8)
    var dev = gpu()
    print(dev.info())
    var t0 = perf_counter()
    var s = gpu_sorter(dev)
    print("gpu_sorter (7 kernels compiled):", round((perf_counter() - t0) * 1000.0, 1), "ms")
    var fill = kernel(dev, k_fill__wgsl(), "k_fill")
    var cases = [(segs, n), (1, 16777216)]
    for c in cases:
        var sg = c[0]
        var len_ = c[1]
        var keys = float(sg) * float(len_)
        for wb in [(2, 64), (2, 16), (1, 32), (1, 16)]:
            var gt = median(gpu_sort(dev, s, fill, sg, len_, 3, wb[0], wb[1]))
            var kind = "uint64" if wb[0] == 2 else "uint32"
            var on = "" if wb[1] == 32 * wb[0] else ", sorted on their " + str(wb[1]) + " low bits"
            print(
                sg,
                "x",
                len_,
                kind + " keys + uint32 values on the GPU" + on + ":",
                round(gt * 1000.0, 1),
                "ms,",
                round(keys / gt / 1e6, 1),
                "M keys/s",
            )
        if not cpu:
            continue
        var ids: list[int] = []
        for i in range(sg):
            ids.append(i)
        var data = par_map(ids, lambda i: segment_keys(i, len_, 4294967295, 4294967295))
        var cp: list[float] = []
        var ck: list[float] = []
        for r in range(3):
            var a = perf_counter()
            var out = par_map(ids, lambda i: sort_pairs(data[i]))
            cp.append(perf_counter() - a)
            a = perf_counter()
            var out2 = par_map(ids, lambda i: sort_keys(data[i]))
            ck.append(perf_counter() - a)
        var tp = median(cp)
        var tk = median(ck)
        var tasks = "8 tasks" if sg > 1 else "1 task"
        print(
            sg,
            "x",
            len_,
            "CPU key/value (sorted by key, values gathered),",
            tasks + ":",
            round(tp * 1000.0, 1),
            "ms,",
            round(keys / tp / 1e6, 1),
            "M keys/s",
        )
        print(
            sg,
            "x",
            len_,
            "CPU keys alone (list.sort),",
            tasks + ":",
            round(tk * 1000.0, 1),
            "ms,",
            round(keys / tk / 1e6, 1),
            "M keys/s",
        )
