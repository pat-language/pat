# names: Rng UniformInt chacha8 chacha12 chacha20 chacha_from_key pcg32 pcg32_new os_seed uniform_int
# calls: crypto
"""std.random: seedable random generators whose draws are Rust's rand.

A generator is an `Rng`: rand_chacha 0.3's `ChaCha8Rng`, `ChaCha12Rng`
or `ChaCha20Rng`, or rand_pcg 0.3's `Pcg32`, seeded as rand_core 0.6's
`seed_from_u64` seeds them. Its methods are rand 0.8.5's algorithms
(`gen_range`, `gen_bool`, `gen::<f64>`, `shuffle`, `choose`,
`seq::index::sample`, `Uniform`), read in its sources, so a program
gets the values a Rust program gets from the same seed, and reads the
same words for them: the draws after any of them match too. Every
mode gives the same bits (checked against rand by
tests/data/random/expected.txt).

ChaCha's stream is a sequence of 32-bit words: block `n` is the ChaCha
block of the key, the 64-bit counter `n` (words 12 and 13) and the
64-bit stream number (words 14 and 15), and the stream is the blocks'
words in order. rand_core's `BlockRng` reads it through a buffer of four
blocks; std.random's buffer holds eight, which gives the same words (a
buffer is only where the stream is read from): the eight blocks of a
refill are computed together, one in each lane of `simd[uint32, 8]`
vectors (eight independent chains of additions and rotations), and the
buffer holds them lane by lane: word `16 * b + i` of the refill (block
`b`, word `i`) at index `8 * i + b`.
"""

RANDOM_PCG_MUL: uint64 = 6364136223846793005
RANDOM_PCG_INC: uint64 = 11634580027462260723
RANDOM_U32_MAX: uint64 = 0xffffffff
RANDOM_HIGH_BIT: uint64 = 0x8000000000000000
RANDOM_F64_SCALE = 1.1102230246251565e-16
RANDOM_F32_SCALE: float32 = 5.9604644775390625e-08
RANDOM_TWO_64 = 18446744073709551616.0

def __random_bits(x: int) -> uint64:
    """An int's two's complement bits (Rust's `x as u64`).

    x: the int.
    returns: its 64 bits.
    """
    if x >= 0:
        return uint64(x)
    return uint64(x + 9223372036854775807 + 1) + RANDOM_HIGH_BIT

def __random_signed(u: uint64) -> int:
    """The int of 64 bits (Rust's `u as i64`).

    u: the bits.
    returns: the int.
    """
    if u < RANDOM_HIGH_BIT:
        return int(u)
    return int(u - RANDOM_HIGH_BIT) - 9223372036854775807 - 1

def __random_pcg_word(state: uint64) -> uint32:
    """PCG32's output of a state (rand_pcg's XSH RR).

    state: the state.
    returns: the word.
    """
    var xsh = uint32((((state >> 18) ^ state) >> 27) & RANDOM_U32_MAX)
    return xsh.rotate_right(int(state >> 59))

def __random_seed_words(seed: uint64, n: int) -> list[uint32]:
    """rand_core's `seed_from_u64`: the seed's first n words, PCG32 outputs.

    seed: the seed.
    n: the words (8 for a ChaCha key, 4 for a Pcg32 seed).
    returns: the words, each written little-endian in the seed's bytes.
    """
    var state = seed
    var out: list[uint32] = []
    for i in range(n):
        state = state.wrapping_mul(RANDOM_PCG_MUL).wrapping_add(RANDOM_PCG_INC)
        out.append(__random_pcg_word(state))
    return out

def __random_chacha(key: list[uint32], rounds: int) -> Rng:
    """A ChaCha generator of 8 key words, stream 0, at its first word.

    key: the key's words.
    rounds: 8, 12 or 20.
    returns: the generator.
    """
    unsafe:
        # 128 words of output, 8 of key, 16 of counters
        var buf: ptr[uint32] = alloc(152)
        for i in range(8):
            buf[128 + i] = key[i]
        return Rng(buf, rounds, 128, uint64(0), uint64(0))

