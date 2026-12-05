"""A field write through a `ptr` parameter: `q[i].field = v` and
`q[i].field op= v` store through the pointer as `p[i] = v` does, so an
immutable parameter takes them."""

class Cell:
    """A cell.

    n: a count.
    w: a weight.
    tags: its tags.
    """
    n: int
    w: float
    tags: list[int]

def touch(q: ptr[Cell], i: int):
    """Write the fields of q[i] and q[i + 1].

    q: the cells.
    i: where.
    """
    unsafe:
        q[i].n = 40
        q[i].n += 2
        q[i].n *= 3
        q[i].w = 1.5
        q[i].w /= 4.0
        q[i].tags[0] = 9
        q[i].tags[0] -= 1
        q[i + 1].n -= 7
        q[i + 1].tags.append(5)

def main():
    """Run."""
    unsafe:
        var q: ptr[Cell] = alloc(2)
        q[0] = Cell(0, 0.0, [1, 2])
        q[1] = Cell(10, 2.0, [])
        touch(q, 0)
        print(q[0].n, q[0].w, q[0].tags, q[1].n, q[1].tags)
        q.free()
