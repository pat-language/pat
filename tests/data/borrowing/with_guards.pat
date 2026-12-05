"""A guard bound by `with` is seen through like one bound by `var`: a
field read, a field written and a method called through it reach the
value behind the lock, for a Mutex and an RwLock's read and write
guards. So does a guard or an Arc used inside `unsafe:`."""

from std.sync import Arc, Mutex, RwLock

class Item:
    """A value behind a lock.

    key: its number.
    """
    key: int

    def twice(self) -> int:
        """Twice the key.

        returns: the key times two.
        """
        return self.key * 2

    def drop(var self):
        """Say so."""
        print("drop", self.key)

def mutex():
    """A Mutex's guard bound by `with`."""
    var m = Mutex(Item(1))
    with var g = m.lock():
        print("mutex", g.key, g.twice())
        g.key = 10
        g.key += 1
        print("mutex set", g.key, g.twice())
    with var g = m.lock():
        print("mutex again", g.key)

def rw():
    """An RwLock's read and write guards bound by `with`."""
    var r = RwLock(Item(2))
    with var g = r.read():
        print("read", g.key, g.twice())
    with var g = r.write():
        g.key = 20
        g.key *= 2
        print("write", g.key, g.twice())
    with var g = r.read():
        print("read again", g.key)

def arc():
    """An Arc of a Mutex locked by `with`."""
    var a = Arc(Mutex(Item(3)))
    with var g = a.lock():
        print("arc", g.key, g.twice())

def in_unsafe():
    """A guard and an Arc seen through inside `unsafe:`."""
    var m = Mutex(Item(4))
    var a = Arc(Item(5))
    unsafe:
        var g = m.lock()
        print("unsafe", g.key, g.twice(), a.key, a.twice())

def main():
    """Each case, then the end."""
    mutex()
    rw()
    arc()
    in_unsafe()
    print("end")
