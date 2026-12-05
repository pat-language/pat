# names: Hasher siphasher13 siphasher24 fnv1a64_hasher siphash13 siphash24 fnv1a64
"""std.hash: SipHash-1-3, SipHash-2-4 and FNV-1a 64, the hashes of Rust's
`Hasher`s.

A `Hasher` takes bytes as Rust's `Hasher` does (`write`, `write_u8` to
`write_u64`, `write_i8` to `write_i64`, `write_usize`: an integer's
little-endian bytes; `write_str`: the bytes, then 0xff) and `finish`
gives Rust's 64-bit hash: `siphasher13()` is Rust's `DefaultHasher`
(`HashMap`'s hasher, SipHash-1-3 with keys 0 and 0), `siphasher24()`
std's deprecated `SipHasher`, `fnv1a64_hasher()` the fnv crate's
`FnvHasher`. A hash depends on the bytes only, not on how they were
split between writes. Checked against Rust by
tests/data/hash/expected.txt.

SipHash (Aumasson and Bernstein, 2012): the message in 8-byte
little-endian words, each compressed by `v3 ^= m`, c rounds, `v0 ^= m`;
a last word holding the message's length in its top byte and the
remaining bytes below; then `v2 ^= 0xff`, d rounds, and the hash is
`v0 ^ v1 ^ v2 ^ v3`. SipHash-c-d is SipHash-1-3 or SipHash-2-4.
"""

HASH_FNV_OFFSET: uint64 = 0xcbf29ce484222325
HASH_FNV_PRIME: uint64 = 0x100000001b3

