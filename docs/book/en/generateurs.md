# Generators (`yield`)

## Why a generator

Python has `yield`: a function that "yields" values one by one, without building a list. Pat has it too. A function declared `-> Iterator[T]` whose body contains `yield`s is a **generator**: the call executes nothing, it returns the generator, an `Iterator[T]` that retains the call's arguments. Each `next()` runs the body from where it stopped up to the next `yield v` and returns `Some(v)`; when the body ends, `next()` returns `None`, and keeps returning it afterwards.

Nothing is collected in advance: a generator can be infinite or larger than memory. It is the other half of the iterator story (generics chapter) — there, a class with `next(var self) -> Option[T]`; here, a function that produces values "on demand".

## A first generator

```pat
"""Generators: a function that yields, called like any function."""

def numbers(n: int) -> Iterator[int]:
    """The numbers below n.

    n: the bound.
    returns: 0, 1, ... n - 1.
    """
    var i = 0
    while i < n:
        yield i
        i += 1

def squares(n: int) -> Iterator[int]:
    """The squares of the numbers below n, from another generator.

    n: the bound.
    returns: the squares.
    """
    for x in numbers(n):
        yield x * x

def kmers(seq: str, k: int) -> Iterator[str]:
    """The k-mers of a sequence, in order.

    seq: the sequence.
    k: their length.
    returns: each k-mer.
    """
    for i in range(len(seq) - k + 1):
        yield seq[i:i + k]

def main():
    """Run."""
    for x in numbers(3):
        print(x)
    print(list(squares(5)))
    var seen: set[str] = set()
    for m in kmers("ACGTACGT", 3):
        seen.add(m)
    print(len(seen))
    var g = numbers(4)
    print(g.next(), g.next(), g.next(), g.next())
```

```sh
$ pat run --interp gen_basics.pat
0
1
2
[0, 1, 4, 9, 16]
4
Some(0) Some(1) Some(2) Some(3)
```

A generator **is an iterator**: `for`, `list(g)`, `set(g)`, comprehensions, `x in g` and `Iterable[T]` parameters take it as is. Like any named iterator, it is declared with `var` (`var g = numbers(4)`) and each read advances it: `g.next()` returns `Some(0)`, `Some(1)`, ... — a fifth read of a 4-element generator would return `None`. Generators compose: `squares` iterates over `numbers` and re-yields each square, and `kmers` produces the 3-mers of a DNA sequence one by one (4 distinct ones here).

## A generator's errors

The body declares its errors with `throws`, like any function — but **the call raises nothing**: the error that leaves the body comes out of the `next()`, the `for`, the `list(g)` that ran it, and that is where a `try` catches it (errors chapter):

```pat
"""A generator's error comes out of the next() that ran it."""

def checked(xs: list[int]) -> Iterator[int] throws ValueError:
    """The values, until a negative one.

    xs: the values.
    returns: the values before the first negative one.
    throws ValueError: a negative value.
    """
    for x in xs:
        if x < 0:
            raise ValueError("negative: " + str(x))
        yield x

def main():
    """Iterate and catch where the error surfaces."""
    try:
        for x in checked([1, 2, -3, 4]):
            print("checked", x)
    except ValueError as e:
        print("error:", e.message())
```

```sh
$ pat run --interp gen_errors.pat
checked 1
checked 2
error: negative: -3
```

After the error, the generator is finished: its next `next()` calls return `None`.

## Closing and cleanup: `close()`, `throw(e)`

A generator stops cleanly even when the consumer leaves early: a `break` (or a `return`, or an error) in the loop closes the generator, and its `finally` blocks run. `close()` does the same by hand — it raises `GeneratorExit` at the `yield` where the generator is waiting — and `throw(e)` raises the error `e` there instead, for the body to handle. This is the framework-dependency protocol (FastAPI's `yield`): open a resource, yield it, then clean up whatever happens:

```pat
"""Cleanup: finally runs when the consumer stops early; throw/close drive it."""

class Db:
    """A connection.

    name: its name.
    """
    name: str

    def close(self):
        """Close it."""
        print("closed", self.name)

def guarded(n: int) -> Iterator[int]:
    """Numbers, with a cleanup message when the generator ends or is dropped.

    n: the bound.
    returns: 0 .. n - 1.
    """
    try:
        for i in range(n):
            yield i
    finally:
        print("guarded: cleanup")

def get_db(name: str) -> Iterator[Db] throws ValueError:
    """A dependency: a connection for one request, closed after it.

    name: the connection's name.
    returns: the connection.
    throws ValueError: the request's failure, after the cleanup.
    """
    var db = Db(name)
    print("open", name)
    try:
        yield db
    except ValueError as e:
        print("rollback:", e.message())
        raise e
    finally:
        db.close()

def serve(name: str, fail: bool) throws ValueError:
    """Run a request with its dependency, as a framework does.

    name: the request.
    fail: whether the handler fails.
    throws ValueError: the handler's failure.
    """
    var dep = get_db(name)
    var db = dep.next().unwrap()
    if fail:
        dep.throw(ValueError("handler failed"))
    else:
        print("handled with", db.name)
        dep.close()

def main() throws ValueError:
    """Break early, then two requests.

    throws ValueError: a request that fails.
    """
    for x in guarded(10):
        if x == 2:
            break
        print("guarded", x)
    print("after the loop")
    serve("a", false)
    try:
        serve("b", true)
    except ValueError as e:
        print("request failed:", e.message())
```

```sh
$ pat run --interp gen_close.pat
guarded 0
guarded 1
guarded: cleanup
after the loop
open a
handled with a
closed a
open b
rollback: handler failed
closed b
request failed: handler failed
```

In the loop, the `break` on `x == 2` closes the generator: its `finally` prints `guarded: cleanup` before the program continues. In `serve`, the consumer drives the dependency by hand: `dep.next()` starts the body up to `yield db`; if the handler fails, `dep.throw(...)` raises the error at the `yield`, the `except` does the rollback, the `finally` closes the connection in all cases; otherwise `dep.close()` only triggers the cleanup.

One limit to know: a generator's `return` takes no value. The **wasm** target runs generators like the other modes (its contexts are switched by asyncify). On the other hand, a `for` loop placed directly on a generator call (`for m in kmers(s, 3):`) compiles into the body's loop with the `yield` unrolled — no generator is built, the loop runs as fast as a hand-written one.

## Summary

- A function `-> Iterator[T]` with `yield`s is a generator: the call returns an `Iterator[T]` without executing anything, each `next()` goes to the next `yield`.
- It is an iterator: `for`, `list`, `set`, comprehensions, `Iterable[T]`; named, it is declared `var` and advances at each read.
- `yield v` is a statement; the body's errors come out of the `next()`/`for` that ran it, catchable with `try`.
- `break`, `close()` and drop close the generator (the `finally`s run); `throw(e)` injects an error there — the framework-dependency protocol.
- The wasm target runs generators (asyncify); a generator's `return` takes no value.
