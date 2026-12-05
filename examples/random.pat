"""std.random: Rust's rand draws, bit for bit.

Prints the lines tests/data/random/gen (a Rust program on rand 0.8.5,
rand_chacha 0.3.1, rand_core 0.6.4 and rand_pcg 0.3.1) writes into
tests/data/random/expected.txt; the test random_matches_rand compares
every mode with it. Each section draws from one generator in sequence,
so a draw that reads a word too many or too few shifts every later
line of its section. Floats are written as their bits in hex.
"""

from std.random import (
    Rng,
    UniformInt,
    chacha8,
    chacha12,
    chacha20,
    chacha_from_key,
    pcg32,
    pcg32_new,
    uniform_int,
)

I64_MIN = -9223372036854775807 - 1
I64_MAX = 9223372036854775807
I32_MIN = -2147483648
U64_MAX: uint64 = 0xffffffffffffffff

def join(xs: list[int]) -> str:
    """Ints separated by spaces.

    xs: the ints.
    returns: the text.
    """
    return " ".join([str(x) for x in xs])

def words(name: str, seed: uint64, r: var Rng):
    """1,000 words, ten a line.

    name: the generator's name.
    seed: its seed.
    r: the generator.
    """
    for line in range(100):
        var ws: list[str] = []
        for i in range(10):
            ws.append(str(r.next_u32()))
        print(f"{name} {seed} {line * 10}: " + " ".join(ws))

def first(r: var Rng, n: int) -> str:
    """The next n words.

    r: the generator.
    n: the count.
    returns: them, separated by spaces.
    """
    var ws: list[str] = []
    for i in range(n):
        ws.append(str(r.next_u32()))
    return " ".join(ws)

def mixed(name: str, r: var Rng):
    """next_u32 and next_u64 mixed: a u64 read across the buffer's end.

    name: the generator's name.
    r: the generator.
    """
    for line in range(20):
        var vs: list[str] = []
        for i in range(5):
            vs.append(str(r.next_u32()))
            vs.append(str(r.next_u64()))
            vs.append(str(r.next_u64()))
        print(f"mixed {name} {line}: " + " ".join(vs))

def bytes_of(name: str, r: var Rng):
    """randbytes of several lengths, then one word.

    name: the generator's name.
    r: the generator.
    """
    for n in [0, 1, 3, 4, 5, 7, 8, 9, 13, 16, 33, 255, 256, 300]:
        var hex = ""
        for b in r.randbytes(n):
            hex += f"{b:02x}"
        print(f"bytes {name} {n}: {hex} {r.next_u32()}")

def generators():
    """The words of each generator, its keys, streams and positions."""
    var seeds: list[uint64] = [0, 1, 42, U64_MAX]
    for seed in seeds:
        var a = chacha8(seed)
        words("chacha8", seed, a)
        var b = chacha12(seed)
        words("chacha12", seed, b)
        var c = chacha20(seed)
        words("chacha20", seed, c)
        var d = pcg32(seed)
        words("pcg32", seed, d)
    var key: list[uint8] = []
    for i in range(32):
        key.append(uint8(i))
    for rounds in [8, 12, 20]:
        var r = chacha_from_key(key, rounds)
        print(f"key chacha{rounds}: {first(r, 20)}")
    var states: list[tuple[uint64, uint64]] = [
        (0, 0),
        (0xcafef00dd15ea5e5, 0xa02bdbf7bb3c0a7),
        (U64_MAX, U64_MAX),
    ]
    for state, stream in states:
        var r = pcg32_new(state, stream)
        print(f"pcg32_new {state} {stream}: {first(r, 20)}")
    var m8 = chacha8(7)
    mixed("chacha8", m8)
    var m20 = chacha20(7)
    mixed("chacha20", m20)
    var mp = pcg32(7)
    mixed("pcg32", mp)
    var b8 = chacha8(8)
    bytes_of("chacha8", b8)
    var bp = pcg32(8)
    bytes_of("pcg32", bp)
    var r = chacha8(9)
    r.set_stream(5)
    print(f"stream 5 fresh: {first(r, 20)} pos {r.word_pos()}")
    first(r, 50)
    r.set_stream(9)
    print(f"stream 9 at 70: {first(r, 20)} pos {r.word_pos()} stream {r.get_stream()}")
    r.set_word_pos(1000003)
    print(f"word_pos 1000003: {first(r, 20)} pos {r.word_pos()}")
    r.set_word_pos(127)
    var us: list[str] = []
    for i in range(3):
        us.append(str(r.next_u64()))
    print("word_pos 127 u64: " + " ".join(us) + f" pos {r.word_pos()}")
    var t = chacha20(9)
    t.set_stream(U64_MAX)
    t.set_word_pos(64 * 1000 + 5)
    print(f"chacha20 stream max pos 64005: {first(t, 20)} pos {t.word_pos()}")

