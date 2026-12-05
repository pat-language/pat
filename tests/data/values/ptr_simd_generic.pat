"""A ptr[simd[T, N]] over a type parameter T: a function with value
parameters is instanced at T's type where its body needs it."""

def through_ptr[T: Copy, N: int](a: simd[T, N]) -> simd[T, N]:
    """Store a simd at a pointer of its type and read it back.

    a: the simd.
    returns: a doubled, read back.
    """
    unsafe:
        var p: ptr[simd[T, N]] = alloc(2)
        p[0] = a
        p[1] = p[0] + a
        var r: simd[T, N] = p[1]
        p.free()
        return r

def twice_through[T: Copy, N: int](a: simd[T, N]) -> simd[T, N]:
    """Call through_ptr twice, generic over T itself.

    a: the simd.
    returns: through_ptr of through_ptr of a.
    """
    return through_ptr(through_ptr(a))

def fill[T: Copy, N: int](x: T) -> simd[T, N]:
    """A simd of x in every lane, through a pointer.

    x: the lane value.
    returns: the simd.
    """
    unsafe:
        var p: ptr[simd[T, N]] = alloc(1)
        p[0] = simd(x)
        var r: simd[T, N] = p[0]
        p.free()
        return r

def sum4[T: Copy](a: simd[T, 4]) -> simd[T, 4]:
    """A generic function without value parameters, a ptr[simd[T, 4]].

    a: the simd.
    returns: a + a.
    """
    unsafe:
        var p: ptr[simd[T, 4]] = alloc(1)
        p[0] = a
        var r = p[0] + p[0]
        p.free()
        return r

def main():
    """Each case."""
    var a: simd[float, 4] = simd([1.0, 2.0, 3.0, 4.0])
    print(through_ptr(a))
    var i: simd[int32, 8] = simd(
        [int32(1), int32(2), int32(3), int32(4), int32(5), int32(6), int32(7), int32(8)],
    )
    print(through_ptr(i))
    var u: simd[uint8, 16] = simd(uint8(7))
    print(through_ptr(u))
    var f: simd[float32, 2] = simd([float32(0.5), float32(-1.5)])
    print(through_ptr[2](f))
    print(twice_through(i))
    print(twice_through(a))
    var g: simd[int, 4] = fill[4](3)
    print(g)
    print(sum4(a))
