"""Panics in tasks: caught at a join, in a generator, one at a time, their
drops waiting while the others run."""

from std.future import sleep, block_on

class Says:
    """Says when it goes.

    name: its name.
    """
    name: str

    def drop(own self):
        """Say it, after a while."""
        block_on(sleep(0.01))
        print("drop", self.name)

def fails(n: int, long: bool) -> int:
    """Panics.

    n: a number.
    long: with a long text.
    returns: never.
    """
    var s = Says(f"of {n}")
    block_on(sleep(float(n) * 0.05))
    if long:
        panic(f"task {n} " + "x" * 3000)
    var xs = [1, 2]
    return xs[n]

def numbers(n: int) -> Iterator[int]:
    """Numbers, then a panic.

    n: how many.
    returns: them.
    """
    var s = Says("generator")
    for i in range(n):
        yield i
    panic("the generator's end")

def of_a_generator() -> int:
    """Its sum.

    returns: never.
    """
    var t = 0
    for i in numbers(3):
        t += i
        print("got", i)
    return t

def joined(n: int, long: bool):
    """The task's panic is this one's.

    n: a number.
    long: with a long text.
    """
    var s = Says("joiner")
    var t = spawn fails(n, long)
    print(t.join())

def main():
    """Run."""
    var a = spawn joined(5, false)
    var b = spawn joined(6, true)
    var g = spawn of_a_generator()
    var d = spawn fails(7, false)
    d.detach()
    a.detach()
    b.detach()
    g.detach()
    block_on(sleep(1.0))
    print("main ends")
