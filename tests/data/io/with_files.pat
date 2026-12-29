"""The end of a `with` on a file whose close fails."""

from std.process import pipe, fdopen, close_fd

class Named:
    """A class with a close method: `with` drops it.

    name: its name.
    """
    name: str

    def close(self):
        """Not called."""
        print("close", self.name)

    def drop(own self):
        """At the end of its life."""
        print("drop", self.name)

class Box[T]:
    """Holds one.

    v: what it holds.
    """
    v: T

    def close(self):
        """Not called."""
        print("close")

    def drop(own self):
        """End."""
        print("drop box")

def hold[T](x: own T):
    """Any value.

    x: the value.
    """
    with y = move x:
        print("held")

def lost() -> File throws IoError:
    """A file whose descriptor is closed under it: its close fails.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    var f = open("/dev/null")?
    close_fd(f.fileno())?
    return f

def normal() throws IoError:
    """The end of the block.

    throws IoError: the file's close failed.
    """
    with f = lost():
        print("in normal")
    print("not here")

def returns() -> str throws IoError:
    """The value first, then the close.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with var f = lost():
        return note("value")
    return "never"

def note(s: str) -> str:
    """Say it.

    s: the text.
    returns: the value computed in the block.
    """
    print("computed", s)
    return s

def exits(how: str) -> int throws IoError:
    """A break or a continue.

    how: the exit taken.
    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    var n = 0
    for i in range(3):
        n += 1
        with a = Named(f"n{i}"), f = lost():
            if how == "break":
                break
            if how == "continue":
                continue
    return n

def own_error() throws IoError, ValueError:
    """The block's error goes on.

    throws IoError: the file's close failed.
    throws ValueError: the block's own error.
    """
    with f = lost():
        raise ValueError("the block's")

def good(i: int) -> File throws IoError:
    """A file that closes.

    i: which one.
    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    return open("/dev/null")?

def several() throws IoError:
    """Closed in reverse order, the first error raised, each one closed.

    throws IoError: the file's close failed.
    """
    var fd = -1
    try:
        with a = good(1), b = lost(), c = good(2), d = lost():
            fd = a.fileno()
            print("several")
    except IoError as e:
        print(e)
        print(close_fd(fd).is_err())

def by_hand() throws IoError:
    """Closed in the block: nothing more.

    throws IoError: the file's close failed.
    """
    with var f = lost():
        print(f.close())
        print(f.close())
    print("after by hand")

def keep(f: own File) -> int:
    """Takes it.

    f: the file.
    returns: the value computed in the block.
    """
    return 1

def moved() throws IoError:
    """Moved out, deleted.

    throws IoError: the file's close failed.
    """
    with f = lost():
        print(keep(move f))
    with f = lost():
        del f
    print("after moved")

def maybe(c: bool) throws IoError:
    """Moved on one path.

    c: whether it is moved.
    throws IoError: the file's close failed.
    """
    with f = lost():
        if c:
            print(keep(move f))
    print("maybe", c)

def given() -> File throws IoError:
    """The file itself returned: it stays open.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with f = open("/dev/null")?:
        return move f

def nested() -> int:
    """In a try: the handler takes the close's error, whatever exit had begun.

    returns: the value computed in the block.
    """
    var n = 0
    try:
        with f = lost():
            return 1
    except IoError as e:
        print("handler", e)
    finally:
        print("finally")
    while n < 3:
        n += 1
        try:
            with f = lost():
                break
        except IoError as e:
            print("loop handler", n)
    try:
        with f = lost():
            return 2
    except IoError as e:
        return 3
    return 4

def around() -> int throws IoError:
    """A try inside the with: its return closes the file.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with f = lost():
        try:
            return note2(5)
        except ValueError as e:
            return 6
        finally:
            print("inner finally")
    return 7

def note2(n: int) -> int throws ValueError:
    """Say it.

    n: the number.
    returns: the value computed in the block.
    throws ValueError: the block's own error.
    """
    print("computed", n)
    return n

async def later() -> str throws IoError:
    """An async function.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with f = lost():
        return "later"

def shadow() throws IoError:
    """Another binding of the name inside.

    throws IoError: the file's close failed.
    """
    with f = lost():
        if true:
            var k = 3
            print(k)
            return

def opened() throws IoError:
    """A file already open.

    throws IoError: the file's close failed.
    """
    var g = lost()
    with f = move g:
        print("opened")

def floats() -> float throws IoError:
    """An int in a float function.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with f = open("/dev/null")?:
        var n = 2
        return n + 0.5

def opt(i: int) -> Option[str] throws IoError:
    """An optional.

    i: which one.
    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with f = open("/dev/null")?:
        if i == 0:
            return None
        return Some("some")

def lists() -> list[str] throws IoError:
    """A list bound in the block.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    with f = open("/dev/null")?:
        var xs = ["a", "b"]
        return xs

def discarded() throws IoError:
    """A file no name keeps.

    throws IoError: the file's close failed.
    """
    with _ = lost():
        print("discarded")

def stdin_open() throws IoError:
    """Standard input stays open.

    throws IoError: the file's close failed.
    """
    with f = stdin():
        print(f.read_line())
    print(stdin().read_line())

async def main() throws IoError:
    """Each case.

    throws IoError: the file's close failed.
    """
    try:
        normal()
    except IoError as e:
        print(e)
    try:
        print(returns())
    except IoError as e:
        print(e)
    for how in ["break", "continue"]:
        try:
            print(exits(how))
        except IoError as e:
            print(how, e)
    try:
        own_error()
    except ValueError as e:
        print("value", e)
    except IoError as e:
        print("io", e)
    try:
        several()
        by_hand()
        moved()
        maybe(true)
        maybe(false)
    except IoError as e:
        print("maybe", e)
    print(given().read())
    print(nested())
    try:
        print(around())
    except IoError as e:
        print("around", e)
    try:
        shadow()
    except IoError as e:
        print("shadow", e)
    try:
        opened()
    except IoError as e:
        print("opened", e)
    hold(Box(1))
    hold(lost())
    try:
        print(await later())
    except IoError as e:
        print("async", e)
    try:
        print(floats(), opt(0), opt(1), lists())
        stdin_open()
        discarded()
    except IoError as e:
        print("discarded", e)
