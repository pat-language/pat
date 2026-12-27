"""Tables whose elements are constant expressions: constant data in the
compiled modes, each element the value the running program computes."""

import foldmod
from foldmod import LIMIT, MASK

K = 5
NEXT = K * 2 + 1
RATE = 0.1 + 0.2
SMALL = float32(0.1) * float32(3.0)
BIG = uint64(0x8000000000000000) | uint64(1)
WIDE = NEXT > 10
SEP = ';'
ALIAS = NEXT

NAMED = [K, 1 << 12, ALIAS]
SUM = [1 + 2, 3]
LIMITS = [LIMIT, LIMIT * 2, 7, MASK, foldmod.MASK, foldmod.LIMIT - 1]
INTS = [
    -7 // 2,
    -7 / 2,
    -7 % 2,
    7 % -2,
    2 ** 62,
    (-1) ** 9,
    ~K,
    -K,
    +K,
    -9223372036854775807 - 1,
    1 << 63,
    -8 >> 1,
    6 & 3,
    6 | 3,
    6 ^ 3,
    (1 + 2) * NEXT,
]
FLOATS = [
    RATE,
    1.0 / 3.0,
    -7.5 // 2.0,
    -7.5 % 2.0,
    2.0 ** 0.5,
    1e308 * 10.0,
    -RATE,
    0.0 * -1.0,
    float(K),
]
SINGLES = [
    SMALL,
    float32(1.0) / float32(3.0),
    float32(2.0) ** float32(0.5),
    -SMALL,
    float32(16777217),
]
BYTES: list[uint8] = [
    uint8(200) + uint8(55),
    uint8(3) << 7,
    ~uint8(1),
    uint8(K),
    uint8(7) - uint8(7),
]
SHORTS: list[int16] = [int16(-300) * int16(100), int16(1) << 15, int16(-1) >> 3, -int16(5)]
WORDS: list[uint32] = [
    uint32(1) << 31,
    foldmod.SHIFT,
    uint32(7) ** uint32(3),
    uint32(1) << foldmod.SHIFT,
]
LONGS: list[uint64] = [BIG, 1 << 12, BIG >> 63, BIG // uint64(10), uint64(MASK)]
FLAGS = [WIDE, K < NEXT, 0.1 + 0.2 == 0.3, 'a' <= 'b', 1 < K <= 5, uint8(200) > uint8(100)]
CHARS = [SEP, 'b']
FILLED = [K, 0] * 4

def ints(k: int, m: int) -> list[int]:
    """INTS, computed when the program runs.

    k: the value of K.
    m: 1.
    returns: the values.
    """
    n = k * 2 + m
    return [
        -7 * m // 2,
        -7 * m / 2,
        -7 * m % 2,
        7 * m % -2,
        (2 * m) ** 62,
        (-m) ** 9,
        ~k,
        -k,
        +k,
        -9223372036854775807 - m,
        m << 63,
        -8 * m >> 1,
        6 * m & 3,
        6 * m | 3,
        6 * m ^ 3,
        (m + 2) * n,
    ]

def floats(m: float) -> list[float]:
    """FLOATS, computed when the program runs.

    m: 1.0.
    returns: the values.
    """
    r = 0.1 * m + 0.2
    return [
        r,
        m / 3.0,
        -7.5 * m // 2.0,
        -7.5 * m % 2.0,
        (2.0 * m) ** 0.5,
        1e308 * m * 10.0,
        -r,
        0.0 * -m,
        5.0 * m,
    ]

def singles(m: float32) -> list[float32]:
    """SINGLES, computed when the program runs.

    m: 1.0.
    returns: the values.
    """
    s = float32(0.1) * m * float32(3.0)
    return [s, m / float32(3.0), (float32(2.0) * m) ** float32(0.5), -s, float32(16777217) * m]

def main():
    """Print each table by index; the wide ones beside computed ones."""
    print(NAMED[0], NAMED[1], ALIAS, len(NAMED), SUM[0], SUM[1])
    for i in range(len(LIMITS)):
        print(LIMITS[i])
    var same = true
    xs = ints(5, 1)
    for i in range(len(INTS)):
        print(INTS[i])
        same = same and INTS[i] == xs[i]
    print(same)
    fs = floats(1.0)
    for i in range(len(FLOATS)):
        print(FLOATS[i])
        same = same and FLOATS[i].to_bits() == fs[i].to_bits()
    print(same)
    ss = singles(1.0)
    for i in range(len(SINGLES)):
        print(SINGLES[i])
        same = same and SINGLES[i].to_bits() == ss[i].to_bits()
    print(same)
    for i in range(len(BYTES)):
        print(BYTES[i])
    for i in range(len(SHORTS)):
        print(SHORTS[i])
    for i in range(len(WORDS)):
        print(WORDS[i])
    for i in range(len(LONGS)):
        print(LONGS[i])
    for i in range(len(FLAGS)):
        print(FLAGS[i])
    print(CHARS[0], CHARS[1], FILLED[6], FILLED[7], len(FILLED), FILLED)
