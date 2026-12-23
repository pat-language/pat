"""Pointers held by containers: a container keeps the address and leaves
the memory it points to alone."""

class Holder:
    """A pointer in a class.

    q: the pointer.
    """
    q: ptr[int]

def block(at: int) -> ptr[int]:
    """Four ints.

    at: the first one's value.
    returns: their memory.
    """
    unsafe:
        var p: ptr[int] = alloc(4)
        for i in range(4):
            p[i] = at + i
        return p

def show(what: str, p: ptr[int]):
    """Print what a block holds.

    what: the case.
    p: the block.
    """
    unsafe:
        print(what, p[0], p[1], p[2], p[3])

def lists(p: ptr[int], q: ptr[int]):
    """Lists of pointers.

    p: a block.
    q: another.
    """
    unsafe:
        var ps = [p, q]
        ps.append(p)
        ps.insert(0, q)
        var copy = ps.clone()
        var both = ps.clone()
        both.extend(copy.clone())
        ps[1] = q
        print(len(ps), len(both), ps[0][1], both[1][2], q in ps)
        print(ps.pop().unwrap()[0], [x[3] for x in copy], [x for x in copy if x[0] > 10][0][1])
        for x in ps[1:]:
            print(x[0])
        var nested = [[p], [q, p]]
        print(nested[1][0][2])
        var many: list[ptr[int]] = []
        for i in range(100):
            many.append(p.offset(i % 4))
        var total = 0
        for m in many:
            total += m[0]
        print(total)

def keyed(p: ptr[int], q: ptr[int]):
    """Dicts, sets, tuples, options and classes of pointers.

    p: a block.
    q: another.
    """
    unsafe:
        var d = {1: p, 2: q}
        d[3] = p
        d[1] = q
        print(d[1][0], d[3][1], [v[2] for v in d.values()])
        for k, v in d.items():
            print(k, v[0])
        var t = [(p, 1), (q, 2)]
        print(t[0][0][2], t[1][0][3], t[1][1])
        var o = [Some(p), None]
        match o[0]:
            case Some(x):
                print(x[1])
            case None:
                print("none")
        var h = [Holder(p), Holder(q)]
        h[0].q = q
        print(h[0].q[0], h[1].q[1])
        var f = lambda i: [p, q][i][0]
        print(f(0), f(1))

def freed(n: int) -> int:
    """Blocks freed while a list still holds their addresses.

    n: how many.
    returns: the sum of their first values.
    """
    var total = 0
    unsafe:
        var ps: list[ptr[int]] = []
        for i in range(n):
            ps.append(block(i))
        for x in ps:
            total += x[0]
            x.free()
    return total

def main():
    """Run the cases."""
    var p = block(100)
    var q = block(7)
    lists(p, q)
    show("p", p)
    show("q", q)
    keyed(p, q)
    show("p", p)
    show("q", q)
    var total = 0
    for i in range(200):
        total += freed(50)
        var texts = [f"{i}-{k}" for k in range(20)]
        total += len(texts[3])
    print(total)
    unsafe:
        p.free()
        q.free()
