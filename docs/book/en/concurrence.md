# Concurrency

## Two models, two eras

Python has the GIL: a single thread executes Python code at a time; concurrency there happens through I/O threads or by bypassing the GIL. Go does the opposite: lightweight goroutines, launched with `go f()`, which run in parallel on a thread pool, without a GIL, and channels to talk to each other.

Pat adopts Go's two models, and distinguishes them sharply:

- **tasks** (`spawn`, `std.task`): real parallelism on the thread pool, for CPU-hungry computation;
- **futures** (`async`/`await`, `std.future`): cooperative concurrency on an event loop, for I/O (network, files, timers) — waiting blocks no thread.

The two models talk to each other: a task is awaited without blocking with `await`, and a future delegates blocking work to the pool with `spawn_blocking`.

## Tasks: `spawn` and the thread pool

`spawn` is a keyword, not a function: `spawn f(args)` evaluates the arguments right away, puts the call in the pool's queue, and returns a handle `Task[T]`. The type `T` is `f`'s return type. `t.join()` blocks the current task until the result — and **re-raises the error** if the task failed (section "Errors" below).

```pat
"""Tasks: spawn, join, par_map."""

from std.task import par_map, set_threads

def fib(n: int) -> int:
    """A CPU-bound function.

    n: the index of the Fibonacci number, from 0.
    returns: fib(n), computed naively (slow on purpose).
    """
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def square(x: int) -> int:
    """Square a number.

    x: the number.
    returns: x * x.
    """
    return x * x

def main():
    """Run tasks on the pool, then join them."""
    set_threads(4)
    var t1 = spawn fib(30)
    var t2 = spawn fib(31)
    print(t1.join() + t2.join())

    var xs = [1, 2, 3, 4, 5, 6, 7, 8]
    print(par_map(xs, square))
    print(par_map(xs, lambda x: x * x))
```

```sh
$ pat run --interp tasks.pat
2178309
[1, 4, 9, 16, 25, 36, 49, 64]
[1, 4, 9, 16, 25, 36, 49, 64]
```

A few rules of the pool:

- `set_threads(n)` fixes the pool's size, **before its first task** (afterwards it panics); without a call, the size comes from the `PAT_THREADS` environment variable, otherwise from the number of CPUs.
- `par_map(xs, f)` distributes the list over the pool and returns the results **in the list's order**; a worker's first error is re-raised.
- Dropping a `Task` without `join()` **detaches** it: it runs to completion, and if it fails the failure is reported at the end of the program (see below).

## Channels: `Channel[T]`

A channel is a queue between tasks: `Channel(capacity)` creates it, `.clone()` gives another handle on the same queue (that is how a spawned task shares it). The capacity bounds the pending elements — `Channel(0)` is unbounded. A channel's elements must be `Send` (next section).

- `send(x)` puts `x` in the queue (an `own T`: the value moves in), blocking while the queue is full;
- `recv()` returns the oldest element, blocking while the queue is empty and open; once the queue is closed and drained, it returns `None`;
- `try_recv()` returns the oldest element or `None` if there is none, without blocking;
- `close()` forbids further sends; receivers drain what is in the queue, then receive `None`;
- `len()` counts the queued elements.

The classic pattern is a pool of workers that pull jobs and return their results, put back in order by a collector:

```pat
"""A worker pool: results carry their index, put back in order."""

from std.sync import Channel

class Job:
    """A number to square.

    index: its place in the input.
    value: the number.
    """
    index: int
    value: int

class Square:
    """A job's result.

    index: the job's place in the input.
    value: the square.
    """
    index: int
    value: int

def worker(jobs: Channel[Job], done: Channel[Square]):
    """Square every job pulled from `jobs`, send each result as it is done.

    jobs: the jobs.
    done: their results.
    """
    while true:
        match jobs.recv():
            case Some(j):
                done.send(Square(j.index, j.value * j.value))
            case None:
                return

def main():
    """Feed four workers, collect the results back in the input's order."""
    var jobs: Channel[Job] = Channel(4)
    var done: Channel[Square] = Channel(0)
    var ts: list[Task[none]] = []
    for i in range(4):
        ts.append(spawn worker(jobs.clone(), done.clone()))
    for i in range(12):
        jobs.send(Job(i, i))
    jobs.close()
    for t in move ts:
        t.join()
    done.close()
    var out: list[int] = []
    for i in range(12):
        out.append(0)
    while true:
        match done.recv():
            case Some(s):
                out[s.index] = s.value
            case None:
                break
    print(out)
```

```sh
$ pat run --interp pool.pat
[0, 1, 4, 9, 16, 25, 36, 49, 64, 81, 100, 121]
```

