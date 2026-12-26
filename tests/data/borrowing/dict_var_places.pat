"""Where a dict's element given to a `var` parameter may be, how the callee
is reached, and the value replaced: dropped once."""

class Res:
    """Says when it goes.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say so."""
        print("drop", self.n)

    def renew(var self):
        """Give a new value."""
        self = Res(self.n + 1)

    def renew_or_raise(var self, bad: bool) -> int throws ValueError:
        """Give a new value, then maybe raise.

        bad: raise.
        returns: the number.
        throws ValueError: asked for.
        """
        self = Res(self.n + 10)
        if bad:
            raise ValueError("bad")
        return self.n

class Holder:
    """Has dicts.

    d: numbers.
    r: resources.
    """
    d: dict[str, int]
    r: dict[int, Res]

    def bump(var self, k: str):
        """Change one.

        k: its key.
        """
        nine(self.d[k])
        self.r[1].renew()

var G = {"g": 1}

def nine(x: var int):
    """Set.

    x: place.
    """
    x = 9

def look(x: var int):
    """Leave it.

    x: place.
    """
    if x == 100:
        x = 0

def seto(x: var Option[int]):
    """Set.

    x: place.
    """
    x = Some(99)

def setr(x: var Res):
    """Set.

    x: place.
    """
    x = Res(2)

def raises(x: var int, s: var str) -> int throws ValueError:
    """Set, then raise.

    x: place.
    s: place.
    returns: never.
    throws ValueError: always.
    """
    x = 77
    s = "raised"
    raise ValueError("no")

def two(x: var int, y: var int):
    """Set both.

    x: place.
    y: place.
    """
    x += 1
    y += 10

def rekey(x: var int, k: var str):
    """Set the element, and the name of its key.

    x: place.
    k: place.
    """
    k = "other" + k
    x = 5

def apply(f: fn(var int) -> none, x: var int):
    """Call f.

    f: the function.
    x: place.
    """
    f(x)

def key(n: int) -> str:
    """A key.

    n: its number.
    returns: it.
    """
    return f"k{n}"

def give(x: var Option[Res], n: int):
    """Set, for a positive number.

    x: place.
    n: the number.
    """
    if n > 0:
        x = Some(Res(n))

def boom() -> int throws ValueError:
    """Raise.

    returns: never.
    throws ValueError: always.
    """
    raise ValueError("boom")

def through(d: var dict[str, int]):
    """A parameter's element.

    d: the dict.
    """
    nine(d["p"])

def places():
    """Nested places."""
    var a = {"k": [1, 2]}
    nine(a["k"][0])
    print("list in dict", a)
    var b = [{"k": 1}]
    nine(b[0]["k"])
    print("dict in list", b)
    var c = {"x": {"y": 1}}
    nine(c["x"]["y"])
    print("dict in dict", c)
    var h = Holder({"k": 1}, {1: Res(20)})
    nine(h.d["k"])
    print("field", h.d)
    h.d["k"] = 1
    h.bump("k")
    print("self's field", h.d, h.r[1].n)
    var hs = {"h": Holder({"k": 1}, {1: Res(30)})}
    nine(hs["h"].d["k"])
    print("field of an element", hs["h"].d)
    nine(G["g"])
    print("global", G)
    var p = {"p": 1}
    through(p)
    print("parameter", p)
    var t = {"a": 1}
    two(t["a"], p["p"])
    print("two", t, p)

def calls():
    """The callee by a name, a value, a closure."""
    var d = {"k1": 1, "k2": 1, "k3": 1}
    nine(d[key(1)])
    g = nine
    g(d[key(2)])
    apply(nine, d[key(3)])
    print("values", d)
    var o: dict[str, Option[int]] = {"k1": Some(3)}
    f = seto
    f(o[key(1)])
    print("option", o["k1"])
    look(d["k1"])
    print("left alone", d)
    var k = "k" + str(1)
    rekey(d[k], k)
    print("key renamed", d, k)

def drops():
    """The value replaced goes once."""
    var d = {1: Res(1)}
    setr(d[1])
    print("set", d[1].n)
    d[1].renew()
    print("renewed", d[1].n)
    try:
        print(d[1].renew_or_raise(false))
        print(d[1].renew_or_raise(true))
    except ValueError as e:
        print("caught", e)
    print("after", d[1].n)

def drops_in_options():
    """An option of a resource, and an argument after it that raises."""
    var d = {1: Some(Res(1))}
    var xs = [Some(Res(40))]
    give(d[1], 0)
    print("same")
    give(d[1], 5)
    print("five")
    for _ in range(2):
        try:
            give(d[1], boom())
        except ValueError as e:
            print("caught", e)
        try:
            give(xs[0], boom())
        except ValueError as e:
            print("caught", e)
    print("options end")

def raising():
    """A raise keeps what was written."""
    var d = {"k": 1}
    var s = {1: "a"}
    try:
        print(raises(d["k"], s[1]))
    except ValueError as e:
        print("raised", e, d, s)

def main():
    """Run."""
    places()
    calls()
    drops()
    drops_in_options()
    raising()
    print("end")
