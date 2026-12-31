"""Two tasks wait for standard input while a third works."""

from std.sync import Atomic
from std.time import perf_counter

def reads() -> int:
    """The sum of the numbers it reads.

    returns: it.
    """
    var all = 0
    for line in stdin():
        all += int(line)
    return all

def works(done: Atomic):
    """Say that it ran.

    done: set to 1.
    """
    done.store(1)

def sends_one(done: Atomic) -> int:
    """Queue `works`, then read with the other.

    done: for `works`.
    returns: the sum of the numbers it reads.
    """
    var w = spawn works(done)
    var all = reads()
    w.join()
    return all

def main():
    """Run the three; the lines come once the third has worked."""
    var done = Atomic(0)
    var a = spawn reads()
    var start = perf_counter()
    while perf_counter() - start < 0.2:
        pass
    var b = spawn sends_one(done)
    while done.load() == 0 and perf_counter() - start < 10.0:
        pass
    print("worked", done.load())
    flush()
    print(a.join() + b.join())
