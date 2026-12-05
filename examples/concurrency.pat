"""Concurrency: tasks (parallel, CPU-bound) and futures (cooperative, I/O-bound)."""

from std.task import par_map, set_threads, spawn_blocking
from std.future import block_on, gather, sleep, yield_now

def fib(n: int) -> int:
    """A CPU-bound function.

    n: the index of the Fibonacci number, from 0.
    returns: fib(n), computed naively (slow on purpose).
    """
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def checked_fib(n: int) -> int throws ValueError:
    """A CPU-bound function that can fail.

    n: the index; must not be negative.
    returns: fib(n).
    throws ValueError: n is negative.
    """
    if n < 0:
        raise ValueError("n must be non-negative")
    return fib(n)

async def fetch(url: str) -> str:
    """An I/O-bound coroutine: awaits without blocking a thread.

    url: the address to fetch (simulated: a short sleep is the round trip).
    returns: the page body.
    """
    await sleep(0.01)
    return "<html>GET " + url + "</html>"

async def fetch_all(urls: list[str]) -> list[str]:
    """Many I/O operations, one thread.

    urls: the addresses to fetch, in order.
    returns: one page body per address, in the same order.
    """
    var fs: list[Future[str]] = []
    for url in urls:
        fs.append(fetch(url))
    return await gather(fs)

def triangle(n: int) -> int:
    """1 + 2 + ... + n, giving the other futures a turn at each step (a

    plain function: futures are stackful, so it yields from inside one).

    n: the last term.
    returns: the sum.
    """
    var s = 0
    for i in range(1, n + 1):
        s += i
        yield_now()
    return s

async def triangle_of(n: int) -> int:
    """triangle as a future.

    n: the last term.
    returns: the sum.
    """
    return triangle(n)

async def compute() -> int:
    """Blocking CPU work is pushed to the pool; the future awaits it.

    returns: fib(32), computed on the pool.
    """
    var t = spawn_blocking(fib(32))
    return await t

async def fail() -> int throws ValueError:
    """A coroutine that raises.

    returns: never: the coroutine always raises.
    throws ValueError: always, with the message "boom".
    """
    raise ValueError("boom")

async def await_checked() -> int:
    """await on a failed task raises locally, inside the coroutine.

    returns: -1: the task's error is caught inside the coroutine.
    """
    var t = spawn checked_fib(-1)
    try:
        return await t
    except ValueError as e:
        return -1

@send
class Squares:
    """A table the tasks read together: written once, then only read.

    n: its entries.
    at: the entries, i * i at i.
    """
    n: int
    at: ptr[int]

def squares_table(n: int) -> Squares:
    """The table of the first squares.

    n: its entries.
    returns: the table.
    """
    unsafe:
        var at: ptr[int] = alloc(n)
        for i in range(n):
            at[i] = i * i
        return Squares(n, at)

def square_sum(t: Squares, k: int) -> int:
    """The sum of the squares below k * 4, read from the table.

    t: the table.
    k: the quarter of the bound.
    returns: the sum.
    """
    var s = 0
    unsafe:
        for i in range(k * 4):
            s += t.at[i]
    return s

def main():
    """Two models, one program — and errors cross the boundaries."""
    # the pool's size, before its first task
    set_threads(4)
    # tasks: parallel, CPU-bound (goroutine-like)
    var t1 = spawn fib(30)
    var t2 = spawn fib(31)
    print(t1.join() + t2.join())

    var xs = [1, 2, 3, 4, 5, 6, 7, 8]
    var squares = par_map(xs, lambda x: x * x)
    print(squares)

    # a @send class: its pointer crosses to the tasks, which only read
    var table = squares_table(32)
    print(par_map(xs, lambda k: square_sum(table, k)))

    # futures: cooperative, I/O-bound (coroutine-like)
    var pages = block_on(fetch_all(["https://a.example", "https://b.example"]))
    # interleaved futures: each yields at every step, the results in order
    print(block_on(gather([triangle_of(10), triangle_of(100), triangle_of(1000)])))
    print(pages)

    # composition: a future awaiting a pool task
    var n = block_on(compute())
    print(n)

    # errors are catchable at the boundary: join re-raises
    var bad = spawn checked_fib(-1)
    try:
        bad.join()
    except ValueError as e:
        print(e.message())

    # block_on re-raises the future's error
    try:
        block_on(fail())
    except ValueError as e:
        print(e.message())

    # await raises locally, inside the coroutine
    print(block_on(await_checked()))