The results arrive in **any order** (workers advance at their own pace), which is why each result carries its `index`: the collector puts it back in place. Here `jobs` is bounded to 4: if the workers slow down, `send` blocks the producer — that is the bounded queue's **backpressure**.

A task blocked in `send` or `recv` does not block the pool: while it waits, its slot is taken by another pool thread running the queued tasks, so workers blocked on an empty channel cannot prevent the task that will fill it from running.

## Futures: the event loop

For I/O, waiting should not cost a thread. An `async def f(...) -> T` function executes nothing at the call: it returns a `Future[T]`. `await fut` waits for the result without blocking a thread — and re-throws the future's declared error. From synchronous code, `block_on(fut)` runs an event loop until the result. `gather([f1, f2, ...])` runs futures concurrently and returns their results **in the futures' order**, or the first error.

```pat
"""Futures: cooperative concurrency for I/O-bound work."""

from std.future import block_on, gather, sleep, yield_now

async def fetch(name: str, seconds: float) -> str:
    """A fake fetch: a short sleep is the round trip.

    name: the address.
    seconds: the round-trip time.
    returns: the page body.
    """
    await sleep(seconds)
    print("awake:", name)
    return "<html>GET " + name + "</html>"

def triangle(n: int) -> int:
    """1 + 2 + ... + n, yielding at every step.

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

def main():
    """Gather fetches and interleaved computations."""
    print(block_on(gather([fetch("slow", 0.06), fetch("fast", 0.02)])))
    print(block_on(gather([triangle_of(10), triangle_of(100), triangle_of(1000)])))
```

```sh
$ pat run --interp futures.pat
awake: fast
awake: slow
[<html>GET slow</html>, <html>GET fast</html>]
[55, 5050, 500500]
```

Two observations on this output. First `awake: fast` precedes `awake: slow`: timers fire by deadline, not by registration order — but the list returned by `gather` keeps **the arguments' order** (`slow` first). Then `triangle` is an ordinary function that calls `yield_now()` at each step: futures are stackful, the `yield` crosses all nested calls, and the three triangles advance interleaved — hence `[55, 5050, 500500]` in order.

`std.net` and `std.http` expose their sockets and requests as futures (`await l.accept()`, `await http_get(url)`): that is the whole point of the model, dozens of network waits on a single thread.

The bridge between the two models: a `Task[T]` is a `Future[T]`, so `await t` waits for a pool task without blocking the loop; and `spawn_blocking(expr)` pushes blocking work onto the pool from a future, to be awaited afterwards:

```pat
"""spawn_blocking: blocking work on the pool, awaited from a future."""

from std.future import block_on
from std.task import spawn_blocking

def fib(n: int) -> int:
    """A CPU-bound function.

    n: the index of the Fibonacci number, from 0.
    returns: fib(n), computed naively (slow on purpose).
    """
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

async def compute() -> int:
    """Push fib(32) to the pool, await it without blocking the loop.

    returns: fib(32).
    """
    var t = spawn_blocking(fib(32))
    return await t

def main():
    """Bridge the two models."""
    print(block_on(compute()))
```

```sh
$ pat run --interp bridge.pat
2178309
```

## What can cross: `Send` — and sharing state

A task runs on another thread: the compiler requires everything the spawned expression uses to be **`Send`**. `Send` is an auto trait, and most values already are: scalars (`int`, `float`, `bool`, `char`), `str`, collections (`list`, `dict`, `set`), `Option`, `Result`, tuples, `Arc`, `Mutex`, `RwLock`, `Channel`, `Atomic`, tasks, futures and functions. A class is `Send` if all its fields are — a plain data class crosses without doing anything:

```pat
"""A plain class is Send: its fields cross to the task."""

class Point:
    """A point in the plane.

    x: the horizontal coordinate.
    y: the vertical coordinate.
    """
    x: int
    y: int

def dist2(p: Point) -> int:
    """The squared distance to the origin.

    p: the point.
    returns: x*x + y*y.
    """
    return p.x * p.x + p.y * p.y

def main():
    """Send a Point to a task."""
    var t = spawn dist2(Point(3, 4))
    print(t.join())
```

```sh
$ pat run --interp send_class.pat
25
```

The only values that are not: **`Rc`** (single-thread reference counting), **lock guards** and **`ptr[T]`** (raw pointer) — three notions introduced in the ownership chapter. The compiler refuses the spawn with an error that indicates the fix:

```pat
"""A non-Send value cannot cross to a task."""

from std.sync import Rc

def use_it(xs: Rc[list[int]]) -> int:
    """Sum a shared list.

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Spawn with an Rc."""
    var rc = Rc([1, 2, 3])
    var t = spawn use_it(rc)
    print(t.join())
```

