"""Values whose last holder is another task: what each kind holds is let
go exactly once, by a task that ends, raises or panics."""

from std.sync import Arc, Atomic, Channel, Mutex, RwLock
from std.future import sleep

class Tok:
    """A counted value.

    live: how many there are.
    id: its number.
    """
    live: Atomic
    id: int

    def drop(own self):
        """One less."""
        self.live.add(-1)

def tok(live: Atomic, id: int) -> Tok:
    """One more counted value.

    live: the count.
    id: its number.
    returns: the value.
    """
    live.add(1)
    return Tok(live.clone(), id)

def numbers(live: Atomic, n: int) -> Iterator[int]:
    """The numbers below n, a counted value held meanwhile.

    live: the count.
    n: the bound.
    returns: 0 .. n - 1.
    """
    var t = tok(live, n)
    try:
        for i in range(n):
            yield i + t.id - n
    finally:
        live.add(1000000)
        live.add(-1000000)

def failing(live: Atomic) -> Iterator[str] throws ValueError:
    """A string, then an error.

    live: the count.
    returns: one string.
    throws ValueError: after it.
    """
    with var t = tok(live, 1):
        yield "item " + str(t.id)
        raise ValueError("the end")

def ends(t: own Tok, how: int, live: Atomic) -> int throws ValueError:
    """End as asked, holding a value, a generator waiting at a yield and
    one that failed.

    t: the value.
    how: 0 returns, 1 raises, 2 panics.
    live: the count.
    returns: the value's number.
    throws ValueError: when asked.
    """
    var g = numbers(live, 9)
    var first = g.next().unwrap()
    var seen = 0
    try:
        for s in failing(live):
            seen += len(s)
    except ValueError as e:
        seen += 1
    if how == 1:
        raise ValueError("asked")
    var xs = [seen - 7, first]
    return xs[how] + t.id

def tasks(live: Atomic, n: int) -> int:
    """Tasks joined, and tasks detached.

    live: the count.
    n: how many.
    returns: what the joined ones gave.
    """
    var ts: list[Task[int]] = []
    for i in range(n):
        if i % 100 == 99:
            (spawn ends(tok(live, i), 2, live.clone())).detach()
        else:
            ts.append(spawn ends(tok(live, i), 1 if i % 10 == 5 else 0, live.clone()))
    var total = 0
    for t in move ts:
        try:
            total += t.join()
        except ValueError as e:
            total += 1
    return total

def queue(live: Atomic, c: own Channel[Tok], n: int, close: bool):
    """Queue values, and let the channel go.

    live: the count.
    c: the channel.
    n: how many.
    close: whether to close it.
    """
    for i in range(n):
        c.send(tok(live, i))
    if close:
        c.close()

def take(c: own Channel[Tok], most: int) -> int:
    """Receive at most `most` values, and let the channel go.

    c: the channel.
    most: how many.
    returns: how many came.
    """
    var got = 0
    while got < most:
        match c.recv():
            case Some(t):
                got += 1
            case None:
                break
    return got

def channels(live: Atomic, n: int) -> int:
    """Channels let go with values still queued, by whoever is last.

    live: the count.
    n: how many channels.
    returns: the values received.
    """
    var ts: list[Task[int]] = []
    for i in range(n):
        var c: Channel[Tok] = Channel(0)
        (spawn queue(live.clone(), c.clone(), 6, false)).detach()
        ts.append(spawn take(c, 4))
    var got = 0
    for t in move ts:
        got += t.join()
    return got

def under(m: Arc[Mutex[list[Tok]]], r: Arc[RwLock[Tok]], t: own Tok, fail: bool) -> int:
    """Use a value behind each lock.

    m: a list behind a lock.
    r: a value behind a lock.
    t: what to put in the list.
    fail: whether to panic, the locks held.
    returns: the read value's number.
    """
    var a = r.read()
    var g = m.lock()
    g.append(t)
    var xs = [a.id]
    return xs[1 if fail else 0]

def locks(live: Atomic, n: int) -> int:
    """Locks let go by whoever is last, some of them poisoned.

    live: the count.
    n: how many pairs.
    returns: what the tasks read.
    """
    var ts: list[Task[int]] = []
    for i in range(n):
        var m: Arc[Mutex[list[Tok]]] = Arc(Mutex([]))
        var r = Arc(RwLock(tok(live, 3)))
        if i % 50 == 49:
            # a failed task's arguments stay until the program's end: these
            # count apart
            var apart = Atomic(0)
            m = Arc(Mutex([]))
            r = Arc(RwLock(tok(apart, 3)))
            (spawn under(m, r, tok(apart, 9), true)).detach()
        else:
            for k in range(3):
                ts.append(spawn under(m.clone(), r.clone(), tok(live, k), false))
    var total = 0
    for t in move ts:
        total += t.join()
    return total

def main():
    """Rounds of each, then the count: zero once every task ended."""
    var live = Atomic(0)
    for round in range(3):
        print(tasks(live, 400), channels(live, 100), locks(live, 100))
    # wait for the detached ones
    var spins = 0
    while live.load() != 0 and spins < 400:
        block_on(sleep(0.005))
        spins += 1
    print("live", live.load())
