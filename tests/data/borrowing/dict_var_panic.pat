"""A dict's element given to a `var` parameter when the call panics: a missing
key, a function and a method that panic after giving a new value. Each value
goes once."""

class Res:
    """Says when it goes.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say so."""
        print("drop", self.n)

    def bad(var self):
        """Give a new value, then panic."""
        self = Res(5)
        panic("bad")

class Holder:
    """Has a dict.

    d: the dict.
    """
    d: dict[str, Res]

def setr(x: var Res):
    """Set, then panic.

    x: place.
    """
    x = Res(9)
    panic("stop")

def seto(x: var Option[Res]):
    """Set, then panic.

    x: place.
    """
    x = Some(Res(8))
    panic("option")

def main():
    """The case named by the argument."""
    match argv()[0]:
        case "missing":
            var d = {"a": Res(1)}
            setr(d["b"])
        case "function":
            var d = {"a": Res(1)}
            setr(d["a"])
        case "field":
            var h = Holder({"a": Res(1)})
            setr(h.d["a"])
        case "method":
            var d = {"a": Res(1)}
            d["a"].bad()
        case _:
            var d = {"a": Some(Res(1))}
            seto(d["a"])
