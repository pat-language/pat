"""List elements whose only use is a field access or an index: the
compiled modes read them without a retain where nothing can run between
the read and the use, and hold them where something can (a call among
the arguments, a store whose old value runs code, an element that says
when it goes). Each prints what the interpreter prints; the last read
is out of range and panics."""

from std.sync import Arc, Mutex

class P:
    """A particle.

    x: position.
    vx: speed.
    name: a label.
    hits: some counts.
    """
    x: float
    vx: float
    name: str
    hits: list[int]

class Node:
    """An element of the pool.

    tag: its label (replacing it runs code).
    n: a count.
    """
    tag: Tag
    n: int

var pool: list[Node] = []
var glob: list[P] = []

class Tag:
    """A label that says when it goes.

    name: the label.
    """
    name: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.name}")

class Res:
    """An element that says when it goes.

    n: a count.
    """
    n: int

    def drop(own self):
        """Say it goes."""
        print(f"res {self.n} goes")

@copy
class V:
    """A small value class (held by value).

    x: one coordinate.
    y: the other.
    """
    x: float
    y: float

class Row:
    """A row of particles.

    cells: the particles.
    """
    cells: list[P]

class Grid:
    """Rows of particles.

    rows: the rows.
    """
    rows: list[Row]

    def total(self) -> float:
        """The sum of the positions (`self.rows[i].cells[j].x`).

        returns: the sum.
        """
        var s = 0.0
        for i in range(len(self.rows)):
            for j in range(len(self.rows[i].cells)):
                s += self.rows[i].cells[j].x
        return s

    def shift(var self, d: float):
        """Move every particle (`self.rows[i].cells[j].x += d`).

        d: the step.
        """
        for i in range(len(self.rows)):
            for j in range(len(self.rows[i].cells)):
                self.rows[i].cells[j].x += d

def particle(k: int) -> P:
    """A particle numbered k.

    k: its number.
    returns: the particle.
    """
    return P(float(k), 0.5 - float(k) / 4.0, f"p{k}", [k, k + 1, k + 2])

def step(ps: var list[P], dt: float):
    """Move every particle, bouncing in [0, 4] (reads, writes and
    augmented writes of the element's fields).

    ps: the particles.
    dt: the time step.
    """
    for i in range(len(ps)):
        ps[i].x += ps[i].vx * dt
        if ps[i].x < 0.0 or ps[i].x > 4.0:
            ps[i].vx = -ps[i].vx

def replace_first(xs: var list[P]) -> int:
    """Put a new particle in front (the old one goes).

    xs: the particles.
    returns: 0.
    """
    xs[0] = particle(100)
    return 0

def pop_name(xs: var list[P]) -> str:
    """Remove the last particle.

    xs: the particles.
    returns: its name.
    """
    match xs.pop():
        case Some(p):
            return p.name
        case None:
            return "none"

def fields():
    """Field reads and writes of a list's elements."""
    var ps: list[P] = []
    for k in range(5):
        ps.append(particle(k))
    for t in range(40):
        step(ps, 0.25)
    print([p.x for p in ps], [p.vx for p in ps])
    # from the end
    ps[-1].x += 10.0
    ps[-2].vx = ps[-1].x * 2.0
    print(ps[-1].x, ps[-2].vx, ps[-5].name)
    # a string field: read, then written from its own value
    ps[1].name = ps[1].name + "!"
    print(ps[1].name, f"{ps[2].name}/{ps[3].x}")
    # a list in a field: read, stored, measured
    ps[2].hits[1] = ps[2].hits[0] * 10
    ps[2].hits[-1] += 7
    print(ps[2].hits, ps[2].hits[2], len(ps[2].hits), ps[2].hits[-3])
    # the value runs code that replaces the element: it runs first, the
    # store goes to the new element
    ps[0].x = float(replace_first(ps)) + 1.5
    print(ps[0].name, ps[0].x)
    # ... or that removes the last one: the store goes to the element
    # the index names after it
    ps[3].name = pop_name(ps)
    print(len(ps), ps[3].name)
    # the index runs code that replaces the element read before it: the
    # store goes to the old element's list
    ps[0].hits[replace_first(ps)] = 99
    print(ps[0].name, ps[0].hits)

def nested():
    """Lists of lists: element reads, stores and lengths through the
    inner list."""
    n = 6
    var a: list[list[float]] = []
    var b: list[list[float]] = []
    for i in range(n):
        var ra: list[float] = []
        var rb: list[float] = []
        for j in range(n):
            ra.append(float(i * j % 7) / 7.0)
            rb.append(float((i + j) % 5) / 5.0)
        a.append(ra)
        b.append(rb)
    var tr = 0.0
    for i in range(n):
        for j in range(n):
            var s = 0.0
            for k in range(len(a[i])):
                s += a[i][k] * b[k][j]
            tr += s
    a[-1][-1] = 9.0
    a[2][3] += a[-1][-1]
    var c: list[list[int]] = [[0 for j in range(4)] for i in range(3)]
    for i in range(3):
        for j in range(4):
            c[i][j] = i * 10 + j
    c[2][1] = c[2][1] + 1
    print(tr, a[5][5], a[2][3], c, len(c[1]), c[-1][-2])

def grids():
    """Lists in fields of list elements (`self.rows[i].cells[j]`)."""
    var rows: list[Row] = []
    for i in range(3):
        var cells: list[P] = []
        for j in range(i + 1):
            cells.append(particle(i * 3 + j))
        rows.append(Row(cells))
    var g = Grid(rows)
    g.shift(0.5)
    print(g.total(), g.rows[2].cells[1].x, g.rows[-1].cells[-1].hits[-1])

def globals_and_drops():
    """A module-level list; a stored field whose old value runs code."""
    for k in range(3):
        glob.append(particle(k))
    glob[1].x += 2.0
    glob[2].vx = glob[1].x
    print(glob[1].x, glob[2].vx, glob[0].hits[2])
    pool.append(Node(Tag("a"), 1))
    pool[0].n += 41
    print(pool[0].n, pool[0].tag.name)
    pool[0].tag = Tag("b")
    print(len(pool), pool[-1].tag.name)

def holds():
    """Elements held to the end of their block: one that says when it
    goes, a value class."""
    var rs: list[Res] = [Res(1), Res(2)]
    for k in range(2):
        rs[0].n += 10
        var gone = rs.pop()
        print(f"after pop {k}")
    print(len(rs))
    var vs: list[V] = [V(1.0, 2.0), V(3.0, 4.0)]
    vs[1].x += vs[0].y
    vs[0].y = vs[1].x
    print(vs[0].y, vs[1].x)

def shared():
    """Elements behind an Arc and a lock guard."""
    var ps: list[P] = [particle(1), particle(2)]
    var a = Arc(ps)
    print(a[1].x, a[0].name, a[1].hits[2])
    var m = Mutex([particle(3), particle(4)])
    var g = m.lock()
    g[1].x += 1.25
    print(g[1].x, g[0].hits[0])

def main():
    """Run each, then read past the end from the end."""
    fields()
    nested()
    grids()
    globals_and_drops()
    holds()
    shared()
    var ps: list[P] = [particle(7)]
    ps[-2].x += 1.0
    print("not reached")
