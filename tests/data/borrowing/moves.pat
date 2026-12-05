"""A value moved without `move` is dropped when its new owner lets go, as with `move`."""

from std.sync import Arc
from std.task import Channel

class Item:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("  drop", self.key)

    def consume(own self):
        """Take the receiver and let it go."""
        print("  consume", self.key)

class Box:
    """A holder of one item.

    it: the item.
    """
    it: Item

class Wrap:
    """A holder without a drop of its own, taken apart by a match.

    it: the item.
    """
    it: Item

    def open(own self) -> Item:
        """Take the item out.

        returns: the item.
        """
        match move self:
            case Wrap(it):
                return it

def take(xs: own list[Item]):
    """A list taken by value and let go.

    xs: the list.
    """
    print("  in take", len(xs))

def take1(x: own Item):
    """One item taken by value and let go.

    x: the item.
    """
    print("  in take1", x.key)

def show(xs: list[Item]) -> int:
    """A borrowed list read.

    xs: the list.
    returns: its length.
    """
    return len(xs)

def show1(x: Item) -> int:
    """A borrowed item read.

    x: the item.
    returns: its key.
    """
    return x.key

def show_all(xs: list[Item]) -> int:
    """A borrowed list's elements read in a loop.

    xs: the list.
    returns: the sum of their keys.
    """
    var n = 0
    for x in xs:
        n += show1(x)
    return n

def put(xs: var list[Item], y: own Item):
    """An owned parameter stored in the caller's list.

    xs: the caller's list.
    y: the item.
    """
    xs.append(y)

def replace(slot: var Item, y: own Item):
    """An owned parameter stored in the caller's place.

    slot: the caller's place.
    y: the new item.
    """
    slot = y

def take_raise(x: own Item) throws ValueError:
    """Take an item, then raise.

    x: the item.
    throws ValueError: always.
    """
    print("  in take_raise", x.key)
    raise ValueError("no")

def total(xs: own list[Item]) -> int:
    """A task's work over a list it owns.

    xs: the list.
    returns: the sum of the keys.
    """
    var n = 0
    for x in xs:
        n += x.key
    return n

def keys(xs: own list[Item]) -> Iterator[int]:
    """A generator over a list it owns.

    xs: the list.
    returns: each key.
    """
    for x in xs:
        yield x.key

def boxed(n: int) -> Iterator[Box]:
    """A generator whose body moves a local into what it yields.

    n: how many.
    returns: each box.
    """
    for i in range(n):
        y = Item(70 + i)
        yield Box(y)

def give(n: int) -> Item:
    """A named item returned.

    n: its key.
    returns: the item.
    """
    y = Item(n)
    return y

TOP = Item(80)
take1(TOP)
print("top: after take1")

def d1():
    """A named list given to an own parameter."""
    var ys = [Item(1)]
    take(ys)
    print("d1: after take")

def d2():
    """The same with the move written."""
    var ys = [Item(2)]
    take(move ys)
    print("d2: after take")

def d3():
    """A named item given to an own parameter."""
    y = Item(3)
    take1(y)
    print("d3: after take1")

def e1():
    """A named list given to an Arc, the Arc deleted."""
    var ys = [Item(4)]
    var arc = Arc(ys)
    del arc
    print("e1: after del arc")

def e2():
    """The same with the move written."""
    var ys = [Item(5)]
    var arc = Arc(move ys)
    del arc
    print("e2: after del arc")

def f1():
    """A named item stored in a list, the list deleted."""
    y = Item(6)
    var xs = [Item(60)]
    xs.append(y)
    del xs
    print("f1: after del xs")

def f2():
    """A named item given to a constructor, the holder deleted."""
    y = Item(7)
    var b = Box(y)
    del b
    print("f2: after del b")

def f3():
    """A named item moved to another name, that one deleted."""
    y = Item(8)
    z = move y
    del z
    print("f3: after del z")

def borrowed_param():
    """A list lent to functions that read it, then given away."""
    var ys = [Item(10), Item(11)]
    print("borrowed_param: read", show(ys), show_all(ys))
    take(ys)
    print("borrowed_param: after take")

def alias():
    """A shared borrow of a local, then the local given away."""
    y = Item(12)
    x = y
    print("alias: read", show1(x))
    take1(y)
    print("alias: after take1")

def field_alias():
    """A shared borrow of a field, then the holder deleted."""
    var b = Box(Item(13))
    x = b.it
    print("field_alias: read", show1(x))
    del b
    print("field_alias: after del b")

def case_binding():
    """A case binding of a named option, read."""
    o = Some(Item(14))
    match o:
        case Some(v):
            print("case_binding: read", show1(v))
        case None:
            print("case_binding: none")
    print("case_binding: end")

def var_param_store():
    """An owned parameter stored through a var parameter."""
    var xs = [Item(16)]
    y = Item(17)
    put(xs, y)
    print("var_param_store: after put", len(xs))
    del xs
    print("var_param_store: after del xs")

def var_param_assign():
    """An owned parameter assigned to a var parameter's place."""
    var slot = Item(18)
    y = Item(19)
    replace(slot, y)
    print("var_param_assign: after replace", slot.key)
    del slot
    print("var_param_assign: after del slot")

def one_path(c: bool):
    """A move on one path only.

    c: whether to move.
    """
    var ys = [Item(20)]
    if c:
        take(ys)
    print("one_path: after if", c)

