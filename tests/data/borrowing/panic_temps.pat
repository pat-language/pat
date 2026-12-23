"""A call's temporaries when the callee panics: each is dropped once, as
the interpreter drops it. One case a run, by its name."""

class Item:
    """A value that says when it is dropped.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say so."""
        print(f"drop {self.n}")

    def boom(self, k: int) -> int:
        """Panic.

        k: more than any list holds.
        returns: never.
        """
        var xs = [1]
        return xs[k]

    def bump(var self, k: int):
        """Change the number, then panic.

        k: more than any list holds.
        """
        self.n += 10
        print("bump", self.n)
        self.n += self.boom(k)

    def with_other(self, o: Item) -> int:
        """Panic with another item borrowed.

        o: the other.
        returns: never.
        """
        return self.boom(o.n + 100)

    def eat(own self, o: Item) -> int:
        """Panic, the receiver owned.

        o: another item.
        returns: never.
        """
        return o.boom(100)

    @trait(Display)
    def fmt(self) -> str:
        """Panic for a negative number.

        returns: the number.
        """
        if self.n < 0:
            panic("fmt")
        return f"item {self.n}"

class Holder:
    """A class without a `drop`, holding one that has.

    it: the item.
    k: a number.
    """
    it: Item
    k: int

class Pair:
    """Two items.

    a: one.
    b: the other.
    """
    a: Item
    b: Item

enum Shape:
    """An enum with a droppable payload.

    Has: an item.
    Not: nothing.
    """
    Has(Item)
    Not

def panicker(a: Item):
    """Panic with one item borrowed.

    a: the item.
    """
    print("in", a.n)
    panic("one")

def two(a: Item, b: Item):
    """Panic with two items borrowed.

    a: one.
    b: the other.
    """
    print("in", a.n, b.n)
    panic("two")

def three(a: Item, b: own Item, c: Item):
    """Panic with the middle one owned.

    a: borrowed.
    b: owned.
    c: borrowed.
    """
    print("in", a.n, b.n, c.n)
    panic("three")

def owns(a: own Item):
    """Panic, the item owned.

    a: the item.
    """
    print("in", a.n)
    panic("owns")

def owns_two(a: own Item, b: own Item):
    """Panic, both owned.

    a: one.
    b: the other.
    """
    print("in", a.n, b.n)
    panic("owns two")

def held(h: Holder):
    """Panic with a holder borrowed.

    h: the holder.
    """
    panic(f"held {h.it.n}")

def listed(xs: list[Item]):
    """Panic with a list borrowed.

    xs: the list.
    """
    panic(f"listed {len(xs)}")

def set_and_panic(a: var Item):
    """Give the caller's item a new value, then panic.

    a: the item.
    """
    a = Item(a.n + 10)
    panic("set")

def set_shape(s: var Shape):
    """Give the caller's shape a new value, then panic.

    s: the shape.
    """
    s = Has(Item(9))
    panic("set shape")

def maybe(o: Option[Item]):
    """Panic with an Option borrowed.

    o: the option.
    """
    panic("maybe")

def shaped(s: Shape):
    """Panic with an enum borrowed.

    s: the enum.
    """
    panic("shaped")

def generic[T](x: T):
    """Panic with a value of any type borrowed.

    x: the value.
    """
    panic("generic")

def bad(n: int) -> Item:
    """Panic instead of making an item.

    n: a number.
    returns: never.
    """
    panic("bad")
    return Item(n)

def passes(a: Item) -> int:
    """No panic.

    a: the item.
    returns: its number.
    """
    return a.n

def raises(a: Item) -> int throws ValueError:
    """Raise.

    a: the item.
    returns: never.
    throws ValueError: always.
    """
    raise ValueError("raised")

def raised_if(a: Item, now: bool) -> int throws ValueError:
    """Raise, or not.

    a: the item.
    now: whether to.
    returns: its number.
    throws ValueError: when asked.
    """
    if now:
        raise ValueError("raised")
    return a.n

def sums(a: Item, b: int, c: int):
    """Print a sum.

    a: an item.
    b: a number.
    c: another.
    """
    print(a.n + b + c)

def shape_pair(a: Shape, b: Shape) -> int:
    """Two shapes.

    a: one.
    b: the other.
    returns: one.
    """
    return 1

def apply(f: fn(int) -> int):
    """Call a closure that panics.

    f: the closure.
    """
    print(f(9))

def make(n: int) -> Item:
    """An item.

    n: its number.
    returns: it.
    """
    return Item(n)

def nested(a: Item) -> Item:
    """Panic with an item borrowed, for one more.

    a: the item.
    returns: never.
    """
    panic("nested")
    return Item(a.n)

def plain_temps(n: int) -> int:
    """Temporaries of plain values: a call, a list, an f-string, a
    receiver.

    n: a number.
    returns: a number.
    """
    return plain([n, n + 1], f"{n}".upper()) + plain([2], str(n) + "x")

def plain(xs: list[int], s: str) -> int:
    """Plain parameters.

    xs: a list.
    s: a text.
    returns: their lengths' sum.
    """
    return len(xs) + len(s)

def temps_only():
    """No binding that can drop, a temporary that can."""
    panicker(Item(1))

