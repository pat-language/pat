"""Values across the C boundary, both ways."""

from std.ptr import alloc

extern "C":
    fn c_int8(a: int8, b: int8) -> int8
    fn c_int16(a: int16, b: int16) -> int16
    fn c_int32(a: int32, b: int32) -> int32
    fn c_uint8(a: uint8, b: uint8) -> uint8
    fn c_uint16(a: uint16, b: uint16) -> uint16
    fn c_uint32(a: uint32, b: uint32) -> uint32
    fn c_uint64(a: uint64, b: uint64) -> uint64
    fn c_int(a: int, b: int) -> int
    fn c_float32(a: float32, b: float32) -> float32
    fn c_float(a: float, b: float) -> float
    fn c_bool(a: bool, b: bool) -> bool
    fn c_ptr(p: ptr[uint16]) -> ptr[uint16]

export def x_int8(a: int8, b: int8) -> int8:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_int8(b, a)

export def x_int16(a: int16, b: int16) -> int16:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_int16(b, a)

export def x_int32(a: int32, b: int32) -> int32:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_int32(b, a)

export def x_uint8(a: uint8, b: uint8) -> uint8:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_uint8(b, a)

export def x_uint16(a: uint16, b: uint16) -> uint16:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_uint16(b, a)

export def x_uint32(a: uint32, b: uint32) -> uint32:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_uint32(b, a)

export def x_uint64(a: uint64, b: uint64) -> uint64:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_uint64(b, a)

export def x_int(a: int, b: int) -> int:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_int(b, a)

export def x_float32(a: float32, b: float32) -> float32:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_float32(b, a)

export def x_float(a: float, b: float) -> float:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_float(b, a)

export def x_bool(a: bool, b: bool) -> bool:
    """Through C and back.

    a: one.
    b: other.
    returns: C's.
    """
    unsafe:
        return c_bool(b, a)

export def x_ptr(p: ptr[uint16]) -> ptr[uint16]:
    """A pointer.

    p: it.
    returns: C's.
    """
    unsafe:
        var q = c_ptr(p)
        q[0] = uint16(int(p[1]) + 1)
        return q.offset(1)

export def x_same(a: uint8) -> str:
    """What the program sees.

    a: a.
    returns: text.
    """
    return f"{a} {int(a) + 1}"

def main():
    """Each value through C, and through an exported function."""
    unsafe:
        print(c_int8(int8(-128), int8(-128)), x_int8(int8(-128), int8(-128)))
        var v_int80: int8 = c_int8(int8(-128), int8(-128))
        var l_int80 = [v_int80, x_int8(int8(-128), int8(-128))]
        print(l_int80)
        print(c_int8(int8(127), int8(127)), x_int8(int8(127), int8(127)))
        var v_int81: int8 = c_int8(int8(127), int8(127))
        var l_int81 = [v_int81, x_int8(int8(127), int8(127))]
        print(l_int81)
        print(c_int16(int16(-32768), int16(-32768)), x_int16(int16(-32768), int16(-32768)))
        var v_int160: int16 = c_int16(int16(-32768), int16(-32768))
        var l_int160 = [v_int160, x_int16(int16(-32768), int16(-32768))]
        print(l_int160)
        print(
            c_int32(int32(-2147483648), int32(-2147483648)),
            x_int32(int32(-2147483648), int32(-2147483648)),
        )
        var v_int320: int32 = c_int32(int32(-2147483648), int32(-2147483648))
        var l_int320 = [v_int320, x_int32(int32(-2147483648), int32(-2147483648))]
        print(l_int320)
        print(c_uint8(uint8(255), uint8(255)), x_uint8(uint8(255), uint8(255)))
        var v_uint80: uint8 = c_uint8(uint8(255), uint8(255))
        var l_uint80 = [v_uint80, x_uint8(uint8(255), uint8(255))]
        print(l_uint80)
        print(c_uint16(uint16(65535), uint16(65535)), x_uint16(uint16(65535), uint16(65535)))
        var v_uint160: uint16 = c_uint16(uint16(65535), uint16(65535))
        var l_uint160 = [v_uint160, x_uint16(uint16(65535), uint16(65535))]
        print(l_uint160)
        print(
            c_uint32(uint32(4294967295), uint32(4294967295)),
            x_uint32(uint32(4294967295), uint32(4294967295)),
        )
        var v_uint320: uint32 = c_uint32(uint32(4294967295), uint32(4294967295))
        var l_uint320 = [v_uint320, x_uint32(uint32(4294967295), uint32(4294967295))]
        print(l_uint320)
        print(
            c_uint64(uint64(18446744073709551615), uint64(18446744073709551615)),
            x_uint64(uint64(18446744073709551615), uint64(18446744073709551615)),
        )
        var v_uint640: uint64 = c_uint64(uint64(18446744073709551615), uint64(18446744073709551615))
        var l_uint640 = [
            v_uint640,
            x_uint64(uint64(18446744073709551615), uint64(18446744073709551615)),
        ]
        print(l_uint640)
        print(c_uint64(uint64(3), uint64(3)), x_uint64(uint64(3), uint64(3)))
        var v_uint641: uint64 = c_uint64(uint64(3), uint64(3))
        var l_uint641 = [v_uint641, x_uint64(uint64(3), uint64(3))]
        print(l_uint641)
        print(c_int(-5, -5), x_int(-5, -5))
        var v_int0: int = c_int(-5, -5)
        var l_int0 = [v_int0, x_int(-5, -5)]
        print(l_int0)
        print(c_float32(float32(0.1), float32(0.1)), x_float32(float32(0.1), float32(0.1)))
        var v_float320: float32 = c_float32(float32(0.1), float32(0.1))
        var l_float320 = [v_float320, x_float32(float32(0.1), float32(0.1))]
        print(l_float320)
        print(c_float(-0.0, -0.0), x_float(-0.0, -0.0))
        var v_float0: float = c_float(-0.0, -0.0)
        var l_float0 = [v_float0, x_float(-0.0, -0.0)]
        print(l_float0)
        print(c_bool(true, true), x_bool(true, true))
        var v_bool0: bool = c_bool(true, true)
        var l_bool0 = [v_bool0, x_bool(true, true)]
        print(l_bool0)
        print(c_bool(false, false), x_bool(false, false))
        var v_bool1: bool = c_bool(false, false)
        var l_bool1 = [v_bool1, x_bool(false, false)]
        print(l_bool1)
        var p: ptr[uint16] = alloc(2)
        p[1] = uint16(9)
        print(int(x_ptr(p)[0]), int(p[0]), c_ptr(p) == p)
        p.free()
    print(x_same(uint8(255)))
