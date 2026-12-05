"""Every augmented assignment through a `ptr` parameter: `p[i] op= v`
stores through the pointer as `p[i] = v` does and leaves the binding
`p` as it is, so an immutable parameter takes it, on ints,
floats and a `ptr[simd]`."""

def bump(p: ptr[int], f: ptr[float], v: ptr[simd[int32, 4]], i: int):
    """Every op= through pointer parameters.

    p: ints.
    f: floats.
    v: vectors.
    i: where.
    """
    unsafe:
        p[i] += 1
        p[i] -= 3
        p[i] *= 5
        p[i] //= 2
        p[i] %= 7
        p[i + 1] = 6
        p[i + 1] <<= 2
        p[i + 1] |= 1
        p[i + 1] &= 13
        p[i + 1] ^= 3
        p[i + 1] >>= 1
        p[i + 1] **= 2
        f[i] += 0.5
        f[i] /= 4.0
        f[i] -= 1
        v[i] += v[i]
        v[i] *= 3
        v[i] -= v[0]

def main():
    """Run."""
    unsafe:
        var p: ptr[int] = alloc(3)
        var f: ptr[float] = alloc(2)
        var v: ptr[simd[int32, 4]] = alloc(2)
        p[1] = 41
        f[1] = 2.0
        v[0] = simd([int32(1), int32(1), int32(1), int32(1)])
        v[1] = simd([int32(1), int32(2), int32(3), int32(4)])
        bump(p, f, v, 1)
        print(p[1], p[2], f[1], v[1])
        p.free()
        f.free()
        v.free()
