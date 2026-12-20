"""A @copy class value stored is a copy, wherever it is stored."""

@copy
class P:
    """A point with a name (a box in every mode).

    x: its x.
    s: its name.
    """
    x: int
    s: str

enum Holder:
    """A point held.

    Full: a point.
    Empty: nothing.
    """
    Full(P)
    Empty

class Bag:
    """Points kept by a method of the program.

    items: the points.
    """
    items: list[P]

    def push(var self, p: P):
        """Keep p.

        p: a point.
        """
        self.items.append(p)

def main():
    """Store q in each way, then change q: the stored values keep theirs."""
    var q = P(1, "a")
    var o = Some(q)
    q.x = 2
    print(o.unwrap().x)
    var h = Full(q)
    q.x = 3
    match h:
        case Full(p):
            print(p.x)
        case Empty:
            print(0)
    var ch: Channel[P] = Channel(2)
    ch.send(q)
    q.x = 4
    print(ch.recv().unwrap().x)
    var r: Result[P, str] = Ok(q)
    q.x = 5
    print(r.unwrap().x)
    var empty: Option[P] = None
    var u = empty.unwrap_or(q)
    q.x = 6
    print(u.x)
    var b = Bag([])
    b.push(q)
    q.x = 7
    print(b.items[0].x)
    var xs: list[P] = []
    xs.append(q)
    xs.insert(0, q)
    q.x = 8
    print(xs[0].x, xs[1].x)
