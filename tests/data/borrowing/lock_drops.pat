"""A value behind a lock, and every value another holds besides its owner
(a guard its lock, a closure its capture, a box's or a channel's second
handle, a task its result, a generator its guard), drops where its last
holder lets go: when both end in one scope, the last bound first, then
the other with the value. The case is the program's first argument;
each prints its lines and its drops, then `main end`."""

from std.args import argv
from std.future import block_on, spawn_local
from std.sync import Arc, Channel, Mutex, RwLock

class Item:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(var self):
        """Say so."""
        print("drop", self.key)

class Holder:
    """A class holding a guard.

    g: the guard.
    """
    g: MutexGuard[Item]

class Both:
    """A class holding a lock's box and its guard.

    a: the box.
    g: the guard.
    """
    a: Arc[Mutex[Item]]
    g: MutexGuard[Item]

def mutex():
    """A mutex and its guard end together."""
    var m = Mutex(Item(1))
    var g = m.lock()
    print("locked", g.get().key)
    print("end")

def rw_read():
    """An RwLock and its read guard."""
    var m = RwLock(Item(2))
    var g = m.read()
    print("read", g.key)
    print("end")

def rw_write():
    """An RwLock and its write guard."""
    var m = RwLock(Item(3))
    var g = m.write()
    g.key = 33
    print("write", g.key)
    print("end")

def arc_mutex():
    """A mutex in an Arc and its guard."""
    var a = Arc(Mutex(Item(4)))
    var g = a.lock()
    print("locked", g.key)
    print("end")

def inner():
    """The guard in an inner block that ends first."""
    var m = Mutex(Item(5))
    if true:
        var g = m.lock()
        print("locked", g.key)
    print("end")

def lock_of(a: Arc[Mutex[Item]]) -> MutexGuard[Item]:
    """Lock and give the guard back.

    a: the box.
    returns: its guard.
    """
    return a.lock()

def returned():
    """A guard returned from a function."""
    var a = Arc(Mutex(Item(6)))
    var g = lock_of(a)
    print("locked", g.key)
    print("end")

def lock_alone() -> MutexGuard[Item]:
    """Make a lock, give only its guard back.

    returns: the guard, the lock's last holder.
    """
    var a = Arc(Mutex(Item(7)))
    return a.lock()

def returned_alone():
    """A guard that alone keeps its lock alive."""
    var g = lock_alone()
    print("locked", g.key)
    print("end")

def stored():
    """A guard stored in a class."""
    var a = Arc(Mutex(Item(8)))
    var h = Holder(a.lock())
    print("held", h.g.key)
    print("end")

def both():
    """A class holding a second handle and the guard."""
    var a = Arc(Mutex(Item(9)))
    var g = a.lock()
    var b = Both(a.clone(), move g)
    print("both", b.g.key)
    print("end")

def both_only():
    """A class alone holding the box and its guard."""
    var a = Arc(Mutex(Item(10)))
    var g = a.lock()
    var b = Both(move a, move g)
    print("both", b.g.key)
    print("end")

def tuple_only():
    """A tuple alone holding the box and its guard."""
    var a = Arc(Mutex(Item(11)))
    var g = a.lock()
    var t = (move a, move g)
    print("tuple", t[1].key)
    print("end")

def list_guard():
    """A guard in a list beside its box."""
    var a = Arc(Mutex(Item(12)))
    var xs = [a.lock()]
    print("in list", xs[0].key)
    print("end")

def relock():
    """A lock held, let go by `del`, by an inner block, held again."""
    var m = Mutex(Item(13))
    var g = m.lock()
    print("first", g.key)
    del g
    if true:
        var h = m.lock()
        print("second", h.key)
    var k = m.lock()
    print("third", k.key)
    print("end")

def with_lock():
    """A guard bound by `with`, then the lock held again."""
    var m = Mutex(Item(14))
    with var g = m.lock():
        print("with", g.get().key)
    var g2 = m.lock()
    print("again", g2.key)
    print("end")

def bump(a: Arc[Mutex[Item]], n: int) -> int:
    """Add to the value under the lock, in a task.

    a: the box.
    n: what is added.
    returns: the new key.
    """
    var g = a.lock()
    g.key = g.key + n
    return g.key

def tasks():
    """A mutex in an Arc shared by tasks, then locked here."""
    var a = Arc(Mutex(Item(15)))
    var ts: list[Task[int]] = []
    for i in range(3):
        ts.append(spawn bump(a.clone(), 100))
    var total = 0
    for t in ts:
        total += t.join()
    var g = a.lock()
    print("total", g.key)
    print("end")

def panic_after():
    """A panic while the guard is held."""
    var m = Mutex(Item(16))
    var g = m.lock()
    print("locked", g.key)
    panic("after the lock")