def ranges():
    """randrange and randint (64 and 32 bits), and uniform_int."""
    var spans: list[uint64] = [
        1,
        2,
        3,
        6,
        7,
        10,
        100,
        1000,
        1000000007,
        2147483647,
        2147483648,
        2147483649,
        4294967295,
        4294967296,
        4294967297,
        9007199254740993,
        4611686018427387907,
        9223372036854775807,
        9223372036854775808,
        9223372036854775809,
        18446744073709551614,
        U64_MAX,
    ]
    var r = chacha8(2024)
    for low in [0, -5, I64_MIN, 1099511627776]:
        for span in spans:
            # the span's values from low, where they fit; an exclusive
            # bound only below I64_MAX
            var above = uint64(I64_MAX - low) if low >= 0 else uint64(I64_MAX) + uint64(-(low + 1)) + 1
            if span - 1 > above:
                continue
            var hi_incl = low + int(span - 1) if span - 1 <= uint64(I64_MAX) else low.wrapping_add(I64_MAX).wrapping_add(int(span - 1 - uint64(I64_MAX)))
            if span - 1 < above:
                var h = hi_incl + 1
                var vs: list[int] = []
                for i in range(12):
                    vs.append(r.randrange(low, h))
                print(f"randrange {low} {h}: {join(vs)}")
            var vs: list[int] = []
            for i in range(12):
                vs.append(r.randint(low, hi_incl))
            print(f"randint {low} {hi_incl}: {join(vs)}")
    var whole: list[int] = []
    for i in range(12):
        whole.append(r.randint(I64_MIN, I64_MAX))
    print(f"randint {I64_MIN} {I64_MAX}: {join(whole)}")
    var spans32 = [
        1,
        2,
        3,
        6,
        7,
        10,
        100,
        1000,
        1000000007,
        2147483647,
        2147483648,
        2147483649,
        4294967295,
        4294967296,
    ]
    var p = pcg32(2025)
    for span in spans32:
        var vs: list[int] = []
        if span < 4294967296:
            for i in range(12):
                vs.append(p.randrange(0, span, 32))
            print(f"randrange32 0 {span}: {join(vs)}")
        vs = []
        for i in range(12):
            vs.append(p.randint(0, span - 1, 32))
        print(f"randint32 0 {span - 1}: {join(vs)}")
        vs = []
        var h = I32_MIN + span - 1
        for i in range(12):
            vs.append(p.randint(I32_MIN, h, 32))
        print(f"randint32 {I32_MIN} {h}: {join(vs)}")
        if span <= 2147483648:
            vs = []
            for i in range(12):
                vs.append(p.randrange(-7, -7 + span, 32))
            print(f"randrange32 -7 {-7 + span}: {join(vs)}")
    var q = chacha12(2026)
    var pairs = [
        (0, 1),
        (0, 6),
        (-3, 1000),
        (0, 1000000007),
        (0, 8589934592),
        (I64_MIN, I64_MAX),
        (5, 4611686018427387911),
    ]
    for a, b in pairs:
        var d = uniform_int(a, b)
        var vs: list[int] = []
        for i in range(12):
            vs.append(d.sample(q))
        print(f"uniform_int {a} {b}: {join(vs)}")
    var pairs32 = [(0, 1), (0, 6), (3, 1000), (0, 1000000007), (0, 3000000000), (0, 4294967295)]
    for a, b in pairs32:
        var d = uniform_int(a, b, bits = 32)
        var vs: list[int] = []
        for i in range(12):
            vs.append(d.sample(q))
        print(f"uniform_int32 {a} {b}: {join(vs)}")
    var incl: list[tuple[str, UniformInt, int, int]] = [
        (
            "uniform_int32_incl",
            uniform_int(0, 4294967295, inclusive = true, bits = 32),
            0,
            4294967295,
        ),
        ("uniform_int_incl", uniform_int(I64_MIN, I64_MAX, inclusive = true), I64_MIN, I64_MAX),
        (
            "uniform_int32_incl",
            uniform_int(I32_MIN, 2147483647, inclusive = true, bits = 32),
            I32_MIN,
            2147483647,
        ),
    ]
    for name, d, a, b in incl:
        var vs: list[int] = []
        for i in range(6):
            vs.append(d.sample(q))
        print(f"{name} {a} {b}: {join(vs)}")

