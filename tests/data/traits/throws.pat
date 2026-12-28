"""A trait's method that raises, called through a bound: the error is
caught or declared where the call is, and reaches an `except` in every
mode (tests/pat_cli.rs)."""

from std.future import block_on

class Bad:
    """An error.

    n: which one.
    """
    n: int

    @trait(Error)
    def message(self) -> str:
        """The error's text.

        returns: the text.
        """
        return f"bad {self.n}"

trait Source:
    """What gives numbers, or fails."""
    def get(self, n: int) -> int throws Bad
    def share(self, n: int) -> int throws Bad

trait Maker:
    """A type made from nothing, or not at all."""
    def make() -> Self throws Bad

class Shelf:
    """A source with an end.

    size: how many numbers it has.
    """
    size: int

    @trait(Source)
    def get(self, n: int) -> int throws Bad:
        """The number at n.

        n: its place.
        returns: the number.
        throws Bad: past the end.
        """
        if n >= self.size:
            raise Bad(n)
        return n * 10

    @trait(Source)
    def share(self, n: int) -> int throws Bad:
        """A share of the size.

        n: the parts.
        returns: the share.
        throws Bad: for no parts.
        """
        if n == 0:
            raise Bad(0)
        return self.size // n

class Pair[S: Source]:
    """Two sources in a structure.

    a: the first.
    b: the second.
    """
    a: S
    b: S

    def sum(self, n: int) -> int throws Bad:
        """Both numbers at n.

        n: their place.
        returns: their sum.
        throws Bad: past either's end.
        """
        return self.a.get(n) + self.b.get(n)

class Empty:
    """A type that cannot be made.

    n: nothing of use.
    """
    n: int

    @trait(Maker)
    @staticmethod
    def make() -> Empty throws Bad:
        """Fails.

        returns: nothing.
        throws Bad: always.
        """
        raise Bad(7)

def made[M: Maker](like: M) -> M throws Bad:
    """Another value of the type.

    like: a value of it.
    returns: the value.
    throws Bad: the type's.
    """
    return M.make()

class Steps:
    """An iterator that fails.

    left: the numbers it gives first.
    """
    left: int

    def next(var self) -> Option[int] throws Bad:
        """The next number.

        returns: the number.
        throws Bad: when none is left.
        """
        if self.left == 0:
            raise Bad(-1)
        self.left -= 1
        return Some(self.left)

def declared[S: Source](s: S, n: int) -> int throws Bad:
    """The error goes on to the caller.

    s: the source.
    n: the place.
    returns: the number.
    throws Bad: the source's.
    """
    return s.get(n) + s.share(n)

def caught[S: Source](s: S, n: int) -> int:
    """The error stops here.

    s: the source.
    n: the place.
    returns: the number, or the error's place below zero.
    """
    try:
        return s.get(n)
    except Bad as e:
        return -e.n

def tried[S: Source](s: S) -> list[int]:
    """The numbers there are.

    s: the source.
    returns: the numbers, 0 for none.
    """
    return [try s.get(i) except 0 for i in range(4)]

async def later[S: Source](s: S, n: int) -> int throws Bad:
    """The number, from a future.

    s: the source.
    n: the place.
    returns: the number.
    throws Bad: the source's.
    """
    return s.get(n)

async def wait(n: int) -> str:
    """A future's error, caught.

    n: the place.
    returns: what came.
    """
    try:
        return str(await later(Shelf(3), n))
    except Bad as e:
        return e.message()

def main():
    """Every call, with and without its error."""
    s = Shelf(3)
    for n in [0, 1, 5]:
        try:
            print(declared(s, n))
        except Bad as e:
            print("declared:", e.message())
        try:
            print(Pair(Shelf(3), Shelf(2)).sum(n + 1))
        except Bad as e:
            print("pair:", e.message())
        print(caught(s, n))
        print(block_on(wait(n)))
    print(tried(s))
    try:
        print(made(Empty(1)).n)
    except Bad as e:
        print("made:", e.message())
    try:
        for i in Steps(2):
            print("step", i)
    except Bad as e:
        print("steps:", e.message())
    try:
        print([i for i in Steps(1)])
    except Bad as e:
        print("list:", e.message())
