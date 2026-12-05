"""A local's annotation names the value parameters of its function as
the signature does: `var b: simd[T, N]` in
`def f[T: Copy, N: int](a: simd[T, N])` is the parameter's type, and so
are `ptr[simd[float, N]]`, a class taking the values and an ndarray of
rank N."""

class Grid[R: int, C: int]:
    """A grid of R rows and C columns.

    cells: the cells, row by row.
    """
    cells: list[float]

def twice[T: Copy, N: int](a: simd[T, N]) -> simd[T, N]:
    """Add a simd to itself through locals of its type.

    a: the simd.
    returns: a + a.
    """
    var b: simd[T, N] = a + a
    var c: simd[T, N] = b
    c = c - a
    return c + a

def through_ptr[N: int](a: simd[float, N]) -> simd[float, N]:
    """Store a simd at a pointer of its type and read it back.

    a: the simd.
    returns: a doubled, read back.
    """
    unsafe:
        var p: ptr[simd[float, N]] = alloc(1)
        p[0] = a
        var r: simd[float, N] = p[0] + p[0]
        p.free()
        return r

def shape[R: int, C: int](g: Grid[R, C]) -> (int, int):
    """Grids of the parameter's values, and of them swapped.

    g: the grid.
    returns: R and C as one number, and the cells of the swapped grid.
    """
    var h: Grid[R, C] = g
    var t: Grid[C, R] = Grid(h.cells.clone())
    return (R * 10 + C, len(t.cells))

def rank[N: int](a: ndarray[float, N]) -> int:
    """An ndarray of the parameter's rank.

    a: the array.
    returns: its rank.
    """
    var b: ndarray[float, N] = a
    return N + len(b.shape()) - len(b.shape())

def main():
    """Each case."""
    var a: simd[float, 4] = simd([1.0, 2.0, 3.0, 4.0])
    print(twice(a))
    print(through_ptr(a))
    var i: simd[int32, 8] = simd(
        [int32(1), int32(2), int32(3), int32(4), int32(5), int32(6), int32(7), int32(8)],
    )
    print(twice(i))
    var g: Grid[2, 3] = Grid([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
    print(shape(g))
    var m: ndarray[float, 2] = ndarray([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]])
    print(rank(m))
