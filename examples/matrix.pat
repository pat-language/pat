"""Matrix operations: fallible operators with throws.

`+`/`*` declare `throws ValueError` — the impl's throws set is checked
at each operator call site (generic `T: Add` code sees the trait's
throws, which the prelude's Add does not declare).
"""

@copy
@clone
class Matrix:
    """A 2D matrix.

    rows: the number of rows.
    cols: the number of columns.
    data: the cells, row-major (rows * cols values).
    """
    rows: int
    cols: int
    data: list[float]

    @trait(Display)
    def fmt(self) -> str:
        """The matrix as a grid, one row per line.

        returns: the rows, cells separated by spaces.
        """
        var out = ""
        for i in range(self.rows):
            if i > 0:
                out += "\n"
            for j in range(self.cols):
                if j > 0:
                    out += " "
                out += str(self.data[i * self.cols + j])
        return out

    @trait(Eq)
    operator ==(self: Matrix, other: Matrix) -> bool:
        """Matrices are equal when they have the same dimensions and data.

        other: the matrix to compare with.
        returns: true when the shapes and every cell are equal.
        """
        return self.rows == other.rows and self.cols == other.cols and self.data == other.data

    @trait(Add)
    operator +(self: Matrix, other: Matrix) -> Matrix throws ValueError:
        """Add two matrices component-wise.

        other: the matrix to add; same shape as self.
        returns: the cell-wise sum.
        throws ValueError: the shapes differ.
        """
        if self.rows != other.rows or self.cols != other.cols:
            raise ValueError("Matrices must have the same dimensions to add.")
        var result_data: list[float] = []
        for i in range(self.rows * self.cols):
            result_data.append(self.data[i] + other.data[i])
        return Matrix(self.rows, self.cols, result_data)

    @trait(Mul)
    operator *(self: Matrix, other: Matrix) -> Matrix throws ValueError:
        """Multiply two matrices.

        other: the right factor; its row count must equal self's column count.
        returns: the matrix product.
        throws ValueError: the shapes are incompatible.
        """
        if self.cols != other.rows:
            raise ValueError("Matrices must have compatible dimensions to multiply.")
        var result_data: list[float] = []
        for n in range(self.rows * other.cols):
            result_data.append(0.0)
        for i in range(self.rows):
            for j in range(other.cols):
                for k in range(self.cols):
                    result_data[i * other.cols + j] += self.data[i * self.cols + k] * other.data[k * other.cols + j]
        return Matrix(self.rows, other.cols, result_data)

def main() throws ValueError:
    """Demonstrate matrix operations.

    throws ValueError: never: every shape error is caught.
    """
    m1 = Matrix(2, 2, [1.0, 2.0, 3.0, 4.0])
    m2 = Matrix(2, 2, [5.0, 6.0, 7.0, 8.0])
    sum_matrix = m1 + m2
    product_matrix = m1 * m2
    print("Sum of matrices:")
    print(sum_matrix)
    print("Product of matrices:")
    print(product_matrix)
    print("Equal:", m1 == m2)
    try:
        var bad = Matrix(2, 3, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
        var x = m1 + bad
        print(x)
    except ValueError as e:
        print("caught:", e.message())
