"""Many tasks: waiting at once for more than the system is asked about in one
call, and one after another."""

from std.future import sleep, block_on

def reads(i: int) -> int:
    """A line of a pipe.

    i: the pipe.
    returns: its number.
    """
    for l in open(f"pipe:{i}", "r").unwrap():
        return int(l)
    return -1

def writes(i: int):
    """The line.

    i: the pipe.
    """
    open(f"pipe:{i}", "w").unwrap().write(f"{i}\n").unwrap()

def small(i: int) -> int:
    """Nothing much.

    i: a number.
    returns: it.
    """
    return i

def nap(i: int) -> int:
    """A sleep.

    i: a number.
    returns: it.
    """
    block_on(sleep(float(300 - i) * 0.01))
    return i

def main():
    """Run."""
    var rs = [spawn reads(i) for i in range(300)]
    var ws = [spawn writes(299 - i) for i in range(300)]
    print(sum([t.join() for t in rs]))
    for var w in ws:
        w.join()
    var t = 0
    for i in range(20000):
        t += (spawn small(i)).join()
    print(t)
    var ns = [spawn nap(i) for i in range(300)]
    print(sum([x.join() for x in ns]))
