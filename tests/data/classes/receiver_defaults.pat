"""Default and keyword arguments of a method, through every receiver."""

from std.sync import Arc, Mutex, Rc, RwLock

trait Scaled:
    """Types that scale a value."""
    def scale(self, a: int, by: int = 2, plus: int = 0) -> int

class S:
    """A value with methods taking defaults.

    k: a field.
    """

    k: int

    def f(var self, a: int, seg: int = 0, bits: int = 32) -> int:
        """A mutating method with defaults.

        a: a value.
        seg: a segment.
        bits: a width.
        returns: the arguments combined.
        """
        self.k += 1
        return a * 10000 + seg * 100 + bits

    def g(self, a: int, seg: int = 0, bits: int = 32) -> int:
        """A reading method with defaults.

        a: a value.
        seg: a segment.
        bits: a width.
        returns: the arguments combined with the field.
        """
        return self.k * 1000000 + a * 10000 + seg * 100 + bits

    @trait(Scaled)
    def scale(self, a: int, by: int = 2, plus: int = 0) -> int:
        """Scale a value.

        a: the value.
        by: the factor.
        plus: an offset.
        returns: a * by + plus.
        """
        return a * by + plus

class Holder[T: Scaled]:
    """A generic class whose field's type is a bounded type parameter.

    x: the value.
    """

    x: T

    def run(self) -> str:
        """Call the field's method.

        returns: the calls' results.
        """
        return f"{self.x.scale(7)} {self.x.scale(7, plus = 1)} {self.x.scale(7, 3, 1)}"

def apply(f: fn(int, int, int) -> int) -> int:
    """Call a function value.

    f: the function.
    returns: its result.
    """
    return f(5, 3, 16)

def through_var(s: var S) -> str:
    """A borrowed `var` receiver.

    s: the value.
    returns: the calls' results.
    """
    return f"{s.f(5)} {s.f(5, 3)} {s.f(5, bits = 8)} {s.f(5, 3, 16)}"

def through_ref(s: S) -> str:
    """A shared borrowed receiver.

    s: the value.
    returns: the calls' results.
    """
    return f"{s.g(5)} {s.g(5, bits = 8)} {s.g(5, 3, 16)}"

def through_bound[T: Scaled](x: T) -> str:
    """A receiver whose type is a bounded type parameter.

    x: the value.
    returns: the calls' results.
    """
    return f"{x.scale(7)} {x.scale(7, 3)} {x.scale(7, plus = 1)} {x.scale(7, 3, 1)}"

def main():
    """Run."""
    var m = Mutex(S(1))
    var g = m.lock()
    print("mutex", g.f(5), g.f(5, 3), g.f(5, bits = 8), g.f(5, seg = 4, bits = 8), g.f(5, 3, 16), g.g(6))
    del g
    var rw = RwLock(S(2))
    var r = rw.read()
    print("read", r.g(5), r.g(5, 3), r.g(5, bits = 8), r.g(5, 3, 16))
    del r
    var w = rw.write()
    print("write", w.f(5), w.f(5, 3), w.f(5, bits = 8), w.f(5, 3, 16), w.g(6))
    del w
    var a = Arc(S(3))
    print("arc", a.g(5), a.g(5, 3), a.g(5, bits = 8), a.g(5, 3, 16), a.scale(7), a.scale(7, plus = 1))
    var rc = Rc(S(4))
    print("rc", rc.g(5), rc.g(5, 3), rc.g(5, bits = 8), rc.g(5, 3, 16))
    var am = Arc(Mutex(S(5)))
    var ag = am.lock()
    print("arc mutex", ag.f(5), ag.f(5, bits = 8), ag.g(6, seg = 1))
    del ag
    var rm = Rc(Mutex(S(8)))
    var rg = rm.lock()
    var gv = rg.g
    print("guard value", gv(5, 3, 16), apply(rg.g), rg.get().k, rg.g(5, bits = 1))
    del gv
    del rg
    var s = S(6)
    print("var", through_var(s), s.k)
    print("ref", through_ref(s))
    print("bound", through_bound(s))
    print("field", Holder(S(9)).run())
    var fv = s.g
    print("value", fv(5, 3, 16))
