"""Methods a build leaves out and methods it keeps: a method no
attribute names is not compiled; one the runtime calls by name (an
iterator's `next`, `drop`, Display's `fmt`, an error's `message`) or
one a kept method calls is."""

class Tally:
    """A running total.

    n: the total.
    """
    n: int

    def add(var self, k: int):
        """Add k.

        k: the amount.
        """
        self.n += self.scaled(k)

    def scaled(self, k: int) -> int:
        """k as the total counts it (reached from add only).

        k: the amount.
        returns: k.
        """
        return k

    def unused(self) -> int:
        """Called by nothing.

        returns: twice the total.
        """
        return self.unused_too() * 2

    def unused_too(self) -> int:
        """Called by unused only.

        returns: the total.
        """
        return self.n

    @trait(Display)
    def fmt(self) -> str:
        """The total as text.

        returns: it.
        """
        return f"Tally({self.n})"

class Countdown:
    """The numbers from a start down to 1.

    left: the next number, 0 when done.
    """
    left: int

    def next(var self) -> Option[int]:
        """The next number.

        returns: it, None after 1.
        """
        if self.left == 0:
            return None
        self.left -= 1
        return Some(self.left + 1)

class Res:
    """A resource that says when it is dropped.

    name: what it is called.
    """
    name: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.name}")

class Oops:
    """An error.

    msg: what went wrong.
    """
    msg: str

    @trait(Error)
    def message(self) -> str:
        """The error message.

        returns: the text.
        """
        return self.msg

def total(xs: Iterable[int]) -> int:
    """Sum.

    xs: the values.
    returns: the sum.
    """
    var t = 0
    for x in xs:
        t += x
    return t

def fail() throws Oops:
    """Raise.

    throws Oops: always.
    """
    raise Oops("it failed")

def main():
    """Use each class."""
    var t = Tally(0)
    t.add(3)
    t.add(4)
    print(t)
    print(total(Countdown(4)))
    if true:
        var r = Res("a")
        print(r.name)
    try:
        fail()
    except Oops as e:
        print(e)