class Hasher:
    """A hash being computed: SipHash-1-3, SipHash-2-4 or FNV-1a 64.

    Make one with `siphasher13`, `siphasher24` or `fnv1a64_hasher`.

    c: SipHash's rounds a word: 1 (SipHash-1-3) or 2 (SipHash-2-4); 0 for FNV-1a.
    v0, v1, v2, v3: SipHash's state; v0 is FNV-1a's hash.
    tail: SipHash: the bytes not yet compressed, little-endian in the low bits.
    ntail: how many (0 to 7).
    length: SipHash: the bytes written so far.
    """
    c: int
    v0: uint64
    v1: uint64
    v2: uint64
    v3: uint64
    tail: uint64
    ntail: int
    length: int

    def sip_round(var self):
        """One SipRound."""
        self.v0 = self.v0.wrapping_add(self.v1)
        self.v1 = self.v1.rotate_left(13) ^ self.v0
        self.v0 = self.v0.rotate_left(32)
        self.v2 = self.v2.wrapping_add(self.v3)
        self.v3 = self.v3.rotate_left(16) ^ self.v2
        self.v0 = self.v0.wrapping_add(self.v3)
        self.v3 = self.v3.rotate_left(21) ^ self.v0
        self.v2 = self.v2.wrapping_add(self.v1)
        self.v1 = self.v1.rotate_left(17) ^ self.v2
        self.v2 = self.v2.rotate_left(32)

    def compress(var self, m: uint64):
        """Compress one 8-byte word into SipHash's state.

        m: the word, its bytes little-endian.
        """
        self.v3 = self.v3 ^ m
        self.sip_round()
        if self.c == 2:
            self.sip_round()
        self.v0 = self.v0 ^ m

    def byte(var self, b: uint8):
        """Take one byte.

        b: the byte.
        """
        if self.c == 0:
            self.v0 = (self.v0 ^ uint64(b)).wrapping_mul(HASH_FNV_PRIME)
            return
        self.tail = self.tail | (uint64(b) << (8 * self.ntail))
        self.ntail += 1
        self.length += 1
        if self.ntail == 8:
            self.compress(self.tail)
            self.tail = 0
            self.ntail = 0

    def word(var self, v: uint64, n: int):
        """Take an integer's n low bytes, little-endian (Rust's `write_u64`, `write_u32`, ...).

        v: the integer's bits.
        n: its width in bytes: 1, 2, 4 or 8.
        """
        if self.c == 0:
            for k in range(n):
                self.v0 = (self.v0 ^ ((v >> (8 * k)) & 0xff)).wrapping_mul(HASH_FNV_PRIME)
            return
        self.length += n
        var b = 8 * self.ntail
        if self.ntail + n < 8:
            self.tail = self.tail | (v << b)
            self.ntail += n
            return
        # the tail completed by v's low bytes, compressed; v's other bytes the new tail
        self.compress(self.tail | (v << b))
        var used = 8 - self.ntail
        self.ntail = self.ntail + n - 8
        self.tail = 0 if used == 8 else ((v >> (8 * used)) & ((uint64(1) << (8 * self.ntail)) - 1))

    def write(var self, data: list[uint8]):
        """Take bytes (Rust's `Hasher::write`).

        data: the bytes.
        """
        var n = len(data)
        var i = 0
        if self.c == 0:
            var h = self.v0
            while i < n:
                h = (h ^ uint64(data[i])).wrapping_mul(HASH_FNV_PRIME)
                i += 1
            self.v0 = h
            return
        while self.ntail != 0 and i < n:
            self.byte(data[i])
            i += 1
        while i + 8 <= n:
            var m: uint64 = 0
            for k in range(8):
                m = m | (uint64(data[i + k]) << (8 * k))
            self.compress(m)
            self.length += 8
            i += 8
        while i < n:
            self.byte(data[i])
            i += 1

    def write_str(var self, s: str):
        """Take a string as Rust's `str::hash` gives it: its UTF-8 bytes, then the byte 0xff.

        s: the string.
        """
        var n = s.byte_len()
        unsafe:
            var p = s.text_ptr()
            var i = 0
            if self.c == 0:
                var h = self.v0
                while i < n:
                    h = (h ^ uint64(p[i])).wrapping_mul(HASH_FNV_PRIME)
                    i += 1
                self.v0 = h
            else:
                while self.ntail != 0 and i < n:
                    self.byte(p[i])
                    i += 1
                while i + 8 <= n:
                    var m: uint64 = 0
                    for k in range(8):
                        m = m | (uint64(p[i + k]) << (8 * k))
                    self.compress(m)
                    self.length += 8
                    i += 8
                while i < n:
                    self.byte(p[i])
                    i += 1
        self.byte(0xff)

    def write_u8(var self, v: uint8):
        """Take a byte (Rust's `write_u8`; a `bool` is one, 0 or 1).

        v: the byte.
        """
        self.byte(v)

    def write_u16(var self, v: uint16):
        """Take a uint16's 2 bytes, little-endian (Rust's `write_u16`).

        v: the integer.
        """
        self.word(uint64(v), 2)

    def write_u32(var self, v: uint32):
        """Take a uint32's 4 bytes, little-endian (Rust's `write_u32`; a `char` is its code point so).

        v: the integer.
        """
        self.word(uint64(v), 4)

    def write_u64(var self, v: uint64):
        """Take a uint64's 8 bytes, little-endian (Rust's `write_u64`).

        v: the integer.
        """
        self.word(v, 8)

    def write_usize(var self, v: int):
        """Take an int as Rust's `write_usize` on a 64-bit target: its 8 bytes, little-endian (a
        length, as Rust hashes a slice's or a map's before its elements).

        v: the integer, 0 or more.
        """
        self.word(uint64(v), 8)

    def write_i8(var self, v: int8):
        """Take an int8's byte, two's complement (Rust's `write_i8`).

        v: the integer.
        """
        self.word(uint64(int(v)) if v >= 0 else uint64(int(v) + 256), 1)

    def write_i16(var self, v: int16):
        """Take an int16's 2 bytes, two's complement, little-endian (Rust's `write_i16`).

        v: the integer.
        """
        self.word(uint64(int(v)) if v >= 0 else uint64(int(v) + 65536), 2)

    def write_i32(var self, v: int32):
        """Take an int32's 4 bytes, two's complement, little-endian (Rust's `write_i32`).

        v: the integer.
        """
        self.word(uint64(int(v)) if v >= 0 else uint64(int(v) + 4294967296), 4)

    def write_i64(var self, v: int):
        """Take an int's 8 bytes, two's complement, little-endian (Rust's `write_i64`, and
        `write_isize` on a 64-bit target).

        v: the integer.
        """
        var u: uint64 = 0
        if v >= 0:
            u = uint64(v)
        else:
            u = uint64(-(v + 1)) ^ 0xffffffffffffffff
        self.word(u, 8)

    @trait(Clone)
    def clone(self) -> Hasher:
        """An independent copy, at the same point of the message (Rust's `Clone`).

        returns: the copy.
        """
        return Hasher(
            self.c,
            self.v0,
            self.v1,
            self.v2,
            self.v3,
            self.tail,
            self.ntail,
            self.length,
        )

    def finish(self) -> uint64:
        """The hash of the bytes taken so far (Rust's `Hasher::finish`); the hasher is unchanged
        and takes more bytes after.

        returns: the 64-bit hash.
        """
        if self.c == 0:
            return self.v0
        var s = Hasher(self.c, self.v0, self.v1, self.v2, self.v3, 0, 0, 0)
        s.compress((uint64(self.length & 0xff) << 56) | self.tail)
        s.v2 = s.v2 ^ 0xff
        s.sip_round()
        s.sip_round()
        s.sip_round()
        if self.c == 2:
            s.sip_round()
        return s.v0 ^ s.v1 ^ s.v2 ^ s.v3

