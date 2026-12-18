"""An `own` parameter of an `async def` is dropped once, at the end of
the call: a plain return, an early return, a raise, a nested await,
`gather`, and a future never driven (its arguments go with it).
With an argument `panic`, a panic inside drops it too."""

class C:
    """A value that says when it goes.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

async def plain(c: own C) -> int:
    """Take it.

    c: the value.
    returns: its number plus one.
    """
    return c.n + 1

async def early(c: own C, stop: bool) -> int:
    """Return early or not.

    c: the value.
    stop: return at once.
    returns: a number.
    """
    if stop:
        return -1
    print("late")
    return c.n

async def raising(c: own C, fail: bool) -> int throws ValueError:
    """Raise or not.

    c: the value.
    fail: raise.
    returns: its number.
    throws ValueError: when asked to.
    """
    if fail:
        raise ValueError(f"no {c.n}")
    return c.n

async def nested(c: own C) -> int:
    """Await another with the value.

    c: the value.
    returns: its number plus one.
    """
    return await plain(move c)

async def slow(c: own C, k: int) -> int:
    """Sleep, then take it.

    c: the value.
    k: hundredths of a second to sleep.
    returns: its number plus k.
    """
    await sleep(0.01 * float(k))
    return c.n + k

async def panicking(c: own C) -> int:
    """Panic.

    c: the value.
    returns: never.
    """
    panic(f"boom {c.n}")

async def run() -> int:
    """All of them in turn.

    returns: 0.
    """
    print(await plain(C(1)))
    print(await early(C(2), true))
    print(await early(C(3), false))
    print(await nested(C(4)))
    try:
        print(await raising(C(5), false))
        print(await raising(C(6), true))
    except ValueError as e:
        print(f"caught {e}")
    print(await gather([slow(C(7), 2), slow(C(8), 1)]))
    var fut = plain(C(9))
    print("not driven")
    del fut
    return 0

def main():
    """Run, then panic in one when asked."""
    print(block_on(run()))
    print(block_on(plain(C(11))))
    if len(argv()) > 1 and argv()[1] == "panic":
        block_on(panicking(C(12)))
