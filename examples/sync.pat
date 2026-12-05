"""std.sync: Arc, Mutex, RwLock — shared state across pool tasks."""

from std.sync import Arc, Mutex, RwLock

class Stats:
    """Hit statistics for one page.

    hits: how many times the page was served.
    label: the page's name.
    """
    hits: int
    label: str

def worker(shared: Arc[Mutex[list[int]]], i: int) -> int:
    """Fill slot i of the shared list under the lock, return the length.

    shared: the list every task writes into, behind its lock.
    i: this task's slot and value.
    returns: the list's length.
    """
    var g = shared.lock()
    g[i] = i * i
    return g.len()

def main():
    """Locks shared by tasks; guards deref; get/set on plain values."""
    # a list behind a Mutex, inside an Arc: every task appends
    var shared = Arc(Mutex([0, 0, 0, 0, 0, 0, 0, 0]))
    var tasks: list[Task[int]] = []
    for i in range(8):
        var mine = shared.clone()
        tasks.append(spawn worker(mine, i))
    var total = 0
    for t in tasks:
        total += t.join()
    print(total)
    # the guard derefs to the list: len, iteration, indexing, display
    var g = shared.lock()
    print(g.len(), len(g))
    var sum = 0
    for x in g:
        sum += x
    print(sum, g[0] + g[1])
    print(g)
    del g
    # a plain value behind a Mutex: get/set
    var counter = Mutex(0)
    for i in range(5):
        var c = counter.lock()
        c.set(c.get() + 1)
    with var c2 = counter.lock():
        print(c2.get())
    print(counter)
    # a class behind an RwLock: readers see fields, a writer mutates them
    var stats = RwLock(Stats(0, "page"))
    var r = stats.read()
    print(r.hits, r.label)
    del r
    var w = stats.write()
    w.hits = 3
    w.label = "home"
    del w
    var r2 = stats.read()
    print(r2.hits, r2.label, r2.get().hits)
    del r2
    # Rc: a single-threaded shared box
    var rc = Rc([1, 2, 3])
    var rc2 = rc.clone()
    print(rc2.len(), rc2[2], rc)
