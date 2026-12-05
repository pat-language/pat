"""Comparison chains on the fixed-width types: int8 to uint64 at the
ends of their ranges, float16, bfloat16 and float32. Each mode prints
what the interpreter prints."""

def int8_chains():
    """Chains on int8."""
    var xs: list[int8] = [int8(-128), int8(0), int8(127), int8(-1), int8(1)]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("int8", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("int8", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("int8", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("int8", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("int8", "out", v)

def int16_chains():
    """Chains on int16."""
    var xs: list[int16] = [int16(-32768), int16(0), int16(32767), int16(-1), int16(1)]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("int16", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("int16", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("int16", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("int16", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("int16", "out", v)

def int32_chains():
    """Chains on int32."""
    var xs: list[int32] = [int32(-2147483648), int32(0), int32(2147483647), int32(-1), int32(1)]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("int32", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("int32", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("int32", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("int32", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("int32", "out", v)

def uint8_chains():
    """Chains on uint8."""
    var xs: list[uint8] = [uint8(0), uint8(100), uint8(255), uint8(1), uint8(200)]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("uint8", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("uint8", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("uint8", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("uint8", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("uint8", "out", v)

def uint16_chains():
    """Chains on uint16."""
    var xs: list[uint16] = [uint16(0), uint16(1000), uint16(65535), uint16(1), uint16(60000)]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("uint16", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("uint16", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("uint16", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("uint16", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("uint16", "out", v)

def uint32_chains():
    """Chains on uint32."""
    var xs: list[uint32] = [
        uint32(0),
        uint32(1000),
        uint32(4294967295),
        uint32(1),
        uint32(4000000000),
    ]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("uint32", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("uint32", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("uint32", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("uint32", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("uint32", "out", v)

def uint64_chains():
    """Chains on uint64."""
    var xs: list[uint64] = [
        uint64(0),
        uint64(1000),
        uint64(18446744073709551615),
        uint64(1),
        uint64(9223372036854775808),
    ]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("uint64", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("uint64", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("uint64", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("uint64", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("uint64", "out", v)

def float16_chains():
    """Chains on float16."""
    var xs: list[float16] = [
        float16(-1.5),
        float16(0.5),
        float16(100.0),
        float16(2.0),
        float16(65504.0),
    ]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("float16", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("float16", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("float16", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("float16", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("float16", "out", v)

def bfloat16_chains():
    """Chains on bfloat16."""
    var xs: list[bfloat16] = [
        bfloat16(-1.5),
        bfloat16(0.5),
        bfloat16(100.0),
        bfloat16(2.0),
        bfloat16(1000.0),
    ]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("bfloat16", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("bfloat16", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("bfloat16", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("bfloat16", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("bfloat16", "out", v)

def float32_chains():
    """Chains on float32."""
    var xs: list[float32] = [
        float32(-1.5),
        float32(0.5),
        float32(100.0),
        float32(2.5),
        float32(3.4028235e38),
    ]
    var a = xs[0]
    var b = xs[1]
    var c = xs[2]
    var d = xs[3]
    var e = xs[4]
    print("float32", a < b < c, c > b > a, a <= b <= c, c >= b >= a, a == a == a, a != b != a)
    print("float32", b < a < c, a < c < b, a < b < a, a <= a < b == b, a == a != b)
    print("float32", a < b < c < e, a < b <= c <= c != a, a < b < c < b, a < b < d < c, d < e)
    for v in xs:
        if a <= v <= c:
            print("float32", "in", v, a < v < c, v == v == v, v != v != v)
        else:
            print("float32", "out", v)

def main():
    """Run each type's chains."""
    int8_chains()
    int16_chains()
    int32_chains()
    uint8_chains()
    uint16_chains()
    uint32_chains()
    uint64_chains()
    float16_chains()
    bfloat16_chains()
    float32_chains()
