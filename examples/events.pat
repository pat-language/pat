"""std.future's Event: futures on one event loop wait for a flag another
sets (Python's asyncio.Event), without polling."""

from std.future import Event, block_on, gather, sleep

async def waiter(e: Event, name: str) -> str:
    """Wait for the signal.

    e: the event.
    name: who waits.
    returns: who woke.
    """
    await e.wait()
    print("woken:", name)
    return name

async def signaller(e: Event) -> str:
    """Signal every waiter at once.

    e: the event.
    returns: done.
    """
    await sleep(0.02)
    print("setting; set before:", e.is_set())
    e.set()
    return "set"

async def round_trip(ping: Event, pong: Event, n: int) -> int:
    """Answer each ping with a pong.

    ping: set by the other side.
    pong: set by this side.
    n: how many rounds.
    returns: the rounds answered.
    """
    var done = 0
    for i in range(n):
        await ping.wait()
        ping.clear()
        done += 1
        pong.set()
    return done

async def pinger(ping: Event, pong: Event, n: int) -> int:
    """Send pings, each after the last pong.

    ping: set by this side.
    pong: set by the other side.
    n: how many rounds.
    returns: the rounds completed.
    """
    var done = 0
    for i in range(n):
        ping.set()
        await pong.wait()
        pong.clear()
        done += 1
    return done

def main():
    """Wake three waiters at once, then play ping-pong."""
    var e = Event()
    print(block_on(gather([waiter(e, "a"), waiter(e, "b"), signaller(e), waiter(e, "c")])))
    # set already: a wait completes at once
    print(block_on(waiter(e, "late")))
    e.clear()
    print("cleared:", e.is_set())
    var ping = Event()
    var pong = Event()
    print(block_on(gather([round_trip(ping, pong, 5), pinger(ping, pong, 5)])))
