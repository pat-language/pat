"""A panic runs the `drop` of every value in scope that can run one,
whatever holds it: the value itself, a list, a dict's values, a tuple, an
`Option`, a class's field, an enum's payload, a lambda's capture, a `move
lambda`'s, an `Arc`, beside a lock's guard, an `own` parameter, a
generic function's `T`, a generator's body, a task's body, a recursive
type. Plain values (numbers, strings, lists of them, a class of them)
sit beside each and drop nothing. Several in one function drop the last
bound first, innermost scope first; a scope that ended before the panic
dropped its values then and not again. The case is the program's first
argument; each prints its drops once, in the interpreter's order, then
panics."""

from std.args import argv
from std.sync import Arc, Mutex

class Res:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("drop", self.key)

class Holder:
    """A class without a `drop` holding one that has one.

    res: the held value.
    n: a plain field.
    """
    res: Res
    n: int

class Plain:
    """A class of plain fields.

    n: a number.
    s: a string.
    """
    n: int
    s: str

class Node:
    """A tree of plain values: its type holds itself.

    n: the value.
    kids: the children.
    """
    n: int
    kids: list[Node]

class Tree:
    """A tree whose nodes can hold a value with a `drop`.

    res: the held value, or none.
    kids: the children.
    """
    res: Option[Res]
    kids: list[Tree]

enum Cell:
    """A cell that may hold a value with a `drop`.

    Full: the value.
    Empty: nothing.
    """
    Full(Res)
    Empty

enum Mark:
    """A mark of plain values.

    Dot: a number.
    Blank: nothing.
    """
    Dot(int)
    Blank

def plain_kinds(why: str) -> int:
    """Plain values of every holder's kind: none can run a `drop`.

    why: the case.
    returns: a length.
    """
    var xs: list[int] = [1, 2]
    var s = "plain " + why
    var d = {"a": [1.5]}
    var t = (1, "a", [Plain(1, "p")])
    var o: Option[str] = Some(s)
    var n = Node(1, [Node(2, [])])
    var a = Arc([3])
    var m = Mutex("m")
    var e = Dot(3)
    for x in xs:
        var y = Plain(x, s)
    return (
        len(xs)
        + len(s)
        - len(d)
        - len(t)
        - len(n.kids)
        - len(a)
        - len(o.unwrap())
        + len(s)
        - len(m.lock().get())
        + 1
    )

def boom(why: str):
    """Panic, plain values in scope.

    why: the case.
    """
    var k = plain_kinds(why)
    var xs: list[int] = [1, 2]
    var s = "plain " + why
    print("panic in", why, len(xs), len(s))
    panic(why)

def direct():
    """The value itself."""
    var n = 1
    var r = Res(1)
    boom("direct")

def in_list():
    """In a list."""
    var ns = [1, 2, 3]
    var xs = [Res(2)]
    boom("list")

def in_dict():
    """In a dict's values."""
    var plain = {"a": 1}
    var d = {"a": Res(3)}
    boom("dict")

def in_tuple():
    """In a tuple."""
    var p = (1, "a")
    var t = (Res(4), 4)
    boom("tuple")

def in_option():
    """In an Option."""
    var none_int: Option[int] = Some(5)
    var o: Option[Res] = Some(Res(5))
    boom("option")

def in_field():
    """In a class's field."""
    var p = Plain(6, "six")
    var h = Holder(Res(6), 6)
    boom("field")

def in_enum():
    """In an enum's payload."""
    var e = Full(Res(7))
    var f = Empty
    boom("enum")

def make_reader() -> fn() -> int:
    """A closure capturing a value with a `drop`.

    returns: the closure.
    """
    var r = Res(8)
    return lambda: r.key

def in_lambda():
    """Captured by a lambda."""
    var k = 8
    var f = make_reader()
    print("lambda reads", f())
    boom("lambda")

def in_move_lambda():
    """Captured by a move lambda."""
    var r = Res(9)
    var g = move lambda: r.key
    print("move lambda reads", g())
    boom("move lambda")

def in_arc():
    """In an Arc."""
    var a = Arc(Res(10))
    var b = Arc(10)
    boom("arc")

def beside_guard():
    """Beside a lock's guard (the interpreter keeps a locked mutex's
    value: a plain one here)."""
    var m = Mutex(11)
    var r = Res(11)
    var g = m.lock()
    print("guard holds", g.get())
    boom("guard")

def taker(r: own Res, n: int):
    """Take a value and panic.

    r: the value.
    n: a plain value.
    """
    print("taker has", r.key, n)
    boom("own")

def own_param():
    """As an own parameter."""
    taker(Res(12), 12)

def hold[T](x: own T, n: int):
    """Hold a value of a type parameter and panic.

    x: the value.
    n: a plain value.
    """
    boom("generic")

def generic():
    """In a generic function's T."""
    var r = Res(13)
    hold(move r, 13)

def gen(n: int) -> Iterator[int]:
    """Hold a value, yield, then panic in the body.

    n: a plain value.
    returns: n, then a panic.
    """
    var r = Res(14)
    yield n
    boom("generator")

def in_generator():
    """In a generator's body."""
    var outer = Res(15)
    for x in gen(14):
        print("generator gave", x)

def worker(n: int) -> int:
    """Hold a value and panic, in a task.

    n: a plain value.
    returns: never.
    """
    var r = Res(16)
    boom("task")
    return n

def in_task():
    """In a task's body."""
    var outer = Res(17)
    var t = spawn worker(16)
    print("joined", t.join())

def recursive_types():
    """Recursive types: a tree of plain nodes, a tree holding a value."""
    var plain = Node(1, [Node(2, [])])
    var t = Tree(None, [Tree(Some(Res(18)), [])])
    boom("recursive")

def order():
    """Several values in one function, in nested scopes and a loop."""
    var a = Res(19)
    var n = 0
    var b = Res(20)
    for i in range(3):
        var c = Res(21 + i)
        if i == 1:
            var d = Res(25)
            boom("order")

def ended(k: int):
    """Scopes that ended before the panic.

    k: a plain value.
    """
    if k > 0:
        var d = Res(26)
        print("in the if", d.key)
    for i in range(2):
        var c = Res(27 + i)
    var e = Res(29)
    boom("ended")

def main():
    """Run the case the first argument names."""
    var which = argv()[0]
    if which == "direct":
        direct()
    elif which == "list":
        in_list()
    elif which == "dict":
        in_dict()
    elif which == "tuple":
        in_tuple()
    elif which == "option":
        in_option()
    elif which == "field":
        in_field()
    elif which == "enum":
        in_enum()
    elif which == "lambda":
        in_lambda()
    elif which == "move_lambda":
        in_move_lambda()
    elif which == "arc":
        in_arc()
    elif which == "guard":
        beside_guard()
    elif which == "own":
        own_param()
    elif which == "generic":
        generic()
    elif which == "generator":
        in_generator()
    elif which == "task":
        in_task()
    elif which == "recursive":
        recursive_types()
    elif which == "order":
        order()
    elif which == "ended":
        ended(1)
