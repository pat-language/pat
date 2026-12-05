"""simd.pat — fixed-width vectors.

`simd[T, N]` holds N lanes of a number type T: arithmetic works lane by
lane (a scalar goes in every lane), integer lanes wrap as vector
hardware does, and `sum`, `min`, `max` reduce the lanes. `maximum`,
`minimum`, `saturating_add`, `saturating_sub` and `shift_lanes` work lane
by lane, as do the shifts (by a scalar or by lanes) and integer division
(truncated). The lane count comes from the expected type.
"""

def dot(a: simd[float32, 4], b: simd[float32, 4]) -> float32:
    """A dot product.

    a: one vector
    b: another
    returns: the sum of the lane products
    """
    return (a * b).sum()

def norm1[N: int](v: simd[int32, N]) -> int32:
    """The sum of absolute values.

    v: the lanes
    returns: their absolute sum
    """
    var total: int32 = 0
    for x in v:
        total += x if x >= 0 else -x
    return total

def main():
    """Run."""
    var a: simd[float32, 4] = simd([1.0, 2.0, 3.0, 4.0])
    var b: simd[float32, 4] = simd(0.5)
    var acc: float32 = 0.0
    for i in range(1000):
        acc += dot(a, b * float32(i % 4))
    print(acc, dot(a, a), a * 2.0 - b, -a)
    var bytes: simd[uint8, 8] = simd(250)
    print(bytes + 10, (bytes & 15).sum(), len(bytes))
    var deltas: simd[int32, 4] = simd([3, -7, 2, -1])
    print(norm1(deltas), deltas.min(), deltas.max(), deltas[1], deltas == deltas)
    # lane by lane: the larger, a sum held at the type's bounds, a shift
    var scores: simd[uint8, 8] = simd([200, 3, 90, 0, 255, 17, 64, 1])
    var costs: simd[uint8, 8] = simd([5, 9, 90, 1, 250, 0, 70, 2])
    print(scores.maximum(costs), scores.minimum(costs), deltas.maximum(simd(0)))
    print(scores.saturating_sub(costs), scores.saturating_add(costs), scores.shift_lanes(1))
    var best = scores.maximum(costs) if scores.sum() > costs.sum() else costs
    print(best, best == scores.maximum(costs), best != costs)
    # shifts by a scalar and by lanes (a rotation of each word), the
    # counts from 0 to the width less one; integer division truncates
    var w: simd[uint32, 4] = simd([0x12345678, 1, 0x80000000, 0xffffffff])
    var k: simd[uint32, 4] = simd([0, 1, 16, 31])
    print(w << 7, w >> 7, w << k, w >> k, (w << 16) | (w >> 16))
    var d: simd[int32, 4] = simd([3, -3, 1, -1])
    print(deltas / 2, deltas / d, deltas >> 1, deltas << 29, w / 3)
    w <<= 1
    w ^= k
    print(w)