def booleans():
    """gen_bool and gen_ratio."""
    var r = chacha8(2027)
    var ps = [
        0.0,
        1.0,
        0.5,
        0.1,
        1.0 / 3.0,
        0.75,
        0.999999,
        1e-300,
        1.0 - 2.220446049250313e-16 / 2.0,
        1.0 - 2.220446049250313e-16,
        5e-324,
        0.25,
    ]
    for p in ps:
        var bs = ""
        for i in range(40):
            bs += "1" if r.gen_bool(p) else "0"
        print(f"gen_bool {p.to_bits():016x}: {bs} {r.next_u32()}")
    for n, d in [(0, 1), (1, 1), (1, 3), (2, 3), (7, 10), (4294967294, 4294967295)]:
        var bs = ""
        for i in range(40):
            bs += "1" if r.gen_ratio(n, d) else "0"
        print(f"gen_ratio {n} {d}: {bs} {r.next_u32()}")

def floats():
    """random, random_f32 and uniform."""
    var r = chacha20(2028)
    for line in range(10):
        var vs: list[str] = []
        for i in range(10):
            vs.append(f"{r.random().to_bits():016x}")
        print(f"random {line}: " + " ".join(vs))
    for line in range(5):
        var vs: list[str] = []
        for i in range(10):
            vs.append(f"{r.random_f32().to_bits():08x}")
        print(f"random_f32 {line}: " + " ".join(vs))
    var bounds = [
        (0.0, 1.0),
        (-1.0, 1.0),
        (10.0, 20.5),
        (-1e-300, 1e-300),
        (1.0, 1.0 + 2.220446049250313e-16),
        (0.0, 5e-324),
        (-3.5, -3.25),
        (1e300, 1.5e300),
        (100.0, 100.00000000000003),
    ]
    for a, b in bounds:
        var vs: list[str] = []
        for i in range(10):
            vs.append(f"{r.uniform(a, b).to_bits():016x}")
        print(
            f"uniform {a.to_bits():016x} {b.to_bits():016x}: " + " ".join(vs) + f" {r.next_u32()}",
        )

def sequences():
    """shuffle, choose, sample and choose_multiple."""
    var r = chacha8(2029)
    for n in [0, 1, 2, 3, 10, 100, 1000]:
        var xs: list[int] = []
        for i in range(n):
            xs.append(i)
        r.shuffle(xs)
        var sum = 0
        for i in range(n):
            sum += i * xs[i]
        print(f"shuffle {n}: {join(xs[0:40])} sum {sum} {r.next_u32()}")
    for n in [1, 2, 5, 1000, 100000]:
        var xs: list[int] = []
        for i in range(n):
            xs.append(i * 7)
        var vs: list[int] = []
        for i in range(12):
            vs.append(r.choose(xs).unwrap())
        print(f"choose {n}: {join(vs)}")
    var empty: list[int] = []
    print("choose 0: " + ("None" if r.choose(empty).is_none() else "Some"))
    var cases = [
        (0, 0),
        (1, 0),
        (1, 1),
        (5, 5),
        (10, 3),
        (1000, 11),
        (1000, 12),
        (100, 12),
        (100, 20),
        (1000, 49),
        (1000, 50),
        (10000, 60),
        (6359, 60),
        (6360, 60),
        (1000, 500),
        (1000, 1000),
        (53999, 200),
        (54000, 200),
        (100000, 300),
        (600000, 20),
        (1000000, 100),
        (600000, 5000),
        (500000, 20000),
        (4294967295, 7),
        (4294967301, 5),
    ]
    for n, k in cases:
        var vs = r.sample(n, k)
        var sum = 0
        for i in range(len(vs)):
            sum += (i + 1) * vs[i]
        print(f"sample {n} {k}: {join(vs[0:30])} sum {sum} {r.next_u32()}")
    var sq: list[int] = []
    for i in range(200):
        sq.append(i * i)
    for k in [0, 1, 5, 50, 199, 200, 300]:
        var vs = r.choose_multiple(sq, k)
        print(f"choose_multiple 200 {k}: {join(vs[0:30])} n {len(vs)} {r.next_u32()}")

def main():
    """Every section, in the reference's order."""
    generators()
    ranges()
    booleans()
    floats()
    sequences()