def loop_rebinds():
    """A move in a loop whose body binds the name again."""
    var y = Item(21)
    for i in range(2):
        take1(y)
        y = Item(22 + i)
    print("loop_rebinds: after loop")

def propagates() throws ValueError:
    """A move to a raising callee, the error propagated.

    throws ValueError: always.
    """
    y = Item(50)
    take_raise(y)
    print("propagates: not reached")

def raised_in_callee():
    """A callee that raises after taking an own argument."""
    y = Item(24)
    try:
        take_raise(y)
    except ValueError:
        print("raised_in_callee: caught")
    print("raised_in_callee: end")

def moved_in_try():
    """A move to another name inside a try body."""
    y = Item(51)
    try:
        z = move y
        print("moved_in_try: moved", z.key)
    except ValueError:
        print("moved_in_try: caught")
    print("moved_in_try: end")

def own_self():
    """A named binding given to an own self method."""
    y = Item(26)
    y.consume()
    print("own_self: after consume")

def match_move_self():
    """A named binding given to a method that matches `move self`."""
    w = Wrap(Item(27))
    var it = w.open()
    print("match_move_self: opened", it.key)
    del it
    print("match_move_self: after del")

def lambda_capture():
    """A lambda's capture, then the local given away."""
    y = Item(28)
    f = lambda: y.key
    print("lambda_capture: call", f())
    take1(y)
    print("lambda_capture: after take1")

def spawn_own():
    """A named list given to a spawned own parameter."""
    var ys = [Item(29)]
    var t = spawn total(ys)
    print("spawn_own: joined", t.join())
    print("spawn_own: after join")

def spawn_own_move():
    """The same with the move written."""
    var ys = [Item(30)]
    var t = spawn total(move ys)
    print("spawn_own_move: joined", t.join())
    print("spawn_own_move: after join")

def generator_own():
    """A named list given to a generator's own parameter."""
    var ys = [Item(31), Item(32)]
    for k in keys(ys):
        print("generator_own: key", k)
    print("generator_own: after loop")

def generator_body():
    """A generator whose body moves its locals, inlined in the loop."""
    for b in boxed(2):
        print("generator_body: box", b.it.key)
    print("generator_body: after loop")

def moved_to_name():
    """A shared borrow, then the local moved to another name and deleted."""
    y = Item(52)
    x = y
    print("moved_to_name: read", show1(x))
    z = move y
    del z
    print("moved_to_name: after del z")

def returned():
    """A named local returned."""
    var r = give(33)
    del r
    print("returned: after del")

def list_literal():
    """Named items in a list literal."""
    a = Item(34)
    b = Item(35)
    var xs = [a, b]
    del xs
    print("list_literal: after del")

def tuple_literal():
    """Named items in a tuple literal."""
    a = Item(36)
    b = Item(37)
    var t = (a, b)
    del t
    print("tuple_literal: after del")

def dict_literal():
    """A named item in a dict literal."""
    a = Item(38)
    var d = {1: a}
    del d
    print("dict_literal: after del")

def some():
    """A named item given to Some."""
    a = Item(39)
    var o = Some(a)
    del o
    print("some: after del")

def dict_store():
    """A named item stored by key."""
    a = Item(40)
    var d: dict[int, Item] = {}
    d[1] = a
    del d
    print("dict_store: after del")

def field_store():
    """A named item stored in a field."""
    a = Item(41)
    var p = Box(Item(42))
    p.it = a
    del p
    print("field_store: after del")

def index_store():
    """A named item stored by index."""
    a = Item(43)
    var xs = [Item(44)]
    xs[0] = a
    del xs
    print("index_store: after del")

def extended():
    """A named list's elements moved onto another."""
    var ys = [Item(45)]
    var xs = [Item(46)]
    xs.extend(ys)
    print("extended: after extend", len(xs))
    del xs
    print("extended: after del")

def inserted():
    """A named item inserted."""
    a = Item(47)
    var xs = [Item(48)]
    xs.insert(0, a)
    del xs
    print("inserted: after del")

def sent():
    """A named item sent on a channel and received."""
    var c: Channel[Item] = Channel(2)
    a = Item(49)
    c.send(a)
    print("sent: after send")
    var got = c.recv()
    print("sent: received", got.unwrap().key)
    print("sent: end")

def main():
    """Run them."""
    d1()
    print("d1 returned")
    d2()
    print("d2 returned")
    d3()
    print("d3 returned")
    e1()
    print("e1 returned")
    e2()
    print("e2 returned")
    f1()
    print("f1 returned")
    f2()
    print("f2 returned")
    f3()
    print("f3 returned")
    borrowed_param()
    alias()
    field_alias()
    case_binding()
    var_param_store()
    var_param_assign()
    one_path(true)
    one_path(false)
    loop_rebinds()
    try:
        propagates()
    except ValueError:
        print("propagates: caught")
    raised_in_callee()
    moved_in_try()
    own_self()
    match_move_self()
    lambda_capture()
    spawn_own()
    spawn_own_move()
    generator_own()
    generator_body()
    moved_to_name()
    returned()
    list_literal()
    tuple_literal()
    dict_literal()
    some()
    dict_store()
    field_store()
    index_store()
    extended()
    inserted()
    sent()
    print("main: top", TOP.key)
    print("main: end")
