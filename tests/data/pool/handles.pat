"""A task handle is ended by `join()` or `detach()`. One the checker
cannot follow (in a list, a tuple, a field, a generic `T`, a list cleared
or a comprehension's, a spawn_local future in a list) and let go unended
panics, naming its spawn; while an error or a panic unwinds, one let go
is detached instead. The case is the program's first argument: each
prints its lines, then ends normally or panics."""

from std.args import argv
from std.future import block_on, spawn_local

def work(n: int) -> int:
    """Double a number.

    n: the number.
    returns: twice `n`.
    """
    return n * 2

def fails(n: int) -> int throws ValueError:
    """Fail when `n` is positive.

    n: the number.
    returns: `n`, when it is not positive.
    throws ValueError: when `n` is positive.
    """
    if n > 0:
        raise ValueError("boom")
    return n

class Holder:
    """A class holding a task in a field.

    t: the task.
    """
    t: Task[int]

def hold[T](x: own T) -> int:
    """Take a value of any type and let it go.

    x: the value.
    returns: 1.
    """
    return 1

def in_list():
    """A list of tasks, one never ended, let go at its scope's end."""
    var ts = [spawn work(1), spawn work(2)]
    print("first", ts[0].join())

def ended():
    """Joined, detached, joined in a list: nothing to say."""
    var a = spawn work(3)
    var b = spawn work(4)
    var ts = [spawn work(5), spawn work(6)]
    b.detach()
    for t in ts:
        print("joined", t.join())
    print("joined", a.join())

def spawns_then_raises() -> int throws ValueError:
    """A bound task and a list of tasks, left on a raise.

    returns: never.
    throws ValueError: always, from `fails`.
    """
    var t = spawn work(7)
    var ts = [spawn work(8)]
    var n = fails(1)
    t.detach()
    return n

def raised():
    """A raise unwinds the handles of the function it leaves: detached."""
    try:
        print(spawns_then_raises())
    except ValueError as e:
        print("caught", e)
    try:
        var ts = [spawn work(9)]
        print(fails(2))
        print(ts[0].join())
    except ValueError as e:
        print("caught again", e)

def panicked():
    """A panic unwinds a list of tasks never ended: the panic is the
    program's, not theirs."""
    var ts = [spawn work(10)]
    var xs = [1]
    print("reading", xs[3])

def in_tuple():
    """A tuple of tasks, the second never ended."""
    var p = (spawn work(11), spawn work(12))
    print("first", p[0].join())

def in_field():
    """A class's field."""
    var h = Holder(spawn work(13))
    print("holder made")

def overwritten():
    """A list element overwritten while its task runs on."""
    var ts = [spawn work(14)]
    ts[0] = spawn work(15)
    print("unreachable", ts[0].join())

def popped():
    """A task taken out of a list and discarded."""
    var ts: list[Task[int]] = [spawn work(16)]
    ts.pop()
    print("unreachable")

def generic():
    """A generic function's `T` is a task."""
    print("held", hold(spawn work(17)))

async def job(n: int) -> int:
    """An async job.

    n: the number.
    returns: `n`.
    """
    return n

async def locals_run() -> int:
    """spawn_local futures in a list, the second never awaited.

    returns: the first's value.
    """
    var hs = [spawn_local(job(18)), spawn_local(job(19))]
    return await hs[0]

def local():
    """A spawn_local handle in a list."""
    print("first", block_on(locals_run()))

def cleared():
    """A list of tasks cleared, the second never ended."""
    var ts = [spawn work(20), spawn work(21)]
    print("first", ts[0].join())
    ts.clear()
    print("unreachable")

def comprehension():
    """A comprehension's tasks, its list never bound (let go with the
    function's other values)."""
    [spawn work(i) for i in range(2)]
    print("after the comprehension")

def main():
    """Run the case the first argument names."""
    var which = argv()[0]
    if which == "list":
        in_list()
    elif which == "ended":
        ended()
    elif which == "raised":
        raised()
    elif which == "panicked":
        panicked()
    elif which == "tuple":
        in_tuple()
    elif which == "field":
        in_field()
    elif which == "overwritten":
        overwritten()
    elif which == "popped":
        popped()
    elif which == "generic":
        generic()
    elif which == "local":
        local()
    elif which == "cleared":
        cleared()
    elif which == "comprehension":
        comprehension()
    print("done", which)