def chacha8(seed: uint64) -> Rng:
    """`ChaCha8Rng::seed_from_u64(seed)`: ChaCha with 8 rounds, the
    fastest of the three and a common choice in Rust programs.

    seed: the seed.
    returns: the generator at its first word.
    """
    return __random_chacha(__random_seed_words(seed, 8), 8)

def chacha12(seed: uint64) -> Rng:
    """`ChaCha12Rng::seed_from_u64(seed)` (rand 0.8's `StdRng`).

    seed: the seed.
    returns: the generator at its first word.
    """
    return __random_chacha(__random_seed_words(seed, 8), 12)

def chacha20(seed: uint64) -> Rng:
    """`ChaCha20Rng::seed_from_u64(seed)`.

    seed: the seed.
    returns: the generator at its first word.
    """
    return __random_chacha(__random_seed_words(seed, 8), 20)

def chacha_from_key(key: list[uint8], rounds: int = 20) -> Rng:
    """`ChaCha20Rng::from_seed(key)` (`ChaCha8Rng`, `ChaCha12Rng` by
    rounds): a 32-byte key, read as eight little-endian words.

    With std.crypto's `random_bytes(32)` as the key this is rand's
    `from_entropy`.

    key: the 32 bytes.
    rounds: 8, 12 or 20.
    returns: the generator at its first word.
    """
    if len(key) != 32:
        panic(f"ValueError: a ChaCha key is 32 bytes, not {len(key)}")
    if rounds != 8 and rounds != 12 and rounds != 20:
        panic(f"ValueError: ChaCha has 8, 12 or 20 rounds, not {rounds}")
    var words: list[uint32] = []
    for i in range(8):
        var w = uint32(key[4 * i]) | (uint32(key[4 * i + 1]) << 8)
        w = w | (uint32(key[4 * i + 2]) << 16) | (uint32(key[4 * i + 3]) << 24)
        words.append(w)
    return __random_chacha(words, rounds)

def __random_pcg(state: uint64, increment: uint64) -> Rng:
    """rand_pcg's `from_state_incr`: the state moved by the increment, then one step.

    state: the initial state.
    increment: the LCG's increment (odd).
    returns: the generator.
    """
    var s = state.wrapping_add(increment)
    s = s.wrapping_mul(RANDOM_PCG_MUL).wrapping_add(increment)
    unsafe:
        var nothing: ptr[uint32] = null()
        return Rng(nothing, 0, 0, s, increment)

def pcg32(seed: uint64) -> Rng:
    """`Pcg32::seed_from_u64(seed)` (rand_pcg's `Lcg64Xsh32`): a 64-bit
    LCG with the XSH RR output, the state and the increment the seed's
    two little-endian halves (the increment made odd).

    seed: the seed.
    returns: the generator at its first word.
    """
    var w = __random_seed_words(seed, 4)
    var state = uint64(w[0]) | (uint64(w[1]) << 32)
    var inc = uint64(w[2]) | (uint64(w[3]) << 32)
    return __random_pcg(state, inc | uint64(1))

def pcg32_new(state: uint64, stream: uint64) -> Rng:
    """`Pcg32::new(state, stream)`: the increment `2 * stream + 1`.

    state: the initial state.
    stream: the stream (its top bit is dropped).
    returns: the generator at its first word.
    """
    return __random_pcg(state, (stream << 1) | uint64(1))

def os_seed() -> uint64:
    """A seed from the operating system's random source (std.crypto's
    `random_bytes`, eight bytes little-endian): `chacha8(os_seed())` is
    a generator no run repeats.

    returns: the seed.
    """
    var b = random_bytes(8)
    var s: uint64 = 0
    for i in range(8):
        s = s | (uint64(b[i]) << (8 * i))
    return s

def __random_fits(low: int, high: int, bits: int) -> bool:
    """Whether [low, high] is a range of rand's type of that width: any
    for 64 bits, within u32's or i32's range for 32.

    low: the lowest value, at most high.
    high: the highest value.
    bits: 32 or 64.
    returns: whether it is.
    """
    if bits == 64:
        return true
    return (
        bits == 32
        and ((low >= 0 and high <= 4294967295) or (low >= -2147483648 and high <= 2147483647))
    )