def __hash_sip(c: int, k0: uint64, k1: uint64) -> Hasher:
    """A SipHash hasher at its start.

    c: the rounds a word: 1 or 2.
    k0, k1: the key's two halves.
    returns: the hasher.
    """
    return Hasher(
        c,
        k0 ^ 0x736f6d6570736575,
        k1 ^ 0x646f72616e646f6d,
        k0 ^ 0x6c7967656e657261,
        k1 ^ 0x7465646279746573,
        0,
        0,
        0,
    )

def siphasher13(k0: uint64 = 0, k1: uint64 = 0) -> Hasher:
    """A SipHash-1-3 hasher: `SipHasher13::new_with_keys(k0, k1)`; with keys 0 and 0, Rust's
    `DefaultHasher::new()`.

    k0, k1: the key's two halves (its bytes 0 to 7 and 8 to 15, little-endian).
    returns: the hasher.
    """
    return __hash_sip(1, k0, k1)

def siphasher24(k0: uint64 = 0, k1: uint64 = 0) -> Hasher:
    """A SipHash-2-4 hasher: `SipHasher24::new_with_keys(k0, k1)`; with keys 0 and 0, std's
    deprecated `SipHasher::new()`.

    k0, k1: the key's two halves (its bytes 0 to 7 and 8 to 15, little-endian).
    returns: the hasher.
    """
    return __hash_sip(2, k0, k1)

def fnv1a64_hasher() -> Hasher:
    """An FNV-1a 64 hasher: the fnv crate's `FnvHasher::default()` (offset basis
    0xcbf29ce484222325, prime 0x100000001b3).

    returns: the hasher.
    """
    return Hasher(0, HASH_FNV_OFFSET, 0, 0, 0, 0, 0, 0)

def siphash13(data: list[uint8], k0: uint64 = 0, k1: uint64 = 0) -> uint64:
    """SipHash-1-3 of bytes: `siphasher13(k0, k1)` given `data`, finished; with keys 0 and 0,
    what Rust's `DefaultHasher` gives for `h.write(data)`.

    data: the message.
    k0, k1: the key's two halves.
    returns: the 64-bit hash.
    """
    var h = siphasher13(k0, k1)
    h.write(data)
    return h.finish()

def siphash24(data: list[uint8], k0: uint64 = 0, k1: uint64 = 0) -> uint64:
    """SipHash-2-4 of bytes: `siphasher24(k0, k1)` given `data`, finished (the SipHash paper's
    64-bit tag).

    data: the message.
    k0, k1: the key's two halves.
    returns: the 64-bit hash.
    """
    var h = siphasher24(k0, k1)
    h.write(data)
    return h.finish()

def fnv1a64(data: list[uint8]) -> uint64:
    """FNV-1a 64 of bytes: each byte xored into the hash, which is then multiplied by the prime.

    data: the message.
    returns: the 64-bit hash.
    """
    var h = fnv1a64_hasher()
    h.write(data)
    return h.finish()
