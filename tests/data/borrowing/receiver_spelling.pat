"""The annotated receiver, `self: var A` and `self: own A`: the methods
`var self` and `own self` declare."""

class A:
    """A counter.

    n: the count.
    """
    n: int

    def bump(self: var A):
        """One more."""
        self.n += 1

    def twice(self: var A):
        """Two more, by `bump`."""
        self.bump()
        self.bump()

    def reset(self: var A):
        """A new value in the receiver's place."""
        self = A(0)

    def show(self: A) -> int:
        """The count.

        returns: it.
        """
        return self.n

    def finish(self: own A) -> int:
        """The count, the counter consumed.

        returns: it.
        """
        self.bump()
        return self.n

    def drop(own self):
        """Say so."""
        print(f"drop {self.n}")

class Box[T]:
    """A generic holder.

    xs: the values.
    a: a counter.
    """
    xs: list[T]
    a: A

    def put(self: var Box[T], x: own T):
        """Add a value.

        x: the value.
        """
        self.xs.append(x)
        self.a.bump()

def poke(a: var A):
    """Bump a borrowed counter.

    a: the counter.
    """
    a.bump()

def take(a: own A):
    """Bump a counter of its own.

    a: the counter.
    """
    a.bump()
    print("take", a.n)

def main():
    """The calls a changeable place allows."""
    var x = A(1)
    x.bump()
    x.twice()
    poke(x)
    print(x.show())
    x.reset()
    print(x.show())
    var b = Box([1], A(3))
    b.put(4)
    b.a.bump()
    print(b.a.n, b.xs)
    var l = [A(10), A(20)]
    l[0].bump()
    for var a in l:
        a.bump()
    print(l[0].n, l[1].n)
    take(A(30))
    print("finish", x.finish())
    print("end")