def run(name: str):
    """One case.

    name: its name.
    """
    var local = Item(100)
    if name == "one":
        panicker(Item(1))
    if name == "temps_only":
        print("plain", plain_temps(5))
        temps_only()
    if name == "two":
        two(Item(1), Item(2))
    if name == "three":
        three(Item(1), Item(2), Item(3))
    if name == "owns":
        owns(Item(1))
    if name == "owns_two":
        owns_two(Item(1), Item(2))
    if name == "nested":
        two(Item(1), nested(Item(2)))
    if name == "inner_done":
        two(Item(1), make(passes(Item(2)) + 1))
    if name == "later_arg":
        two(Item(1), bad(2))
    if name == "later_own":
        owns_two(Item(1), bad(2))
    if name == "receiver":
        print(Item(1).boom(9))
    if name == "receiver_arg":
        print(Item(1).with_other(Item(2)))
    if name == "receiver_own":
        print(Item(1).eat(Item(2)))
    if name == "receiver_later":
        print(Item(1).with_other(bad(2)))
    if name == "receiver_field":
        print(Pair(Item(1), Item(2)).b.boom(9))
    if name == "constructor":
        var p = Pair(Item(1), bad(2))
        print(p.a.n)
    if name == "constructor_nested":
        var h = Holder(Item(1), nested(Item(2)).n)
        print(h.k)
    if name == "fstring":
        print(f"{Item(1).boom(9)} {Item(2)}")
    if name == "fstring_later":
        print(f"{Item(1)} {nested(Item(2)).n}")
    if name == "fstring_fmt":
        print(f"{Item(1)} {Item(-2)}")
    if name == "print_later":
        print(Item(1), bad(2))
    if name == "print_fmt":
        print(Item(1), Item(-2))
    if name == "str_fmt":
        print(str(Item(-1)))
    if name == "holder":
        held(Holder(Item(1), 2))
    if name == "list":
        listed([Item(1), Item(2)])
    if name == "list_later":
        listed([Item(1), bad(2)])
    if name == "tuple_later":
        var t = (Item(1), bad(2))
        print(t[0].n)
    if name == "dict_later":
        var d = {1: Item(1), 2: bad(2)}
        print(len(d))
    if name == "option":
        maybe(Some(Item(1)))
    if name == "enum":
        shaped(Has(Item(1)))
    if name == "generic":
        generic(Item(1))
    if name == "generic_list":
        generic([Item(1)])
    if name == "lambda":
        var f = lambda a: a.boom(9)
        print(f(Item(1)))
    if name == "operand":
        print(passes(Item(1)) + passes(Item(2)) + nested(Item(3)).n)
    if name == "loop":
        for i in range(3):
            if passes(Item(i)) == 1:
                panicker(Item(10 + i))
    if name == "condition":
        if passes(Item(1)) == 1 and nested(Item(2)).n == 2:
            print("no")
    if name == "raise_then_panic":
        try:
            print(raises(Item(1)))
        except ValueError as e:
            print("caught")
        panicker(Item(2))
    if name == "in_try":
        try:
            panicker(Item(1))
            print(raises(Item(2)))
        except ValueError as e:
            print("caught")
    if name == "append":
        var xs = [Item(1)]
        xs.append(nested(Item(2)))
    if name == "local_after":
        var a = Item(1)
        two(a, Item(2))
    if name == "moved":
        var a = Item(1)
        three(Item(2), move a, Item(3))
    if name == "field":
        var h = Holder(Item(1), 2)
        panicker(h.it)
    if name == "field_of_temp":
        panicker(Holder(Item(1), 2).it)
    if name == "element":
        var xs = [Item(1), Item(2)]
        two(xs[1], Item(3))
    if name == "element_of_temp":
        panicker([Item(1), Item(2)][1])
    if name == "bad_index":
        print([Item(1), Item(2)][5].n)
    if name == "set_bad_index":
        var xs = [Item(1)]
        xs[5] = Item(2)
    if name == "set_field":
        var h = Holder(Item(1), 2)
        h.it = nested(Item(3))
    if name == "var_receiver":
        make(1).bump(9)
    if name == "var_element":
        var xs = [Item(1), Item(2)]
        set_and_panic(xs[0])
    if name == "var_field":
        var h = Holder(Item(1), 2)
        set_and_panic(h.it)
    if name == "var_shape":
        var xs = [Has(Item(1)), Not]
        set_shape(xs[0])
    if name == "list_two":
        listed([Item(1), Item(2), bad(3)])
    if name == "dict_two":
        var d = {1: Item(1), 2: Item(2), 3: bad(3)}
        print(len(d))
    if name == "enum_later":
        print(Pair(Item(1), Item(2)).a.n + shape_pair(Has(Item(3)), Has(bad(4))))
    if name == "tuple_arg":
        generic((Item(1), 2))
    if name == "closure":
        var a = Item(1)
        apply(move lambda k: a.boom(k))
    if name == "compare":
        print(make(1).n < make(2).n < nested(Item(3)).n)
    if name == "contains":
        print(3 in [passes(Item(1)), nested(Item(2)).n])
    if name == "cond":
        panicker(Item(1) if name == "cond" else Item(2))
    if name == "task":
        var t = spawn nested(Item(1))
        print(t.join().n)
    if name == "raise_later":
        try:
            print(Item(1).with_other(Item(raises(Item(2)))))
        except ValueError as e:
            print("caught")
        two(Item(3), Item(4))
    if name == "raise_second":
        try:
            sums(Item(1), raised_if(Item(2), false), raised_if(Item(3), true))
        except ValueError as e:
            print("caught")
    if name == "return":
        print(returned().n)

def returned() -> Item:
    """The result of a call that panics.

    returns: never.
    """
    return nested(Item(1))

def main():
    """Run the case the argument names."""
    run(argv()[0])
