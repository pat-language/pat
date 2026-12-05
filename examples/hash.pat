"""std.hash: Rust's SipHash-1-3, SipHash-2-4 and FNV-1a 64, bit for bit.

Prints the lines tests/data/hash (a Rust program on std's
`DefaultHasher` and `SipHasher`, siphasher 1.0.3 and fnv 1.0.7) writes
into tests/data/hash/expected.txt; the test hash_matches_rust compares
every mode with it. Each line gives five hashes: SipHash-1-3 with keys
0 and 0 (`DefaultHasher`), SipHash-1-3 keyed, SipHash-2-4 with keys 0
and 0, SipHash-2-4 keyed, FNV-1a 64.
"""

from std.hash import Hasher, fnv1a64, fnv1a64_hasher, siphash13, siphash24, siphasher13, siphasher24

K0: uint64 = 0x0706050403020100
K1: uint64 = 0x0f0e0d0c0b0a0908

class SplitMix:
    """splitmix64, the Rust program's generator of random cases.

    s: the state.
    """
    s: uint64

    def next(var self) -> uint64:
        """The next word.

        returns: it.
        """
        self.s = self.s.wrapping_add(0x9e3779b97f4a7c15)
        var z = self.s
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9)
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb)
        return z ^ (z >> 31)

def hashers(k0: uint64, k1: uint64) -> list[Hasher]:
    """The five hashers, keyed with (k0, k1) where they take keys.

    k0, k1: the key.
    returns: them, in the lines' order.
    """
    return [
        siphasher13(),
        siphasher13(k0, k1),
        siphasher24(),
        siphasher24(k0, k1),
        fnv1a64_hasher(),
    ]

def finished(hs: list[Hasher]) -> str:
    """The hashers' hashes.

    hs: the hashers.
    returns: their hashes, separated by spaces.
    """
    return " ".join([str(h.finish()) for h in hs])

def one_shot(msg: list[uint8], k0: uint64, k1: uint64) -> str:
    """The five hashes of a message by the one-shot functions.

    msg: the message.
    k0, k1: the key.
    returns: the hashes, separated by spaces.
    """
    var hs = [
        siphash13(msg),
        siphash13(msg, k0, k1),
        siphash24(msg),
        siphash24(msg, k0, k1),
        fnv1a64(msg),
    ]
    return " ".join([str(h) for h in hs])

def ints(h: var Hasher, lead: int):
    """The integer writes after `lead` bytes.

    h: the hasher.
    lead: the bytes before (0 to 8).
    """
    for i in range(lead):
        h.write_u8(uint8(i + 200))
    h.write_u64(0x0123456789abcdef)
    h.write_u8(0xab)
    h.write_u16(0xbeef)
    h.write_u32(0xdeadbeef)
    h.write_i8(-1)
    h.write_i16(-2)
    h.write_i32(-3)
    h.write_i64(-4)
    h.write_usize(5)
    h.write_i64(-9223372036854775807 - 1)
    h.write_u64(0xffffffffffffffff)
    h.write_i32(-2147483648)
    h.write_u16(1)

def model_hash(feats: list[(int, int)]) -> uint64:
    """A Rust model's hash: a `BTreeMap<usize, i8>` of features (its length, then each index
    and coefficient by increasing index) and `betas: None` (its discriminant 0 as an isize),
    into `DefaultHasher`.

    feats: the (index, coefficient) pairs, by increasing index.
    returns: the hash.
    """
    var h = siphasher13()
    h.write_usize(len(feats))
    for f in feats:
        h.write_usize(f[0])
        h.write_i8(int8(f[1]))
    h.write_i64(0)
    return h.finish()

