"""A pointer's element type comes from the place it is assigned to."""

from std.ptr import alloc, ptr_at, static_alloc

def above() -> int:
    """Assign a variable declared below.

    returns: what the memory holds.
    """
    unsafe:
        late = alloc(2)
        late[1] = 200
        return int(late[0]) + int(late[1])

var g: ptr[uint8] = null()
var late: ptr[uint8] = null()
var h: ptr[float32] = null()
var xs: list[uint8] = []
var o: Option[ptr[uint8]] = None
var table: dict[str, ptr[uint8]] = {}
ROOM: ptr[uint8] = static_alloc(4)

@c_layout
class Node:
    """A chained one.

    v: a byte.
    next: the next one.
    """
    v: uint8
    next: ptr[Node]

class Holder:
    """Pointers.

    p: one.
    ps: some.
    """
    p: ptr[uint8]
    ps: list[ptr[uint8]]

    def grow(var self):
        """Room for two."""
        unsafe:
            self.p = alloc(2)

    def outside(self):
        """Assign the module's."""
        unsafe:
            g = alloc(2)
            print("method", g[0], g[1])

def room[T](n: int) -> ptr[T]:
    """Room for some.

    n: how many.
    returns: where.
    """
    unsafe:
        return alloc(n)

def fill(p: var ptr[uint8]):
    """Room for two.

    p: where to.
    """
    unsafe:
        p = alloc(2)

def show(p: ptr[uint8]):
    """The first two.

    p: where.
    """
    unsafe:
        print("argument", p[0], p[1])

def made() -> ptr[uint8]:
    """Room for two.

    returns: where.
    """
    unsafe:
        return alloc(2)

def first():
    """Read what was just made."""
    unsafe:
        g = alloc(2)
        print("function", g[0])
        g[1] = 255
        print(g[1])

def nested():
    """In a function of a function."""
    def inner():
        """Read what was just made."""
        unsafe:
            g = alloc(2)
            print("nested", g[0], g[1])
    inner()

def address():
    """At an address."""
    unsafe:
        ROOM[2] = 9
        g = ptr_at(ROOM.addr() + 1)
        print("address", g[0], g[1])

def none_yet():
    """Null, then room."""
    g = null()
    unsafe:
        q = g.resize(2)
        q[1] = 5
        print("null", q[1])

def generic():
    """From a generic function."""
    g = room(2)
    unsafe:
        print("generic", g[0], g[1])

def several():
    """Several at once, and each kind of literal."""
    unsafe:
        g, h = alloc(2), alloc(2)
        h[1] = 1.5
        print("several", g[0], h[0], h[1])
        o = Some(alloc(2))
        table["a"] = alloc(2)
        table["a"][1] = 7
        print(table["a"][0], table["a"][1])
    xs = [200]

def own_name():
    """A local of the name has its own type."""
    var g: ptr[int] = null()
    unsafe:
        g = alloc(1)
        g[0] = 70000
        print("local", g[0])

def main():
    """Run."""
    first()
    unsafe:
        print(g[1])
        print("above", above())
    nested()
    address()
    none_yet()
    generic()
    several()
    own_name()
    xs.append(100)
    print(xs)
    unsafe:
        match o:
            case Some(p):
                p[1] = 3
                print("option", p[0], p[1])
            case None:
                print("none")
        g = alloc(2)
        print("main", g[0], g[1])
        var a = Holder(null(), [null()])
        a.outside()
        a.grow()
        a.ps[0] = alloc(2)
        a.ps.append(alloc(2))
        a.ps[1][1] = 4
        print("fields", a.p[0], a.p[1], a.ps[0][1], a.ps[1][1])
        n: ptr[Node] = alloc(1)
        n[0].next = alloc(1)
        n[0].next[0].v = 8
        print("node", n[0].next[0].v, n[0].next[0].next.is_null())
        var q: ptr[uint8] = null()
        fill(q)
        print("parameter", q[0], q[1])
        show(alloc(2))
        print("result", made()[1])
        # the uses give the type
        r = alloc(2)
        r[1] = uint8(255)
        print("uses", r[0], r[1])
        var s = null()
        s = alloc(2)
        s[1] = uint8(254)
        print(s[0], s[1])
