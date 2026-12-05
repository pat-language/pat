"""values.pat — compile-time value parameters.

A type parameter bounded by a scalar type (`[K: int]`) is a value fixed
at compile time: each value gets its own instance, where `K` is a
constant (the backends fold it). A function's values are given at the
call (`count[3](seq)`) or inferred from its arguments' types
(`mul(a, b)`); a class's are part of its type (`Matrix[2, 3]`), pinned
by an annotation or the expected type.
"""

def count[K: int](seq: str) -> int:
    """The number of distinct K-mers of a sequence.

    seq: the nucleotides
    returns: how many distinct K-mers it has
    """
    assert K > 0 and K <= 32
    var seen: set[str] = set()
    for i in range(len(seq) - K + 1):
        seen.add(seq[i:i + K])
    return len(seen)

class Matrix[R: int, C: int]:
    """A matrix of R rows and C columns.

    cells: the cells, row by row
    """
    cells: list[float]

    def at(self, i: int, j: int) -> float:
        """A cell.

        i: the row
        j: the column
        returns: the cell
        """
        return self.cells[i * C + j]

    def transpose(self) -> Matrix[C, R]:
        """The transpose.

        returns: the C x R matrix of the same cells
        """
        var cells: list[float] = []
        for j in range(C):
            for i in range(R):
                cells.append(self.at(i, j))
        return Matrix(cells)

    def shape(self) -> (int, int):
        """The dimensions.

        returns: (R, C)
        """
        return (R, C)

def identity[N: int]() -> Matrix[N, N]:
    """The N x N identity.

    returns: ones on the diagonal
    """
    var cells: list[float] = []
    for i in range(N):
        for j in range(N):
            cells.append(1.0 if i == j else 0.0)
    return Matrix(cells)

def mul[R: int, K: int, C: int](a: Matrix[R, K], b: Matrix[K, C]) -> Matrix[R, C]:
    """The product (the inner dimensions agree by type).

    a: an R x K matrix
    b: a K x C matrix
    returns: the R x C product
    """
    var cells: list[float] = []
    for i in range(R):
        for j in range(C):
            var s = 0.0
            for k in range(K):
                s += a.at(i, k) * b.at(k, j)
            cells.append(s)
    return Matrix(cells)

def main():
    """Run."""
    seq = "ACGTACGTTACG"
    print(count[1](seq), count[2](seq), count[3](seq))
    var a: Matrix[2, 3] = Matrix([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
    t = a.transpose()
    p = mul(a, t)
    print(t.shape(), p.shape(), p.cells)
    print(mul(identity[2](), a).cells == a.cells, a)
