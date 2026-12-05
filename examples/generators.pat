"""generators.pat — functions that yield.

A function declared `-> Iterator[T]` whose body has `yield` statements
is a generator: a call runs nothing and returns the generator; each
`next()` runs the body to its next `yield` and gives that value, None
once the body ends. A generator is an iterator (`for`, `list(...)`,
comprehensions, `Iterable[T]` parameters), and `throw(e)` and `close()`
let a framework drive one as a dependency: set up, yield, tear down.
"""

class Db:
    """A connection.

    name: its name.
    """
    name: str

    def close(self):
        """Close it."""
        print("closed", self.name)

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

def words(text: str) -> Iterator[str]:
    """The words of a text, none if it is empty.

    text: the text.
    returns: its words.
    """
    if text == "":
        return
    for w in text.split(" "):
        yield w.upper()

def halves(xs: list[float]) -> Iterator[float]:
    """Each value halved.

    xs: the values.
    returns: the halves.
    """
    for x in xs:
        yield x / 2.0

def indexed(xs: list[str]) -> Iterator[(int, str)]:
    """The values with their positions.

    xs: the values.
    returns: (position, value) pairs.
    """
    var i = 0
    for x in xs:
        yield (i, x)
        i += 1

def guarded(n: int) -> Iterator[int]:
    """Numbers, with a message when the generator ends or is dropped.

    n: the bound.
    returns: 0 .. n - 1.
    """
    try:
        for i in range(n):
            yield i
    finally:
        print("guarded: cleanup")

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
        print("rollback:", e)
        raise e
    finally:
        db.close()

def total(xs: Iterable[int]) -> int:
    """The sum of the values.

    xs: the values.
    returns: their sum.
    """
    var t = 0
    for x in xs:
        t += x
    return t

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
    """Run the examples.

    throws ValueError: a request that fails.
    """
    for x in numbers(3):
        print(x)
    print(list(squares(5)))
    print([w + "!" for w in words("pat has generators")])
    print(list(words("")))
    print(list(halves([1.0, 3.0])))
    for i, w in indexed(["a", "b"]):
        print(i, w)
    print(total(numbers(101)))
    var f = numbers
    print(list(f(2)))
    var g = numbers(2)
    print(g.next(), g.next(), g.next())
    for x in guarded(10):
        if x == 2:
            break
        print("guarded", x)
    print("after the loop")
    try:
        for x in checked([1, 2, -3, 4]):
            print("checked", x)
    except ValueError as e:
        print("error:", e)
    serve("a", false)
    try:
        serve("b", true)
    except ValueError as e:
        print("request failed:", e)
    var dropped = get_db("c")
    print(dropped.next().unwrap().name)
    print("done")