```sh
$ pat run --interp not_send.pat
not_send.pat:19:13: error: `rc` is not Send (Rc[list[int]]): spawned work cannot use it on another thread — share it through Arc/Mutex, or clone the data
```

Two fixes, depending on whether the task needs a **copy** or a **share**. For a copy, move a `Send` value into the task with `move` — here a plain list, which is `Send`:

```pat
"""Send fixed: move the data into the task."""

def total(xs: list[int]) -> int:
    """Sum a list.

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Move a plain list into the task."""
    var xs = [1, 2, 3]
    var t = spawn total(move xs)
    print(t.join())
```

```sh
$ pat run --interp send_fixed.pat
6
```

For a share, go through `Arc` (Rc's multi-thread twin), which is `Send`: you clone the handle, not the data, and the caller keeps its own:

```pat
"""Send fixed: share through Arc, which is Send."""

from std.sync import Arc

def total(xs: Arc[list[int]]) -> int:
    """Sum a shared list.

    xs: the list behind the Arc.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Clone the Arc handle into the task."""
    var shared = Arc([1, 2, 3])
    var t = spawn total(shared.clone())
    print(t.join())
    print(shared)
```

```sh
$ pat run --interp send_arc.pat
6
[1, 2, 3]
```

When the shared state is **mutable**, enclose it in a `Mutex` behind the `Arc` (both seen in the ownership chapter): each task clones the `Arc` handle, locks, modifies through the guard, and the guard unlocks on its release (`del g`, end of block):

```pat
"""Shared state across tasks: Arc and Mutex."""

from std.sync import Arc, Mutex

def worker(shared: Arc[Mutex[list[int]]], i: int) -> int:
    """Append i * i to the shared list under the lock.

    shared: the list every task appends to, behind its lock.
    i: this task's value.
    returns: the list's length after the append.
    """
    var g = shared.lock()
    g.append(i * i)
    return g.len()

def main():
    """Eight tasks, one shared list."""
    var empty: list[int] = []
    var shared = Arc(Mutex(empty))
    var tasks: list[Task[int]] = []
    for i in range(8):
        var mine = shared.clone()
        tasks.append(spawn worker(mine, i))
    var total = 0
    for t in tasks:
        total += t.join()
    print("lengths summed:", total)
    var g = shared.lock()
    var sum = 0
    for x in g:
        sum += x
    print("sum of squares:", sum)
    del g
```

```sh
$ pat run --interp shared.pat
lengths summed: 36
sum of squares: 140
```

For a simple shared counter, no lock needed: `Atomic(x)` is an `int` shared between tasks, `.clone()` shares it, and each operation is sequentially consistent — `load()`, `store(v)`, `add(d)` (returns the previous value), `compare_exchange(expected, new)`:

```pat
"""Atomic: a counter shared by many tasks, no lock needed."""

from std.sync import Atomic

def bump(c: Atomic, times: int):
    """Add one to a shared counter, `times` times.

    c: the counter.
    times: the additions.
    """
    for i in range(times):
        c.add(1)

def main():
    """Eight tasks, one counter."""
    var c = Atomic(0)
    var ts: list[Task[none]] = []
    for i in range(8):
        ts.append(spawn bump(c.clone(), 1000))
    for t in move ts:
        t.join()
    print("count:", c.load())
```

```sh
$ pat run --interp atomic.pat
count: 8000
```

Eight tasks, a thousand additions each, none lost. Special case of raw pointers: `ptr[T]` is not `Send`, unless the class holding it carries the `@send` decorator — the author then asserts the pointed memory is read-only and shared (see the ownership chapter).

NB: `Sync` is an auto trait, checked at compile time like `Send`. A value a task reads by borrow is shared with the spawner until the task's `join`: it must be `Sync` (`g is not Sync (GzFile): spawned work would share it with this thread`). `Arc[T]` is `Send` when `T` is `Send + Sync` — its clones share the value between threads. Read sharing between threads goes through `Arc[Mutex[T]]`, `Arc[RwLock[T]]`, a `Channel` or an `Atomic`.

Two other scope rules, checked at compile time:

- the spawned work can reach a global only if it is not `var`, or if it is an `Arc`, a `Mutex`, a `RwLock`, a `Channel` or an `Atomic` — a task that modified a `var` global would race with its spawner:

```pat
"""A spawned task cannot mutate a var global."""

var counter = 0

def bump():
    """Increment the global."""
    counter += 1

def main():
    """Spawn the bumper."""
    var t = spawn bump()
    t.join()
```

```sh
$ pat run --interp global.pat
global.pat:11:13: error: spawned work can reach the `var` global `counter` (through `bump`): a task would race with its spawner — pass it as an argument, or make it a Mutex
```

- a named task shares the non-copyable values its call reads, until its `join()`: `var t = spawn total(xs)` borrows `xs`, and modifying it before the `join` is the usual borrow error, naming `t`:

```pat
"""A spawned task borrows what its call reads, until its join."""

def total(xs: list[int]) -> int:
    """Sum a list.

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Mutate the list while the task still borrows it."""
    var xs = [1, 2, 3]
    var t = spawn total(xs)
    xs.append(4)
    print(t.join())
```

```sh
$ pat run --interp borrow2.pat
borrow2.pat:18:5: error: cannot mutably borrow `xs`: it is already borrowed by `t`
```

## Errors, detached tasks and deadlock

A declared error crosses the task boundary: `join()` (and `await`) **re-raises** it in the waiting task, where `try/except` catches it as usual:

```pat
"""Errors cross the task boundary: join re-raises."""

def checked_fib(n: int) -> int throws ValueError:
    """A CPU-bound function that can fail.

    n: the index; must not be negative.
    returns: fib(n).
    throws ValueError: n is negative.
    """
    if n < 0:
        raise ValueError("n must be non-negative")
    if n < 2:
        return n
    return checked_fib(n - 1) + checked_fib(n - 2)

def main():
    """Join a failed task inside try/except."""
    var bad = spawn checked_fib(-1)
    try:
        bad.join()
    except ValueError as e:
        print("caught:", e.message())
```

```sh
$ pat run --interp failing.pat
caught: n must be non-negative
```

A detached task (`t.detach()`) that fails is reported on stderr at the end of the program, in spawn order; the exit code remains `main`'s. (A task handle dropped without `join()` or `detach()` is a compile error: "the task `t` … is dropped at the end of its block without `join()` or `detach()`".)

```pat
"""A detached task that fails is reported at program end."""

def boom() -> int throws ValueError:
    """Always raise.

    returns: never.
    throws ValueError: always.
    """
    raise ValueError("boom")

def main():
    """Spawn the task, detach it, and finish."""
    var t = spawn boom()
    t.detach()
    print("main is done")
```

```sh
$ pat run --interp detached.pat
main is done
detached task failed: ValueError: boom
```

The interpreter, which is the reference semantics, runs tasks **deterministically**: an execution runs only one at a time and switches only at waiting points (`join`, `await`, blocking `recv`/`send`, `lock`), always the oldest ready task; the same execution therefore always prints the same bytes. If only blocked tasks remain and none is ready, it is a **deadlock**, detected and named:

```pat
"""A deadlock: every task waits, none can run."""

from std.sync import Channel

def waiter(q: Channel[int]):
    """Wait for an item that never comes.

    q: the channel to receive from.
    """
    q.recv()

def main():
    """Spawn two waiters on empty channels, then join."""
    var q1: Channel[int] = Channel(0)
    var q2: Channel[int] = Channel(0)
    var t1 = spawn waiter(q1.clone())
    var t2 = spawn waiter(q2)
    t1.join()
    t2.join()
```

```sh
$ pat run --interp deadlock.pat
panic: RuntimeError: deadlock: main joins task 1 (waiter); task 1 (waiter) receives from an empty channel; task 2 (waiter) receives from an empty channel
```

Compiled programs have no such detection: a deadlocked program waits there forever. Finally, a `print` from parallel tasks never interleaves: printing holds stdout from its first value to its newline.

## Summary

- `spawn f(args)` runs `f` on the thread pool and returns a `Task[T]`; `t.join()` returns the result or re-raises the error; `par_map` distributes a list; `set_threads(n)` sizes the pool before its first task.
- `Channel[T]` makes tasks communicate (`send`/`recv`/`try_recv`/`close`/`len`), with backpressure if the queue is bounded; a worker pulls, computes, returns — the collector puts the results back in order thanks to their index.
- `async def` returns a `Future[T]`, `await` waits for it without blocking a thread, `block_on`/`gather` drive them from the synchronous world, `spawn_blocking` brings the pool into a future.
- Only `Send` crosses into a task (`Rc`, lock guards and `ptr[T]` are excluded — ownership chapter); a mutable shared state goes into `Arc[Mutex[T]]` / `Arc[RwLock[T]]`, a counter into `Atomic`; a named task borrows what its call reads until its `join`.
- The interpreter schedules tasks deterministically and detects deadlocks; parallel `print`s never interleave.
