"""Sleeps in tasks and in futures, a task's end awaited, a lock held over a
sleep."""

from std.future import sleep, gather, block_on
from std.sync import Arc, Mutex

def naps(n: int, secs: float) -> int:
    """Sleep.

    n: its name.
    secs: how long.
    returns: n.
    """
    block_on(sleep(secs))
    print("awake", n)
    return n

def works(n: int) -> int:
    """Work.

    n: how much.
    returns: a sum.
    """
    var t = 0
    for i in range(n):
        t += i * i % 7
    print("worked")
    return t

async def one(n: int, secs: float) -> int:
    """A step.

    n: its name.
    secs: how long.
    returns: n.
    """
    await sleep(secs)
    print("step", n)
    return n

async def waits_for_a_task(n: int) -> int:
    """A task's end from a future.

    n: its name.
    returns: it.
    """
    var t = spawn naps(n, 0.25)
    var r = await t
    print("the task", r)
    return r

async def all_of_it() -> int:
    """Many.

    returns: a sum.
    """
    var r = await gather([one(1, 0.3), one(2, 0.1), one(3, 0.2), waits_for_a_task(9)])
    print(r)
    return sum(r)

def holds(m: Arc[Mutex[int]], n: int):
    """A lock held over a sleep.

    m: the lock.
    n: what to add.
    """
    var g = m.lock()
    var was = g.get()
    block_on(sleep(0.05))
    g.set(was + n)

def main():
    """Run."""
    var ts = [spawn naps(i, 0.5 - float(i) * 0.1) for i in range(5)]
    var w = spawn works(100000)
    print(sum([t.join() for t in ts]))
    print(w.join())
    print(block_on(all_of_it()))
    var m = Arc(Mutex(0))
    var hs = [spawn holds(m.clone(), i) for i in range(10)]
    for var h in hs:
        h.join()
    print(m.lock().get())
    naps(7, 0.1)