def main():
    """Print each section's lines."""
    # the bytes 0, 1, ..., n-1 (SipHash-2-4 keyed: the SipHash paper's test vectors)
    for n in range(65):
        var msg = [uint8(i) for i in range(n)]
        var line = one_shot(msg, K0, K1)
        var hs = hashers(K0, K1)
        for j in range(len(hs)):
            hs[j].write(msg)
        assert finished(hs) == line
        print(f"bytes {n}: {line}")
    # random messages and keys
    var r = SplitMix(1)
    for i in range(60):
        var k0 = r.next()
        var k1 = r.next()
        var n = int(r.next() % 300)
        var msg = [uint8(r.next() & 0xff) for _ in range(n)]
        print(f"random {i} {k0} {k1} {n}: {one_shot(msg, k0, k1)}")
    # a message written in pieces of every size
    var msg = [uint8((i * 37 + 11) & 0xff) for i in range(100)]
    for c in range(1, 18):
        var hs = hashers(K0, K1)
        for j in range(len(hs)):
            var i = 0
            while i < len(msg):
                hs[j].write(msg[i:min(i + c, len(msg))])
                i += c
        print(f"pieces {c}: {finished(hs)}")
    # str: its bytes, then 0xff
    for s in [
        "",
        "a",
        "abc",
        "hello world",
        "héllo",
        "0123456789abcdef",
        "π≈3.14159, ∑ 𝄞",
        "model 105:1,1317:1",
    ]:
        var hs = hashers(K0, K1)
        for j in range(len(hs)):
            hs[j].write_str(s)
        print(f"str \"{s}\": {finished(hs)}")
    var hs = hashers(K0, K1)
    for j in range(len(hs)):
        hs[j].write_str("ab")
        hs[j].write_str("c")
    print(f"str pair: {finished(hs)}")
    # the integer writes, at every alignment of the tail
    for lead in range(9):
        hs = hashers(K0, K1)
        for j in range(len(hs)):
            ints(hs[j], lead)
        print(f"ints {lead}: {finished(hs)}")
    # Rust's Hash of values: Vec<i64>, Vec<u8>, a tuple, Some and None
    hs = hashers(K0, K1)
    for j in range(len(hs)):
        hs[j].write_usize(3)
        hs[j].write_i64(1)
        hs[j].write_i64(-2)
        hs[j].write_i64(3)
    print(f"hash vec_i64: {finished(hs)}")
    hs = hashers(K0, K1)
    for j in range(len(hs)):
        hs[j].write_usize(5)
        hs[j].write([1, 2, 3, 4, 5])
    print(f"hash vec_u8: {finished(hs)}")
    hs = hashers(K0, K1)
    for j in range(len(hs)):
        hs[j].write_u32(7)
        hs[j].write_i16(-1)
        hs[j].write_u8(1)
        hs[j].write_u32(120)  # 'x'
    print(f"hash tuple: {finished(hs)}")
    hs = hashers(K0, K1)
    for j in range(len(hs)):
        hs[j].write_i64(1)
        hs[j].write_u64(42)
    print(f"hash some: {finished(hs)}")
    hs = hashers(K0, K1)
    for j in range(len(hs)):
        hs[j].write_i64(0)
    print(f"hash none: {finished(hs)}")
    # finish leaves the hasher as it was
    var out: list[str] = []
    for h in hashers(K0, K1):
        var g = h.clone()
        g.write([97, 98, 99])
        out.append(str(g.finish()))
        g.write_u64(9)
        out.append(str(g.finish()))
    print("finish twice: " + " ".join(out))
    # a population's models
    var models: list[list[(int, int)]] = [
        [(105, 1), (1317, 1)],
        [(172, 1)],
        [(14, -1), (31, 1)],
        [(161, -1), (706, 1)],
        [(52, -4)],
        [(703, -4), (1133, -4)],
        [(53, 1), (122, 1), (187, 1), (967, 1)],
        [],
    ]
    for m in models:
        var text = ",".join([f"{f[0]}:{f[1]}" for f in m])
        print(f"model {text}: {model_hash(m)}")
    # a feature index of usize::MAX: its 8 bytes all 0xff
    var h = siphasher13()
    h.write_usize(2)
    h.write_usize(0)
    h.write_i8(-128)
    h.write_u64(0xffffffffffffffff)
    h.write_i8(127)
    h.write_i64(0)
    print(f"model 0:-128,18446744073709551615:127: {h.finish()}")
