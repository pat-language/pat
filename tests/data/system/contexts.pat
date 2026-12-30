"""Generators, tasks and futures: stacks of their own, the panics that
cross them, recursion on each stack (its depth the argument: the
interpreter's levels are larger than compiled ones)."""

from std.array import load_npy, map_npy, matmul, save_npy
from std.future import block_on, gather, sleep, yield_now
from std.sync import Channel
from std.task import par_map, set_threads

def down(n: int) -> int:
    """n levels down and back.

    n: the levels.
    returns: n.
    """
    if n == 0:
        return 0
    return 1 + down(n - 1)

def deep(tenths: int) -> int:
    """A recursion of the argument's depth.

    tenths: how much of it.
    returns: tenths.
    """
    var n = tenths * int(argv()[0]) // 10
    return tenths if down(n) == n else -1

def depths(n: int) -> Iterator[int]:
    """A deep recursion between two values.

    n: the values.
    returns: them.
    """
    for i in range(n):
        yield deep(5) + i

def nested(n: int) -> Iterator[int]:
    """A generator over a generator over ...

    n: the levels.
    returns: 0, then the values below, one more each.
    """
    yield 0
    if n > 0:
        for x in nested(n - 1):
            yield x + 1

def mixed(x: float, n: int) -> Iterator[float]:
    """Floats kept across the switches.

    x: the first.
    n: the values.
    returns: them.
    """
    var a = x
    var b = x * 2.0
    var c = x * 3.0
    for i in range(n):
        yield a + b * c
        a = a + 0.5
        b = b * 1.25
        c = c - a

def broken(at: int) -> Iterator[int]:
    """An index past a list's end, in a generator.

    at: the index.
    returns: the list's values.
    """
    var xs = [1, 2, 3]
    yield xs[0]
    yield xs[at]

def fails(at: int) -> int:
    """The same in a task.

    at: the index.
    returns: a value.
    """
    var total = 0
    for x in broken(at):
        total += x
    return total

async def step(k: int) -> int:
    """A future that recurses, waits, and gives its turn.

    k: its number.
    returns: a depth.
    """
    var n = deep(1) + k
    await sleep(0.001 * float(k % 3))
    yield_now()
    return n + deep(2)

async def steps(n: int) -> int:
    """Many at once.

    n: how many.
    returns: the sum.
    """
    var fs: list[Future[int]] = []
    for k in range(n):
        fs.append(step(k))
    var total = 0
    for x in await gather(fs):
        total += x
    return total

def fill(c: Channel[int], n: int):
    """The numbers below n, sent.

    c: where.
    n: how many.
    """
    for i in range(n):
        c.send(i)
    c.close()

def floats():
    """The text of floats, and back."""
    var xs = [0.1, 1.0 / 3.0, 1e23, 5e-324, 1.7976931348623157e308, 123456789.125, 2.5e-7]
    for x in xs:
        print(x, f"{x:.3f}"[:12], f"{x:.6e}", f"{x:g}", float(str(x)) == x)
    print(
        float("9007199254740993"),
        float("2.2250738585072011e-308"),
        float("0.500000000000000166533453693773481063544750213623046875"),
    )
    print(2.5 // 1.0, -7.25 % 2.0, 2.0 ** 0.5, int(1e18), round(2.5), round(-0.5))

def arrays() throws IoError:
    """An array in a file, read and mapped.

    throws IoError: the file.
    """
    var a = ndarray([[1.5, 2.0], [3.0, -4.25]])
    save_npy("a.npy", a)?
    var b: ndarray[float, 2] = load_npy("a.npy")?
    var c: ndarray[float, 2] = map_npy("a.npy")?
    print(b[1, 1], c[1, 0], matmul(a, b)[0, 1], c.sum())

def main() throws IoError:
    """Run them.

    throws IoError: a file.
    """
    set_threads(3)
    print(deep(20), list(depths(3)), sum(nested(40)))
    print([f"{x:.4f}" for x in mixed(1.5, 6)])
    print(par_map([1, 2, 3, 4, 5, 6], lambda n: deep(3 * n)))
    print(block_on(steps(60)))
    var c: Channel[int] = Channel(4)
    var t = spawn fill(c, 1000)
    var total = 0
    while true:
        var x = c.recv()
        if x.is_none():
            break
        total += x.unwrap()
    t.join()
    print(total)
    floats()
    arrays()
    print("un\ndeux")
    var bad = spawn fails(7)
    print(fails(2))
    print(bad.join())
