"""Generators and futures in tasks: let go waiting at a yield, ended by
their own error, closed with one, inside a panic, awaited or not."""

from std.future import Event, block_on, gather, sleep, spawn_local, yield_now
from std.sync import Arc, Atomic, Mutex

def held(live: Atomic, m: Arc[Mutex[int]], n: int) -> Iterator[str]:
    """Strings, a lock's guard held between them.

    live: counts the generators under way.
    m: the lock.
    n: the bound.
    returns: n strings.
    """
    live.add(1)
    try:
        with var g = m.lock():
            for i in range(n):
                g.set(g.get() + 1)
                yield "s" + str(i)
    finally:
        live.add(-1)

def nested(live: Atomic, m: Arc[Mutex[int]], n: int) -> Iterator[(int, str)]:
    """The strings of another generator, numbered.

    live: counts the generators under way.
    m: the lock.
    n: the bound.
    returns: n pairs.
    """
    var i = 0
    for s in held(live, m, n):
        yield (i, s)
        i += 1

def sour(live: Atomic) -> Iterator[int] throws ValueError:
    """One number; closing it raises.

    live: counts the generators under way.
    returns: one number.
    throws ValueError: when closed.
    """
    live.add(1)
    try:
        yield 1
    finally:
        live.add(-1)
        raise ValueError("sour close")

def walk(live: Atomic, rounds: int, how: int) -> int:
    """Take a few items of many generators, and let each go waiting.

    live: counts the generators under way.
    rounds: how many.
    how: 0 returns, 1 panics with two generators waiting, 2 lets go one
        whose close raises.
    returns: the items taken.
    """
    var m = Arc(Mutex(0))
    var got = 0
    for r in range(rounds):
        for p in nested(live, m, 5):
            got += 1
            if p[0] == r % 6:
                break
        got += len(list(held(live, m, 3)))
    if how == 2:
        var s = sour(live)
        got += s.next().unwrap()
    if how == 1:
        var a = nested(live, m, 4)
        var x = a.next()
        var none_left: list[int] = []
        return none_left[got]
    return got

async def step(live: Atomic, e: Event, i: int) -> str:
    """Wait, holding a generator and a string.

    live: counts the generators under way.
    e: what to wait for.
    i: the number.
    returns: its text.
    """
    var m = Arc(Mutex(0))
    var g = held(live, m, 3)
    var s = g.next().unwrap()
    if i % 7 == 6:
        e.set()
    if i % 2 == 0:
        await e.wait()
    else:
        yield_now()
    return s + str(i)

async def together(live: Atomic, n: int) -> int:
    """Futures run together, one started and left behind.

    live: counts the generators under way.
    n: how many.
    returns: the length of their texts.
    """
    var e = Event()
    var left = spawn_local(step(live, e, 1))
    left.detach()
    var fs: list[Future[str]] = []
    for i in range(n):
        fs.append(step(live, e, i))
    var total = 0
    for s in await gather(fs):
        total += len(s)
    # one never run
    var idle = step(live, e, 0)
    idle.detach()
    return total

def loops(live: Atomic, n: int) -> int:
    """An event loop in a task.

    live: counts the generators under way.
    n: how many futures.
    returns: together's.
    """
    return block_on(together(live, n))

def main():
    """Rounds of each, then the count: zero once every task ended."""
    var live = Atomic(0)
    for round in range(4):
        var ts: list[Task[int]] = []
        for i in range(40):
            ts.append(spawn walk(live.clone(), 12, 0))
            ts.append(spawn loops(live.clone(), 14))
        (spawn walk(live.clone(), 3, 1)).detach()
        ts.append(spawn walk(live.clone(), 3, 2))
        var total = 0
        for t in move ts:
            total += t.join()
        print(total)
    var spins = 0
    while live.load() != 0 and spins < 400:
        block_on(sleep(0.005))
        spins += 1
    print("live", live.load())
