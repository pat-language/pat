"""Sets in Pat (typed MIR, milestone 4): the operations the compiled
modes call on a `set[T]`, compiled with the program once per element
type, over std.ptr and the runtime's set layout: a list's (runtime.c,
ListData) and its hash index, words 4 and 5 (positions or -1, a power
of two above twice the length, probed linearly; the hashes are the
dicts', runtime/core/dict.pat). A literal, `add` and `set(it)` keep
the first of equal elements. The names start with `__`: the backends
call them, a program does not."""

def __set_data[T](s: set[T]) -> ptr[int]:
    """The set's ListData, as words.

    s: the set.
    returns: the address of its data.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(s))
        return ptr_at(o[2])

def __set_len[T](s: set[T]) -> int:
    """`len(s)`.

    s: the set.
    returns: how many elements.
    """
    unsafe:
        return __set_data(s)[1]

def __set_get[T](s: set[T], i: int) -> T:
    """The element at position i (a loop over the set, in order).

    s: the set.
    i: the position, below its length.
    returns: the element.
    """
    unsafe:
        var items: ptr[T] = ptr_at(__set_data(s)[0])
        return items[i]

def __set_new[T]() -> set[T]:
    """An empty set, storing T's storage kind.

    returns: the set.
    """
    unsafe:
        var items: ptr[T] = null()
        var o: ptr[int] = ptr_at(__box_new(9, 0))
        var ld: ptr[int] = alloc(6)
        # the storage kind: the low byte of word 3 (the rest is padding)
        ld[3] = __kind(items)
        o[2] = ld.addr()
        return __from_addr(o.addr())

def __set_index_insert[T](ld: ptr[int], items: ptr[T], at: int):
    """Put an element's position in the index (a free slot exists).

    ld: the set's data.
    items: its elements.
    at: the position.
    """
    unsafe:
        var index: ptr[int] = ptr_at(ld[4])
        var mask = ld[5] - 1
        var h = __key_hash(items[at], __kind(items)) & mask
        while index[h] >= 0:
            h = h.wrapping_add(1) & mask
        index[h] = at

def __set_index_grow[T](ld: ptr[int], items: ptr[T]):
    """Make room for one more element (the index rebuilt when it
    grows).

    ld: the set's data.
    items: its elements.
    """
    unsafe:
        if (ld[1] + 1) * 2 <= ld[5]:
            return
        var cap = 16
        if ld[5] > 0:
            cap = ld[5] * 2
        while (ld[1] + 1) * 2 > cap:
            cap = cap * 2
        if ld[5] > 0:
            var old: ptr[int] = ptr_at(ld[4])
            old.free()
        var index: ptr[int] = alloc(cap)
        for i in range(cap):
            index[i] = -1
        ld[4] = index.addr()
        ld[5] = cap
        for i in range(ld[1]):
            __set_index_insert(ld, items, i)

def __set_find[T](ld: ptr[int], x: T) -> int:
    """The position of an element equal to x, or -1.

    ld: the set's data.
    x: the element.
    returns: its position.
    """
    unsafe:
        if ld[5] == 0:
            return -1
        var items: ptr[T] = ptr_at(ld[0])
        var index: ptr[int] = ptr_at(ld[4])
        var mask = ld[5] - 1
        var h = __key_hash(x, __kind(items)) & mask
        while true:
            var at = index[h]
            if at < 0:
                return -1
            if __equal(items[at], x):
                return at
            h = h.wrapping_add(1) & mask
        return -1

def __set_push[T](s: var set[T], x: own T):
    """An element no equal one precedes: appended (`__set_add`,
    `__set_from`).

    s: the set.
    x: the element.
    """
    unsafe:
        var ld = __set_data(s)
        var n = ld[1]
        if n == ld[2]:
            var cap = 4
            if n > 0:
                cap = n * 2
            var items: ptr[T] = ptr_at(ld[0])
            ld[0] = items.resize(cap).addr()
            ld[2] = cap
        var items: ptr[T] = ptr_at(ld[0])
        __set_index_grow(ld, items)
        items[n] = x
        __set_index_insert(ld, items, n)
        ld[1] = n + 1

def __set_add[T](s: var set[T], x: own T):
    """`s.add(x)`: x appended unless an equal element is there.

    s: the set.
    x: the element.
    """
    unsafe:
        if __set_find(__set_data(s), x) < 0:
            __set_push(s, x)

def __set_has[T](s: set[T], x: T) -> bool:
    """`x in s`.

    s: the set.
    x: the element.
    returns: whether an equal element is there.
    """
    unsafe:
        return __set_find(__set_data(s), x) >= 0

def __set_remove[T](s: var set[T], x: T) -> bool:
    """`s.remove(x)`: the element equal to x taken out, the later
    elements moved down (the order kept).

    s: the set.
    x: the element.
    returns: whether it was there.
    """
    unsafe:
        var ld = __set_data(s)
        var at = __set_find(ld, x)
        if at < 0:
            return false
        var items: ptr[T] = ptr_at(ld[0])
        __set_take(ld, items, at)
        return true

def __set_take[T](ld: ptr[int], items: ptr[T], at: int):
    """Drop the element at a position: its slot emptied by backward
    shift, the index's positions above it lowered, the later elements
    moved down one place.

    ld: the set's data.
    items: its elements.
    at: the position.
    """
    unsafe:
        var index: ptr[int] = ptr_at(ld[4])
        var n = ld[1]
        var mask = ld[5] - 1
        var i = __set_slot(ld, items, at)
        var j = i
        while true:
            j = (j + 1) & mask
            if index[j] < 0:
                break
            # the entry at j moves to i unless its hash's slot lies
            # after i (cyclically) on the way to j
            var home = __key_hash(items[index[j]], __kind(items)) & mask
            if ((j - home) & mask) >= ((j - i) & mask):
                index[i] = index[j]
                i = j
        index[i] = -1
        if (n - 1 - at) * 4 >= ld[5]:
            # many elements move: one pass over the index (no element read)
            for h in range(ld[5]):
                if index[h] > at:
                    index[h] = index[h] - 1
        else:
            for k in range(at + 1, n):
                index[__set_slot(ld, items, k)] = k - 1
        var old = items.take(at)
        for k in range(at, n - 1):
            items[k] = items.take(k + 1)
        ld[1] = n - 1

def __set_slot[T](ld: ptr[int], items: ptr[T], at: int) -> int:
    """The index slot holding an element's position.

    ld: the set's data.
    items: its elements.
    at: the position (in the index).
    returns: the slot.
    """
    unsafe:
        var index: ptr[int] = ptr_at(ld[4])
        var mask = ld[5] - 1
        var h = __key_hash(items[at], __kind(items)) & mask
        while index[h] != at:
            h = (h + 1) & mask
        return h

def __set_clear[T](s: var set[T]):
    """`s.clear()`: every element dropped in order, the capacity and the
    index's size kept.

    s: the set.
    """
    unsafe:
        var ld = __set_data(s)
        var n = ld[1]
        var items: ptr[T] = ptr_at(ld[0])
        ld[1] = 0
        var index: ptr[int] = ptr_at(ld[4])
        for h in range(ld[5]):
            index[h] = -1
        for i in range(n):
            var old = items.take(i)

def __set_from[S, T](it: S) -> set[T]:
    """`set(it)`: the iterable's elements, the first of equal ones kept.

    it: the iterable.
    returns: the set.
    """
    var out: set[T] = __set_new()
    var n = __iter_len(it)
    if n < 0:
        # an iterator: its items until None
        while true:
            match __iter_next(it, 0):
                case Some(x):
                    __set_add(out, x)
                case None:
                    break
        return out
    for i in range(n):
        __set_add(out, __iter_get(it, i))
    return out
