"""A value a `spawn` moves into its task is the task's: an `own`
parameter drops it at the end of the call, a borrowing one when the
task's call ends, never later than the task, and once."""

class C:
    """A value that says when it goes.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

def take(c: own C) -> int:
    """Take it.

    c: the value.
    returns: its number plus one.
    """
    print(f"take {c.n}")
    return c.n + 1

def look(c: C) -> int:
    """Read it.

    c: the value.
    returns: its number.
    """
    print(f"look {c.n}")
    return c.n

def fail(c: own C, raise_it: bool) -> int throws ValueError:
    """Raise or not.

    c: the value.
    raise_it: raise.
    returns: its number.
    throws ValueError: when asked to.
    """
    if raise_it:
        raise ValueError(f"no {c.n}")
    return c.n

async def later(c: own C) -> int:
    """Take it in a future.

    c: the value.
    returns: its number.
    """
    return c.n

def main():
    """Spawn each, join, then say the handles go."""
    var t1 = spawn take(C(1))
    print(f"joined {t1.join()}")
    var c = C(2)
    var t2 = spawn take(move c)
    print(f"joined {t2.join()}")
    var t3 = spawn look(C(3))
    print(f"joined {t3.join()}")
    var t4 = spawn fail(C(4), true)
    try:
        print(t4.join())
    except ValueError as e:
        print(f"caught {e}")
    var t5 = spawn later(C(5))
    print(f"joined {t5.join()}")
    var d = C(6)
    var t6 = spawn look(d)
    print(f"joined {t6.join()}")
    print("handles go")
