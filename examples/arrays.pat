"""arrays.pat — native arrays: ndarray[T, N].

An ndarray holds numbers of one type (int, float, a fixed width) in a
contiguous block, with its shape; N, the rank, is part of the type.
Arithmetic goes element by element (a scalar in every element), by the
element type's rules; reductions, matmul (BLAS where the system has
one) and NumPy's .npy files. A slice is a view: it borrows the array.
"""

from std.fs import remove
from std.array import matmul, inv

def normalize(x: ndarray[float, 2]) -> ndarray[float, 2]:
    """Center an array on its mean.

    x: the values
    returns: x minus its mean
    """
    return x - x.mean()

def main() throws IoError:
    """Run.

    throws IoError: the .npy file could not be written or read.
    """
    var a: ndarray[float, 2] = ndarray([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]])
    print(a, a.shape(), a.size(), len(a), a[1, 2], a[-1, 0])
    b = a * 2.0 + 1.0
    print(b, b - a, -a, b / 2.0)
    print(a.sum(), a.min(), a.max(), a.mean(), a.argmax(), normalize(a))
    # views share the array's elements and borrow it: a row, a column, a
    # block, another shape, a broadcast (read-only)
    row = a[1]
    col = a[:, 2]
    print(row, col, a[0:2, 1:], a.reshape(6), row.broadcast_to((2, 3)), col.sum())
    var counts: ndarray[int32, 1] = ndarray(4, 0)
    for base in "ACGTTGCAAA":
        i = match base:
            case 'A': 0
            case 'C': 1
            case 'G': 2
            case _: 3
        counts[i] += 1
    print(counts, counts.argmax(), counts * counts, counts % 2)
    ident = ndarray([[1.0, 0.0], [0.0, 1.0], [1.0, 1.0]])
    print(matmul(a, ident), matmul(ndarray([[2.0, 0.0], [0.0, 0.5]]), ndarray([[4.0], [8.0]])))
    # matrix power and inverse: `a ** n`, `a ** -1`, `inv(a)`
    var m: ndarray[float, 2] = ndarray([[2.0, 1.0], [1.0, 3.0]])
    print(m ** 2, m ** -1, inv(m), matmul(m, m ** 2))
    # the symmetric eigendecomposition: values ascending, vectors as
    # columns (LAPACK or the fallback: compared rounded, and as A v = l v)
    var sym: ndarray[float, 2] = ndarray([[4.0, 1.0, 2.0], [1.0, 3.0, 0.5], [2.0, 0.5, 5.0]])
    var eg = eigh(sym)
    var worst = 0.0
    for k in range(3):
        for i in range(3):
            var av = 0.0
            for j in range(3):
                av += sym[i, j] * eg[1][j, k]
            if fabs(av - eg[0][k] * eg[1][i, k]) > worst:
                worst = fabs(av - eg[0][k] * eg[1][i, k])
    print(
        [
            floor(eg[0][0] * 1e9 + 0.5) / 1e9,
            floor(eg[0][1] * 1e9 + 0.5) / 1e9,
            floor(eg[0][2] * 1e9 + 0.5) / 1e9,
        ],
        worst < 1e-12,
    )
    var small: ndarray[float32, 1] = ndarray([0.25, 0.5, 0.75])
    print(
        small,
        small.sum(),
        ndarray(range(5)),
        ndarray((2, 2), 1.5) == ndarray([[1.5, 1.5], [1.5, 1.5]]),
    )
    # a transpose is a view (no copy); matmul reads views in place
    var r: ndarray[float, 2] = ndarray([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]])
    var rt = r.transpose()
    print(rt.shape(), rt[2, 0], matmul(r, rt), matmul(rt, r[0:2, 0:2]), matmul(r[:, 1:3], rt[1:3]))
    # into_shape: an array's elements taken under another shape, no copy
    var flat = matmul(r, rt).into_shape((4,))
    flat[3] = 0.0
    print(flat)
    # std.math of an array: element by element
    var roots: ndarray[float32, 1] = ndarray([0.25, 4.0, 9.0])
    print(sqrt(roots), floor(r * 0.5), exp(r[0:1, 0:2]))
    # a one-axis slice written
    var line: ndarray[float, 1] = ndarray(6, 0.0)
    line[1:4] = flat[0:3]
    line[4:] = flat[2:]
    print(line)
    save_npy("arrays_example.npy", a)?
    var back: ndarray[float, 2] = load_npy("arrays_example.npy")?
    print(back == a, back.to_list())
    var wrong: Result[ndarray[int, 1], IoError] = load_npy("arrays_example.npy")
    print(wrong.is_err())
    remove("arrays_example.npy")?