def __random_range_error(name: str, a: int, b: int, high: int, bits: int):
    """Panic for a range a draw cannot take (the checks' messages are
    made here, out of the draws' code).

    name: the method.
    a: its first argument.
    b: its second.
    high: the highest value b gives.
    bits: the width asked for.
    """
    if bits != 32 and bits != 64:
        panic(f"ValueError: bits is 32 or 64, not {bits}")
    if a > high:
        panic(f"ValueError: empty range in {name}({a}, {b})")
    panic(f"ValueError: [{a}, {high}] is not within a u32's or an i32's range (bits = 32)")

def __random_float_error(what: str, x: float, y: float):
    """Panic for a float argument a draw cannot take.

    what: the message, before the values.
    x: the first value.
    y: the second (NaN when there is one).
    """
    if y != y:
        panic(f"ValueError: {what} ({x})")
    panic(f"ValueError: {what} ({x}, {y})")

@copy
class UniformInt:
    """rand's `Uniform::new` (or `new_inclusive`) on integers: a
    distribution of the values `[low, low + range)` with rand's exact
    rejection zone, so its draws are rand's `Uniform::sample`, which
    differ from `randrange`'s (`gen_range` rejects with a cheaper,
    larger zone).

    low: the lowest value.
    range: the count of values (as rand's unsigned type: 0 for every
        value of the type).
    zone: the highest low half of a product accepted.
    wide: 64-bit draws (i64, u64, usize) rather than 32-bit (u32, i32).
    """
    low: int
    range: uint64
    zone: uint64
    wide: bool

    def sample(self, r: var Rng) -> int:
        """A value (`Uniform::sample`): a word `v` (`next_u64`, or
        `next_u32` for 32 bits) is taken when the low half of `v *
        range` is at most the zone, and gives `low +` its high half.

        r: the generator.
        returns: the value.
        """
        if self.wide:
            if self.range == 0:
                return __random_signed(r.next_u64())
            while true:
                var v = r.next_u64()
                if v.wrapping_mul(self.range) <= self.zone:
                    return self.low.wrapping_add(__random_signed(v.mul_high(self.range)))
        if self.range == 0:
            var w = r.next_u32()
            if self.low >= 0 or w < uint32(2147483648):
                return int(w)
            return int(w) - 4294967296
        while true:
            var p = uint64(r.next_u32()) * self.range
            if (p & RANDOM_U32_MAX) <= self.zone:
                return self.low + int(p >> 32)

def uniform_int(low: int, high: int, inclusive: bool = false, bits: int = 64) -> UniformInt:
    """`Uniform::new(low, high)` (`Uniform::new_inclusive` when inclusive):
    the zone is `MAX - (MAX - range + 1) % range` in the draw's width.

    low: the lowest value.
    high: above the highest value (the highest when inclusive).
    inclusive: whether high is a value.
    bits: 64 for Rust's i64, u64, usize and isize (a `next_u64` a
        try), 32 for u32 and i32 (a `next_u32`; low and high within
        one of their ranges).
    returns: the distribution.
    """
    var top = high
    if not inclusive:
        if low >= high:
            __random_range_error("uniform_int", low, high, low - 1, bits)
        top = high - 1
    if low > top or not __random_fits(low, top, bits):
        __random_range_error("uniform_int", low, high, top, bits)
    if bits == 64:
        var range = __random_bits(top.wrapping_sub(low)).wrapping_add(uint64(1))
        var reject: uint64 = 0
        if range > 0:
            reject = range.wrapping_neg() % range
        return UniformInt(low, range, uint64(0xffffffffffffffff) - reject, true)
    var range = uint64(top - low + 1) & RANDOM_U32_MAX
    var reject: uint64 = 0
    if range > 0:
        reject = (RANDOM_U32_MAX - range + 1) % range
    return UniformInt(low, range, RANDOM_U32_MAX - reject, false)