def raising() throws ValueError:
    """Raise while the guard is held.

    throws ValueError: always.
    """
    var m = Mutex(Item(17))
    var g = m.lock()
    print("locked", g.key)
    raise ValueError("raised")

def caught():
    """A raise while the guard is held, caught outside."""
    try:
        raising()
    except ValueError as e:
        print("caught", e)
    print("end")

def panicker(a: Arc[Mutex[Item]]) -> int:
    """Lock and panic, in a task.

    a: the box.
    returns: never.
    """
    var g = a.lock()
    print("task locked", g.key)
    panic("in the task")
    return 0

def poison():
    """A task panics while it holds the lock."""
    var a = Arc(Mutex(Item(18)))
    var t = spawn panicker(a.clone())
    print("joined", t.join())
    print("end")

def chan():
    """A channel's two handles, an item queued."""
    var c = Channel(0)
    var d = c.clone()
    c.send(Item(19))
    print("queued", d.len())
    print("end")

def arc_clone():
    """An Arc's two handles."""
    var a = Arc(Item(20))
    var b = a.clone()
    print("arc", b.key)
    print("end")

def keys(xs: list[Item]) -> Iterator[int]:
    """The items' keys.

    xs: the items.
    returns: their keys.
    """
    for x in xs:
        yield x.key

def generator():
    """A generator and the list it iterates."""
    var xs = [Item(21)]
    var it = keys(xs)
    print("next", it.next())
    print("end")

def locked_keys(a: Arc[Mutex[Item]]) -> Iterator[int]:
    """Hold a guard across a yield.

    a: the box.
    returns: the key, then 0.
    """
    var g = a.lock()
    yield g.key
    yield 0

def gen_guard():
    """A generator holding a guard, let go at its `yield`."""
    var a = Arc(Mutex(Item(22)))
    var it = locked_keys(a.clone())
    print("next", it.next())
    print("end")

def make(n: int) -> Item:
    """Make an item.

    n: its key.
    returns: the item.
    """
    return Item(n)

def task_result():
    """A task and the result it gave."""
    var t = spawn make(23)
    var r = t.join()
    print("joined", r.key)
    print("end")

def closure():
    """A closure and what it captures."""
    var r = Item(24)
    var f = lambda: r.key
    print("closure", f())
    print("end")

def closure_box():
    """A closure capturing a lock's box, beside a guard."""
    var a = Arc(Mutex(Item(25)))
    var f = lambda: a.lock().key
    print("closure", f())
    var g = a.lock()
    print("guard", g.key)
    print("end")

def closure_guard():
    """A closure capturing a guard."""
    var m = Mutex(Item(26))
    var g = m.lock()
    var f = lambda: g.key
    print("closure", f())
    print("end")

async def made(n: int) -> Item:
    """Make an item, as a future.

    n: its key.
    returns: the item.
    """
    return Item(n)

async def local() -> int:
    """A `spawn_local` handle and the value it gave.

    returns: the key.
    """
    var h = spawn_local(made(27))
    var r = await h
    print("awaited", r.key)
    return r.key

async def awaited_task() -> int:
    """An awaited task and the value it gave.

    returns: the key.
    """
    var t = spawn make(28)
    var r = await t
    print("awaited", r.key)
    return r.key

def main():
    """Run the case the first argument names."""
    var which = argv()[0]
    if which == "mutex":
        mutex()
    elif which == "rw_read":
        rw_read()
    elif which == "rw_write":
        rw_write()
    elif which == "arc_mutex":
        arc_mutex()
    elif which == "inner":
        inner()
    elif which == "returned":
        returned()
    elif which == "returned_alone":
        returned_alone()
    elif which == "stored":
        stored()
    elif which == "both":
        both()
    elif which == "both_only":
        both_only()
    elif which == "tuple_only":
        tuple_only()
    elif which == "list_guard":
        list_guard()
    elif which == "relock":
        relock()
    elif which == "with_lock":
        with_lock()
    elif which == "tasks":
        tasks()
    elif which == "panic_after":
        panic_after()
    elif which == "caught":
        caught()
    elif which == "poison":
        poison()
    elif which == "chan":
        chan()
    elif which == "arc_clone":
        arc_clone()
    elif which == "generator":
        generator()
    elif which == "gen_guard":
        gen_guard()
    elif which == "task_result":
        task_result()
    elif which == "closure":
        closure()
    elif which == "closure_box":
        closure_box()
    elif which == "closure_guard":
        closure_guard()
    elif which == "local":
        print(block_on(local()))
    elif which == "awaited_task":
        print(block_on(awaited_task()))
    print("main end")
