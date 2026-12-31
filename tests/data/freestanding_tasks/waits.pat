"""A child, the input and a lock waited for by a task while another works."""

from std.future import sleep, block_on
from std.sync import Arc, RwLock
from std.process import start_process

def child(name: str, status: str) -> int:
    """Run a child.

    name: its name.
    status: its status.
    returns: it.
    """
    var p = start_process([name, status], pipes = false).unwrap()
    print("waiting for", name)
    return p.wait()

def talks(n: int):
    """Print now and then.

    n: how often.
    """
    for i in range(n):
        print("tick", i)
        block_on(sleep(0.001))

def echo() -> int:
    """Read the input.

    returns: the lines.
    """
    var n = 0
    for l in stdin():
        print("input", l)
        n += 1
    return n

def holds(l: Arc[RwLock[int]], w: bool, n: int):
    """Hold a lock over a sleep.

    l: the lock.
    w: to write.
    n: a name.
    """
    if w:
        var g = l.write()
        print("writer", n)
        block_on(sleep(0.01))
        g.set(g.get() + 1)
    else:
        var g = l.read()
        block_on(sleep(0.01))
        print("reader", n, g.get())

def main():
    """Run."""
    var c = spawn child("slow", "7")
    var t = spawn talks(4)
    print(c.join())
    t.join()
    var e = spawn echo()
    var u = spawn talks(3)
    print(e.join())
    u.join()
    var l = Arc(RwLock(0))
    var hs = [spawn holds(l.clone(), i % 3 == 1, i) for i in range(9)]
    for var h in hs:
        h.join()
    print(l.read().get())
