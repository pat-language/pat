"""A bool converted to every number kind: 0 or 1."""


def main():
    """Convert comparisons and flags to each kind and add them up."""
    var a: uint64 = uint64(0)
    var b: uint8 = uint8(0)
    var c: int8 = int8(0)
    var d: int32 = int32(0)
    var n = 0
    var f = 0.0
    var g: float32 = float32(0)
    for i in range(1000):
        var flag = i % 3 == 0
        a += uint64(i % 7 < 3)
        b += uint8(i % 100 == 0)
        c += int8(i % 200 == 0)
        d += int32(flag)
        n += int(flag)
        f += float(i % 2 == 1)
        g += float32(flag)
    print(a, b, c, d, n, f, g)
    print(uint64(true), uint8(false), int16(true), float16(true), bfloat16(false))
