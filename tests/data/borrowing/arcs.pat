"""When an Arc's or an Rc's last handle lets go, the value it holds is dropped."""

from std.sync import Arc, Mutex, Rc
from std.task import Channel

class Item:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("  drop", self.key)

class Holder:
    """A class with an Arc field.

    shared: the Arc.
    """
    shared: Arc[Item]

def scope_end():
    """An Arc of a list literal, kept to its scope's end."""
    var arc = Arc([Item(1)])
    print("scope_end: end")

def one_value():
    """An Arc of one value, deleted."""
    var arc = Arc(Item(2))
    del arc
    print("one_value: after del")

def cloned():
    """An Arc cloned, both handles deleted."""
    var arc = Arc([Item(3)])
    var other = arc.clone()
    del arc
    print("cloned: after del arc")
    del other
    print("cloned: after del other")

def rc_cloned():
    """An Rc cloned, both handles deleted."""
    var rc = Rc(Item(4))
    var other = rc.clone()
    del rc
    print("rc_cloned: after del rc")
    del other
    print("rc_cloned: after del other")

def locked():
    """An Arc of a Mutex of an item: the value outlives the Arc while a guard is live."""
    var arc = Arc(Mutex(Item(5)))
    var g = arc.lock()
    print("locked: key", g.key)
    del arc
    print("locked: after del arc, guard live")
    del g
    print("locked: after del guard")

def in_list():
    """An Arc held in a list."""
    var xs = [Arc(Item(6))]
    del xs
    print("in_list: after del")

def in_field():
    """An Arc held in a class field."""
    var h = Holder(Arc(Item(7)))
    del h
    print("in_field: after del")

def moved_in():
    """A list moved into an Arc."""
    var ys = [Item(8)]
    var arc = Arc(move ys)
    del arc
    print("moved_in: after del")

def hold(a: own Arc[Item], go: Channel[int]) -> int:
    """A task that holds an Arc handle until told to go.

    a: the handle.
    go: the signal, sent once the spawner's handle is gone.
    returns: the key.
    """
    go.recv()
    return a.key

def task_holds():
    """The last handle is a task's: it goes when the task's call ends."""
    var arc = Arc(Item(9))
    var mine = arc.clone()
    var go: Channel[int] = Channel(1)
    var t = spawn hold(move mine, go)
    del arc
    print("task_holds: after del arc")
    go.send(1)
    print("task_holds: joined", t.join())
    print("task_holds: end")

def chan_holds():
    """A handle in a channel no one reads goes with the channel."""
    var c: Channel[Arc[Item]] = Channel(4)
    var arc = Arc(Item(10))
    c.send(arc.clone())
    del arc
    print("chan_holds: after del arc")
    del c
    print("chan_holds: after del c")

def main():
    """Run them."""
    scope_end()
    print("scope_end returned")
    one_value()
    cloned()
    rc_cloned()
    locked()
    in_list()
    in_field()
    moved_in()
    task_holds()
    chan_holds()
    print("main: end")