@send
class Rng:
    """A seedable generator: ChaCha (rand_chacha) or PCG32 (rand_pcg).

    Make one with `chacha8`, `chacha12`, `chacha20`, `chacha_from_key`,
    `pcg32` or `pcg32_new`. `clone()` gives an independent copy at the
    same position (a task's own stream: `set_stream` on the copy).

    buf: ChaCha's memory: 128 words of output (eight blocks, lane by
        lane), the 8 key words, 16 words of counters; null for PCG32.
    rounds: 8, 12 or 20; 0 for PCG32.
    index: ChaCha: the buffer's next word, 128 when it is spent.
    block: ChaCha: the block the next refill starts at; PCG32: the state.
    stream: ChaCha: the stream number; PCG32: the increment.
    """
    buf: ptr[uint32]
    rounds: int
    index: int
    block: uint64
    stream: uint64

    @trait(Clone)
    def clone(self) -> Rng:
        """An independent copy at the same position.

        returns: the copy.
        """
        unsafe:
            var buf = self.buf
            if self.rounds != 0:
                buf = alloc(152)
                for i in range(152):
                    buf[i] = self.buf[i]
            return Rng(buf, self.rounds, self.index, self.block, self.stream)

    def drop(own self):
        """Give ChaCha's memory back."""
        if self.rounds != 0:
            unsafe:
                self.buf.free()

    def __refill(var self):
        """ChaCha: the eight blocks from `block` into the buffer, lane by lane."""
        unsafe:
            var p = self.buf
            var b = self.block
            for k in range(8):
                var c = b.wrapping_add(uint64(k))
                p[136 + k] = uint32(c & RANDOM_U32_MAX)
                p[144 + k] = uint32(c >> 32)
            var v: ptr[simd[uint32, 8]] = ptr_at(p.addr())
            var i0: simd[uint32, 8] = simd(uint32(0x61707865))
            var i1: simd[uint32, 8] = simd(uint32(0x3320646e))
            var i2: simd[uint32, 8] = simd(uint32(0x79622d32))
            var i3: simd[uint32, 8] = simd(uint32(0x6b206574))
            var i4: simd[uint32, 8] = simd(p[128])
            var i5: simd[uint32, 8] = simd(p[129])
            var i6: simd[uint32, 8] = simd(p[130])
            var i7: simd[uint32, 8] = simd(p[131])
            var i8: simd[uint32, 8] = simd(p[132])
            var i9: simd[uint32, 8] = simd(p[133])
            var i10: simd[uint32, 8] = simd(p[134])
            var i11: simd[uint32, 8] = simd(p[135])
            var i12 = v[17]
            var i13 = v[18]
            var i14: simd[uint32, 8] = simd(uint32(self.stream & RANDOM_U32_MAX))
            var i15: simd[uint32, 8] = simd(uint32(self.stream >> 32))
            var x0 = i0
            var x1 = i1
            var x2 = i2
            var x3 = i3
            var x4 = i4
            var x5 = i5
            var x6 = i6
            var x7 = i7
            var x8 = i8
            var x9 = i9
            var x10 = i10
            var x11 = i11
            var x12 = i12
            var x13 = i13
            var x14 = i14
            var x15 = i15
            var n = self.rounds
            while n > 0:
                # the columns: (0, 4, 8, 12), (1, 5, 9, 13), (2, 6, 10, 14), (3, 7, 11, 15)
                x0 = x0 + x4
                x12 = (x12 ^ x0).rotate_left(16)
                x8 = x8 + x12
                x4 = (x4 ^ x8).rotate_left(12)
                x0 = x0 + x4
                x12 = (x12 ^ x0).rotate_left(8)
                x8 = x8 + x12
                x4 = (x4 ^ x8).rotate_left(7)
                x1 = x1 + x5
                x13 = (x13 ^ x1).rotate_left(16)
                x9 = x9 + x13
                x5 = (x5 ^ x9).rotate_left(12)
                x1 = x1 + x5
                x13 = (x13 ^ x1).rotate_left(8)
                x9 = x9 + x13
                x5 = (x5 ^ x9).rotate_left(7)
                x2 = x2 + x6
                x14 = (x14 ^ x2).rotate_left(16)
                x10 = x10 + x14
                x6 = (x6 ^ x10).rotate_left(12)
                x2 = x2 + x6
                x14 = (x14 ^ x2).rotate_left(8)
                x10 = x10 + x14
                x6 = (x6 ^ x10).rotate_left(7)
                x3 = x3 + x7
                x15 = (x15 ^ x3).rotate_left(16)
                x11 = x11 + x15
                x7 = (x7 ^ x11).rotate_left(12)
                x3 = x3 + x7
                x15 = (x15 ^ x3).rotate_left(8)
                x11 = x11 + x15
                x7 = (x7 ^ x11).rotate_left(7)
                # the diagonals: (0, 5, 10, 15), (1, 6, 11, 12), (2, 7, 8, 13), (3, 4, 9, 14)
                x0 = x0 + x5
                x15 = (x15 ^ x0).rotate_left(16)
                x10 = x10 + x15
                x5 = (x5 ^ x10).rotate_left(12)
                x0 = x0 + x5
                x15 = (x15 ^ x0).rotate_left(8)
                x10 = x10 + x15
                x5 = (x5 ^ x10).rotate_left(7)
                x1 = x1 + x6
                x12 = (x12 ^ x1).rotate_left(16)
                x11 = x11 + x12
                x6 = (x6 ^ x11).rotate_left(12)
                x1 = x1 + x6
                x12 = (x12 ^ x1).rotate_left(8)
                x11 = x11 + x12
                x6 = (x6 ^ x11).rotate_left(7)
                x2 = x2 + x7
                x13 = (x13 ^ x2).rotate_left(16)
                x8 = x8 + x13
                x7 = (x7 ^ x8).rotate_left(12)
                x2 = x2 + x7
                x13 = (x13 ^ x2).rotate_left(8)
                x8 = x8 + x13
                x7 = (x7 ^ x8).rotate_left(7)
                x3 = x3 + x4
                x14 = (x14 ^ x3).rotate_left(16)
                x9 = x9 + x14
                x4 = (x4 ^ x9).rotate_left(12)
                x3 = x3 + x4
                x14 = (x14 ^ x3).rotate_left(8)
                x9 = x9 + x14
                x4 = (x4 ^ x9).rotate_left(7)
                n -= 2
            v[0] = x0 + i0
            v[1] = x1 + i1
            v[2] = x2 + i2
            v[3] = x3 + i3
            v[4] = x4 + i4
            v[5] = x5 + i5
            v[6] = x6 + i6
            v[7] = x7 + i7
            v[8] = x8 + i8
            v[9] = x9 + i9
            v[10] = x10 + i10
            v[11] = x11 + i11
            v[12] = x12 + i12
            v[13] = x13 + i13
            v[14] = x14 + i14
            v[15] = x15 + i15
            self.block = b.wrapping_add(uint64(8))
        self.index = 0

    def next_u32(var self) -> uint32:
        """The next word of the stream (`RngCore::next_u32`).

        returns: the word.
        """
        if self.rounds == 0:
            var s = self.block
            self.block = s.wrapping_mul(RANDOM_PCG_MUL).wrapping_add(self.stream)
            return __random_pcg_word(s)
        var w = self.index
        if w >= 128:
            self.__refill()
            w = 0
        self.index = w + 1
        unsafe:
            return self.buf[((w & 15) << 3) | (w >> 4)]

    def next_u64(var self) -> uint64:
        """The next two words, the first the low half (`RngCore::next_u64`).

        returns: the value.
        """
        var w = self.index
        if self.rounds != 0 and w < 127:
            self.index = w + 2
            unsafe:
                var lo = uint64(self.buf[((w & 15) << 3) | (w >> 4)])
                var w1 = w + 1
                return (uint64(self.buf[((w1 & 15) << 3) | (w1 >> 4)]) << 32) | lo
        var lo = uint64(self.next_u32())
        return (uint64(self.next_u32()) << 32) | lo

    def randbytes(var self, n: int) -> list[uint8]:
        """n bytes (`RngCore::fill_bytes`): each word's four bytes,
        little-endian; a last partial word is read whole (ChaCha and
        PCG32 alike read `ceil(n / 4)` words).

        n: the count.
        returns: the bytes.
        """
        var out: list[uint8] = []
        out.reserve(n)
        var left = n
        while left > 0:
            var w = self.next_u32()
            var k = 4 if left > 4 else left
            for i in range(k):
                out.append(uint8((w >> uint32(8 * i)) & uint32(255)))
            left -= k
        return out

    def random(var self) -> float:
        """A float in [0, 1) (`rng.gen::<f64>()`): `(next_u64 >> 11) * 2^-53`.

        returns: the float.
        """
        return float(self.next_u64() >> 11) * RANDOM_F64_SCALE

    def random_f32(var self) -> float32:
        """A float32 in [0, 1) (`rng.gen::<f32>()`): `(next_u32 >> 8) * 2^-24`.

        returns: the float32.
        """
        return float32(self.next_u32() >> 8) * RANDOM_F32_SCALE

    def uniform(var self, a: float, b: float) -> float:
        """A float in [a, b) (`rng.gen_range(a..b)` on f64,
        `UniformFloat::sample_single`): `v` in [1, 2) from 52 bits of a
        `next_u64`, `(v - 1) * (b - a) + a`, drawn again when it rounds to b.

        a: the low end.
        b: the high end, above a (b - a finite).
        returns: the float.
        """
        var scale = b - a
        if not (a < b) or scale - scale != 0.0:
            __random_float_error("uniform needs a < b, b - a finite", a, b)
        while true:
            var v = float_from_bits((self.next_u64() >> 12) | uint64(0x3ff0000000000000)) - 1.0
            var res = v * scale
            res = res + a
            if res < b:
                return res

    def randint(var self, a: int, b: int, bits: int = 64) -> int:
        """An int in [a, b], b included (`rng.gen_range(a..=b)`, Python's
        `randint`): `range = b - a + 1`, `zone = (range << leading_zeros(range))
        - 1`; a word `v` is taken when the low half of `v * range` is at
        most the zone, and gives `a +` its high half. The whole range
        (`range` 0 in the width) is one word.

        a: the lowest value.
        b: the highest value, at least a.
        bits: 64 for Rust's i64, u64, usize and isize (a `next_u64` a
            try), 32 for u32 and i32 (a `next_u32`; a and b within one
            of their ranges).
        returns: the int.
        """
        if a > b or not __random_fits(a, b, bits):
            __random_range_error("randint", a, b, b, bits)
        if bits == 64:
            var range = __random_bits(b.wrapping_sub(a)).wrapping_add(uint64(1))
            if range == 0:
                return __random_signed(self.next_u64())
            var zone = (range << range.leading_zeros()).wrapping_sub(uint64(1))
            while true:
                var v = self.next_u64()
                if v.wrapping_mul(range) <= zone:
                    return a.wrapping_add(__random_signed(v.mul_high(range)))
        var range32 = uint32((b - a + 1) & 0xffffffff)
        if range32 == 0:
            var w = self.next_u32()
            if a >= 0 or w < uint32(2147483648):
                return int(w)
            return int(w) - 4294967296
        var range = uint64(range32)
        var zone = uint64((range32 << range32.leading_zeros()).wrapping_sub(uint32(1)))
        while true:
            var p = uint64(self.next_u32()) * range
            if (p & RANDOM_U32_MAX) <= zone:
                return a + int(p >> 32)

    def randrange(var self, a: int, b: int, bits: int = 64) -> int:
        """An int in [a, b), b left out (`rng.gen_range(a..b)`, Python's
        `randrange(a, b)`): `randint(a, b - 1)`.

        a: the lowest value.
        b: above the highest value, more than a.
        bits: 64 or 32, as for `randint`.
        returns: the int.
        """
        if a >= b:
            __random_range_error("randrange", a, b, a - 1, bits)
        return self.randint(a, b - 1, bits)

    def gen_bool(var self, p: float) -> bool:
        """true with probability p (`rng.gen_bool(p)`, rand's
        `Bernoulli`): `next_u64 < p * 2^64`; p = 1 is true without a draw.

        p: the probability, in [0, 1].
        returns: the bool.
        """
        if not (p >= 0.0 and p < 1.0):
            if p == 1.0:
                return true
            __random_float_error("gen_bool's probability is not in [0, 1]", p, float("nan"))
        return self.next_u64() < uint64(p * RANDOM_TWO_64)

    def gen_ratio(var self, numerator: int, denominator: int) -> bool:
        """true with probability numerator / denominator (`rng.gen_ratio`,
        `Bernoulli::from_ratio` on u32): a `next_u64` below
        `(numerator / denominator) * 2^64`; equal ones are true without a draw.

        numerator: at most denominator, at least 0.
        denominator: above 0, at most 2^32 - 1.
        returns: the bool.
        """
        if numerator < 0 or numerator > denominator or denominator == 0 or denominator > 4294967295:
            panic(f"ValueError: gen_ratio({numerator}, {denominator}) is not a probability")
        if numerator == denominator:
            return true
        return self.next_u64() < uint64(float(numerator) / float(denominator) * RANDOM_TWO_64)

    def __index(var self, n: int) -> int:
        """rand's `gen_index`: a position below n, 32-bit draws when n fits u32.

        n: the length, at least 1.
        returns: the position.
        """
        if n <= 4294967295:
            return self.randint(0, n - 1, 32)
        return self.randint(0, n - 1)

    def choose[T: Clone](var self, xs: list[T]) -> Option[T]:
        """A copy of an element (`slice.choose(rng)`): at `gen_range(0..len)`,
        on u32 for a list shorter than 2^32; None for an empty list, with no draw.

        xs: the list.
        returns: the element.
        """
        if len(xs) == 0:
            return None
        return Some(xs[self.__index(len(xs))].clone())

    def choice[T: Clone](var self, xs: list[T]) -> T:
        """An element (Python's `choice`): `choose`'s, an empty list a panic.

        xs: the list, not empty.
        returns: the element.
        """
        if len(xs) == 0:
            panic("IndexError: Cannot choose from an empty sequence")
        return xs[self.__index(len(xs))].clone()

    def shuffle[T](var self, xs: var list[T]):
        """Shuffle in place (`slice.shuffle(rng)`, Fisher-Yates from the
        end): for i from len - 1 down to 1, swap i with `gen_index(i + 1)`.

        xs: the list.
        """
        var i = len(xs) - 1
        while i >= 1:
            var j = self.__index(i + 1)
            if j != i:
                xs.swap(i, j)
            i -= 1

    def sample(var self, n: int, k: int) -> list[int]:
        """k distinct ints of [0, n), in rand's order (`seq::index::sample(rng,
        n, k)`). rand's rule picks the algorithm from n and k (in f32
        arithmetic): below 163 values, Floyd's, or the in-place partial
        shuffle when k > 11 and n < (C1 + C0 * k) * k (C0 = 1.6, C1 = 10
        for n below 500,000; 8/45 and 70/9 above); from 163, the partial
        shuffle when n < C * k (C = 270, or 330/9 from 500,000), else
        rejection (a set of values drawn by `uniform_int(0, n, bits = 32)`).
        Floyd's with k below 50 gives its values fully shuffled; from 50
        it shuffles them after. Above 2^32 - 1, rejection with 64-bit draws.

        n: the length sampled from.
        k: the count, at most n.
        returns: the ints.
        """
        if k < 0 or k > n:
            panic(f"ValueError: Sample larger than population or is negative (sample({n}, {k}))")
        if n > 4294967295:
            return self.__sample_rejection(n, k, 64)
        var j = 0 if n < 500000 else 1
        var nf = float32(n)
        var kf = float32(k)
        if k < 163:
            var c0 = float32(1.6) if j == 0 else float32(8.0) / float32(45.0)
            var c1 = float32(10.0) if j == 0 else float32(70.0) / float32(9.0)
            if k > 11 and nf < (c1 + c0 * kf) * kf:
                return self.__sample_inplace(n, k)
            return self.__sample_floyd(n, k)
        var c = float32(270.0) if j == 0 else float32(330.0) / float32(9.0)
        if nf < c * kf:
            return self.__sample_inplace(n, k)
        return self.__sample_rejection(n, k, 32)

    def __sample_inplace(var self, n: int, k: int) -> list[int]:
        """rand's `sample_inplace`: 0 .. n, position i swapped with
        `gen_range(i..n)` on u32 for i below k, the first k kept.

        n: the length.
        k: the count.
        returns: the ints.
        """
        var idx: list[int] = []
        idx.reserve(n)
        for i in range(n):
            idx.append(i)
        for i in range(k):
            var j = self.randint(i, n - 1, 32)
            if j != i:
                idx.swap(i, j)
        return idx[0:k]

    def __sample_floyd(var self, n: int, k: int) -> list[int]:
        """rand's `sample_floyd`: for j from n - k to n - 1, t =
        `gen_range(0..=j)` on u32; a t not taken is pushed; a t taken
        makes j go in, at t's place below 50 values, at the end from 50,
        and then the list is shuffled (i from k - 1 down to 1 swapped
        with `gen_range(0..=i)`).

        n: the length.
        k: the count.
        returns: the ints.
        """
        var shuffled = k < 50
        var out: list[int] = []
        out.reserve(k)
        for j in range(n - k, n):
            var t = self.randint(0, j, 32)
            var at = -1
            for q in range(len(out)):
                if out[q] == t:
                    at = q
                    break
            if at < 0:
                out.append(t)
            elif shuffled:
                out.insert(at, j)
            else:
                out.append(j)
        if not shuffled:
            var i = k - 1
            while i >= 1:
                var q = self.randint(0, i, 32)
                if q != i:
                    out.swap(i, q)
                i -= 1
        return out

    def __sample_rejection(var self, n: int, k: int, bits: int) -> list[int]:
        """rand's `sample_rejection`: draws of `Uniform::new(0, n)`, a value
        taken already drawn again.

        n: the length.
        k: the count.
        bits: the draws' width (32 for u32, 64 for usize).
        returns: the ints in the order drawn.
        """
        var d = uniform_int(0, n, false, bits)
        var seen: set[int] = set()
        var out: list[int] = []
        out.reserve(k)
        for i in range(k):
            var p = d.sample(self)
            while p in seen:
                p = d.sample(self)
            seen.add(p)
            out.append(p)
        return out

    def choose_multiple[T: Clone](var self, xs: list[T], k: int) -> list[T]:
        """min(k, len) distinct elements (`slice.choose_multiple(rng, k)`):
        those at `sample(len, min(k, len))`'s positions, in its order.

        xs: the list.
        k: the count wanted.
        returns: the elements.
        """
        var m = k if k < len(xs) else len(xs)
        var out: list[T] = []
        for i in self.sample(len(xs), m):
            out.append(xs[i].clone())
        return out

    def word_pos(self) -> int:
        """ChaCha: the position of the next word in the stream (`get_word_pos`).

        returns: the words read since block 0.
        """
        if self.rounds == 0:
            panic("ValueError: word_pos is ChaCha's (a Pcg32 has no position)")
        return (
            __random_signed(self.block.wrapping_sub(uint64(8)).wrapping_mul(uint64(16)))
            + self.index
        )

    def set_word_pos(var self, pos: int):
        """ChaCha: read from word pos on (`set_word_pos`); the buffer then
        starts at that word's block.

        pos: the position, at least 0.
        """
        if self.rounds == 0:
            panic("ValueError: set_word_pos is ChaCha's (a Pcg32 has no position)")
        if pos < 0:
            panic(f"ValueError: a word position is at least 0, not {pos}")
        self.block = uint64(pos / 16)
        self.__refill()
        self.index = pos % 16

    def get_stream(self) -> uint64:
        """ChaCha: the stream number (`get_stream`).

        returns: the stream.
        """
        if self.rounds == 0:
            panic("ValueError: get_stream is ChaCha's")
        return self.stream

    def set_stream(var self, stream: uint64):
        """ChaCha: read stream `stream` of the key from the same word
        position on (`set_stream`): one of 2^64 independent streams, a
        task's own when each task sets its number on a clone.

        stream: the stream number.
        """
        if self.rounds == 0:
            panic("ValueError: set_stream is ChaCha's (pcg32_new takes a stream)")
        self.stream = stream
        if self.index != 128:
            self.set_word_pos(self.word_pos())
