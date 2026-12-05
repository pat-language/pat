"""Lists in Pat (typed MIR, milestone 4): the operations the compiled
modes call on a `list[T]`, compiled with the program once per element
type, over std.ptr and the runtime's list layout (runtime.c, ListData:
the items, the length, the capacity, the storage kind).

A list of a scalar type stores its elements at the type's width (its
storage kind is the type's); a list another path built may hold boxes
of them instead (storage kind 'b'): every read and write takes either.
The names start with `__`: the backends call them, a program does not.
"""

def __list_data[T](xs: list[T]) -> ptr[int]:
    """The list's ListData: its words are the items' address, the length,
    the capacity and (the low byte of word 3) the storage kind.

    xs: the list.
    returns: the address of its data, as words.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(xs))
        return ptr_at(o.meta(2))

def __list_raw[T](d: ptr[int], items: ptr[T]) -> bool:
    """Does the list store its elements as T itself (not boxes of T)?

    d: the list's data.
    items: its items, at T.
    returns: whether the storage kind is T's.
    """
    unsafe:
        # the low byte of word 3 (the rest is padding)
        return d[3] & 255 == __kind(items)

def __list_index(d: ptr[int], i: int) -> int:
    """An index into the list, counted from the end when negative.

    d: the list's data.
    i: the index.
    returns: the position it names.
    """
    unsafe:
        var n = d.meta(1)
        var j = i
        if j < 0:
            j = j + n
        if j < 0 or j >= n:
            panic("IndexError: list index out of bounds")
        return j

def __list_box_at(xs: list[int], i: int) -> int:
    """The box at an index (from the end when negative) of a list whose
    element type is a box type, not retained: the backends read a field
    or an element through it while the list holds it (lir/lower.rs,
    lower_recv). The list's slot holds that box whatever its storage
    kind. The index from the end is computed inline and the only call is
    the panic's, which does not return: an invariant index's test leaves
    a loop, and what the read loads with it.

    xs: the list (of any box type: only its layout is read).
    i: the index.
    returns: the element's box, as its address.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(xs))
        var d: ptr[int] = ptr_at(o.meta(2))
        var n = d.meta(1)
        var j = i
        if j < 0:
            j = j + n
        if j < 0 or j >= n:
            panic("IndexError: list index out of bounds")
        var items: ptr[int] = ptr_at(d.meta(0))
        return items.data(j)

def __list_rawk[T](xs: list[T]) -> bool:
    """Does the list store its elements as T itself (a versioned loop's
    test before it reads them unchecked)?

    xs: the list.
    returns: whether its storage kind is T's.
    """
    unsafe:
        var d = __list_data(xs)
        var items: ptr[T] = ptr_at(d.meta(0))
        return d.meta(3) & 255 == __kind(items)

def __list_items[T](xs: list[T]) -> ptr[T]:
    """The list's items, read once before a versioned loop (its accesses
    then address them without a test).

    xs: the list.
    returns: the address of its first element.
    """
    unsafe:
        return ptr_at(__list_data(xs).meta(0))

def __list_uget[T](items: ptr[T], i: int) -> T:
    """An element a versioned loop proved in bounds and stored as T.

    items: the list's items (__list_items).
    i: the index.
    returns: the element.
    """
    unsafe:
        return items.data(i)

def __list_cget[T](xs: list[T], items: ptr[T], n: int, i: int) -> T:
    """An element of a list a versioned loop proved stored as T, its
    items and length read before the loop (the loop does not resize it):
    the item where the index is in bounds, else as __list_get (from the
    end, or the panic).

    xs: the list.
    items: its items (__list_items).
    n: its length.
    i: the index.
    returns: the element.
    """
    unsafe:
        if __below(i, n):
            return items.data(i)
        return __list_get_slow(xs, i)

def __list_cset[T](xs: var list[T], items: ptr[T], n: int, i: int, x: own T):
    """Store an element of a list of a scalar type a versioned loop proved
    stored as T, its items and length read before the loop: in place
    where the index is in bounds, else as __list_set.

    xs: the list.
    items: its items (__list_items).
    n: its length.
    i: the index.
    x: the value.
    """
    unsafe:
        if __below(i, n):
            items.set_data(i, x)
            return
        __list_set_slow(xs, i, x)

def __list_uset[T](items: ptr[T], i: int, x: T):
    """Store an element a versioned loop proved in bounds, in a list of
    a scalar type stored as T.

    items: the list's items (__list_items).
    i: the index.
    x: the value.
    """
    unsafe:
        items.set_data(i, x)

def __list_len[T](xs: list[T]) -> int:
    """The list's length (a loop over it reads it once).

    xs: the list.
    returns: how many elements.
    """
    unsafe:
        return __list_data(xs).meta(1)

def __list_new[T]() -> list[T]:
    """An empty list of T, storing T's storage kind.

    returns: the list.
    """
    unsafe:
        var items: ptr[T] = null()
        var o: ptr[int] = ptr_at(__box_new(5, 0))
        var d: ptr[int] = alloc(6)
        # the storage kind: the low byte of word 3 (the rest is padding)
        d[3] = __kind(items)
        o[2] = d.addr()
        return __from_addr(o.addr())

def __list_append[T](xs: var list[T], x: own T):
    """Append a value: the list takes it. The common case (room left, T's
    own storage) inline; the rest out of line.

    xs: the list.
    x: the value.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        if n < d[2]:
            var items: ptr[T] = ptr_at(d[0])
            if d[3] & 255 == __kind(items):
                items[n] = x
                d[1] = n + 1
                return
        __list_append_slow(xs, x)

def __list_append_slow[T](xs: var list[T], x: own T):
    """Append a value when the list is full or holds boxes of T.

    xs: the list.
    x: the value.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        var items: ptr[T] = ptr_at(d[0])
        var raw = __list_raw(d, items)
        if n == d[2]:
            var cap = 4
            if n > 0:
                cap = n * 2
            if raw:
                items = items.resize(cap)
            else:
                var boxes: ptr[int] = ptr_at(d[0])
                items = ptr_at(boxes.resize(cap).addr())
            d[0] = items.addr()
            d[2] = cap
        d[1] = n + 1
        if not raw:
            var boxes: ptr[int] = ptr_at(d[0])
            boxes[n] = __box(x)
            return
        items[n] = x

def __list_extend[T](xs: var list[T], ys: own list[T]):
    """`xs.extend(ys)`: append another list's elements in order; the list
    takes them (ys goes with its last holder).

    xs: the list.
    ys: the elements, moved in.
    """
    var n = __list_len(ys)
    __list_reserve(xs, n)
    for i in range(n):
        __list_append(xs, __list_get(ys, i))

def __list_get[T](xs: list[T], i: int) -> T:
    """The element at an index (from the end when negative). The common
    case (an index in range, T's own storage) inline; the rest out of
    line.

    xs: the list.
    i: the index.
    returns: the element.
    """
    unsafe:
        var d = __list_data(xs)
        if __below(i, d.meta(1)):
            var items: ptr[T] = ptr_at(d.meta(0))
            if d.meta(3) & 255 == __kind(items):
                return items.data(i)
        return __list_get_slow(xs, i)

def __list_get_slow[T](xs: list[T], i: int) -> T:
    """The element at an index from the end, out of range (a panic), or
    from a list of boxes of T.

    xs: the list.
    i: the index.
    returns: the element.
    """
    unsafe:
        var d = __list_data(xs)
        var j = __list_index(d, i)
        var items: ptr[T] = ptr_at(d[0])
        if __list_raw(d, items):
            return items[j]
        var boxes: ptr[int] = ptr_at(d[0])
        return __unbox(boxes[j])

def __list_set[T](xs: var list[T], i: int, x: own T):
    """Replace the element at an index: the list takes the value and
    lets the old one go. The common case inline; the rest out of line.

    xs: the list.
    i: the index.
    x: the value.
    """
    unsafe:
        var d = __list_data(xs)
        if __below(i, d.meta(1)):
            var items: ptr[T] = ptr_at(d.meta(0))
            if d.meta(3) & 255 == __kind(items):
                if __kind(items) == 98:
                    # a box type's element: the list's reference goes
                    var old = items.take(i)
                items.set_data(i, x)
                return
        __list_set_slow(xs, i, x)

def __list_set_slow[T](xs: var list[T], i: int, x: own T):
    """Replace the element at an index from the end, out of range (a
    panic), or in a list of boxes of T.

    xs: the list.
    i: the index.
    x: the value.
    """
    unsafe:
        var d = __list_data(xs)
        var j = __list_index(d, i)
        var items: ptr[T] = ptr_at(d[0])
        if not __list_raw(d, items):
            var boxes: ptr[int] = ptr_at(d[0])
            var old_box: T = __from_addr(boxes[j])
            boxes[j] = __box(x)
            return
        if __kind(items) == 98:
            # a box type's element: the list's reference to it goes
            var old = items.take(j)
        items[j] = x

def __list_swap[T](xs: var list[T], i: int, j: int):
    """`xs.swap(i, j)`: two elements exchanged in place (from the end when
    negative).

    xs: the list.
    i: one position.
    j: the other.
    """
    unsafe:
        var d = __list_data(xs)
        var a = __list_index(d, i)
        var b = __list_index(d, j)
        var items: ptr[T] = ptr_at(d.meta(0))
        if d.meta(3) & 255 == __kind(items) and __kind(items) != 98:
            # T's own storage, at its width
            var t = items.data(a)
            items.set_data(a, items.data(b))
            items.set_data(b, t)
            return
        # boxes: the words exchanged (no reference changes hands)
        var words: ptr[int] = ptr_at(d.meta(0))
        var w = words[a]
        words[a] = words[b]
        words[b] = w

def __sort_insert[T](a: ptr[T], lo: int, hi: int):
    """Insertion sort of a run of values, ascending by `<`, stable.

    a: the values.
    lo: the run's first position.
    hi: the position after its last.
    """
    unsafe:
        for i in range(lo + 1, hi):
            var x = a[i]
            var j = i
            while j > lo and x < a[j - 1]:
                a[j] = a[j - 1]
                j -= 1
            a[j] = x

def __sort_merge[T](dst: ptr[T], src: ptr[T], lo: int, mid: int, hi: int):
    """Merge two sorted runs of `src` into `dst`, stable. Two merges at
    once, one from each end, so that the comparisons of one do not wait
    for the other's; each places half of the values (the runs differ in
    length by at most one).

    dst: where the merged run goes.
    src: the runs, [lo, mid) and [mid, hi).
    lo: the first run's start.
    mid: the second run's start.
    hi: the position after the second run.
    """
    unsafe:
        var i = lo
        var j = mid
        var k = lo
        var ie = mid - 1
        var je = hi - 1
        var ke = hi - 1
        for _ in range((hi - lo) // 2):
            # from the front: the right value only when it is less (stable)
            var x = src[i]
            var y = src[j]
            var r = int(y < x)
            dst[k] = y if r == 1 else x
            j += r
            i += 1 - r
            k += 1
            # from the back: the left value only when it is greater
            var u = src[ie]
            var v = src[je]
            var s = int(v < u)
            dst[ke] = u if s == 1 else v
            ie -= s
            je -= 1 - s
            ke -= 1
        if (hi - lo) % 2 == 1:
            dst[k] = src[i] if i <= ie else src[j]

def __sort_runs_slow[T](dst: ptr[T], src: ptr[T], lo: int, hi: int):
    """Sort the values of [lo, hi) into `dst`, using `src` as room: merge
    sort by halves, insertion sort for a short run. Both hold the same
    values there to begin with. Out of line (its name): it calls itself.

    dst: where the sorted run is left.
    src: the room (the same values as dst).
    lo: the run's first position.
    hi: the position after its last.
    """
    unsafe:
        if hi - lo <= 16:
            __sort_insert(dst, lo, hi)
            return
        var mid = lo + (hi - lo) // 2
        __sort_runs_slow(src, dst, lo, mid)
        __sort_runs_slow(src, dst, mid, hi)
        __sort_merge(dst, src, lo, mid, hi)

def __sort_values[T](a: ptr[T], n: int, floats: bool):
    """The values themselves in order, ascending by `<`, stable. A float
    NaN (the one value not <= itself) goes last, the rest in their order
    (`0.0` and `-0.0` compare equal, so they keep theirs).

    a: the values (T's own storage).
    n: how many.
    floats: whether T is a float type.
    """
    unsafe:
        var m = n
        if floats:
            # the numbers to the front, the NaNs after them, each in order
            var nans = 0
            for i in range(n):
                if not (a[i] <= a[i]):
                    nans += 1
            if nans > 0:
                var rest: ptr[T] = alloc(nans)
                m = 0
                var c = 0
                for i in range(n):
                    var x = a[i]
                    if x <= x:
                        a[m] = x
                        m += 1
                    else:
                        rest[c] = x
                        c += 1
                for i in range(nans):
                    a[m + i] = rest[i]
                rest.free()
        if m <= 16:
            __sort_insert(a, 0, m)
            return
        var tmp: ptr[T] = alloc(m)
        for i in range(m):
            tmp[i] = a[i]
        __sort_runs_slow(a, tmp, 0, m)
        tmp.free()

def __list_sort[T](xs: var list[T]):
    """`xs.sort()`: in place, ascending by T's `<`, stable; a float NaN
    after every number. The sort itself is out of line
    (`__list_sort_slow`): one copy an element type, not one a call.

    xs: the list.
    """
    __list_sort_slow(xs)

def __list_sort_slow[T](xs: var list[T]):
    """The sort of `xs.sort()`. A list stored as T itself (the scalar
    types) has its values sorted (`__sort_values`). Otherwise a bottom-up
    merge sort of the positions (the interpreter's, comparison for
    comparison), then the references moved to theirs.

    xs: the list.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        if n < 2:
            return
        var items: ptr[T] = ptr_at(d[0])
        # a float type ('f', f32 'F', f16 'e', bf16 'g'): NaN, the one
        # value not <= itself, goes last
        var k = __kind(items)
        var floats = k == 102 or k == 70 or k == 101 or k == 103
        if __list_raw(d, items) and k != 98:
            __sort_values(items, n, floats)
            return
        var perm: ptr[int] = alloc(n)
        var tmp: ptr[int] = alloc(n)
        for i in range(n):
            perm[i] = i
        var width = 1
        while width < n:
            var lo = 0
            while lo < n:
                var mid = lo + width
                if mid > n:
                    mid = n
                var hi = lo + 2 * width
                if hi > n:
                    hi = n
                var a = lo
                var b = mid
                for at in range(lo, hi):
                    # the right one first only when it is less (stable)
                    var right = a >= mid
                    if not right and b < hi:
                        var x = __list_get(xs, perm[b])
                        var y = __list_get(xs, perm[a])
                        right = x < y
                        if floats and not right:
                            right = not (y <= y) and x <= x
                    if right:
                        tmp[at] = perm[b]
                        b += 1
                    else:
                        tmp[at] = perm[a]
                        a += 1
                lo += 2 * width
            var t = perm
            perm = tmp
            tmp = t
            width *= 2
        # references: the words permuted (no reference changes hands)
        var words: ptr[int] = ptr_at(d[0])
        for i in range(n):
            tmp[i] = words[perm[i]]
        for i in range(n):
            words[i] = tmp[i]
        perm.free()
        tmp.free()

def __sort_has_nan[T](a: ptr[T], n: int) -> bool:
    """Is any of the values NaN (the one value not <= itself)?

    a: the values (a float type's own storage).
    n: how many.
    returns: whether one is NaN.
    """
    unsafe:
        var nans = 0
        for i in range(n):
            nans += int(not (a[i] <= a[i]))
        return nans > 0

def __sort_reverse[T](a: ptr[T], n: int):
    """Reverse the values in place.

    a: the values.
    n: how many.
    """
    unsafe:
        var i = 0
        var j = n - 1
        while i < j:
            var t = a[i]
            a[i] = a[j]
            a[j] = t
            i += 1
            j -= 1

def __list_sort_desc[T](xs: var list[T]):
    """`sorted(xs, reverse = true)`'s sort: in place, descending by T's
    `>`, stable (equal elements keep their order). Out of line
    (`__list_sort_desc_slow`).

    xs: the list.
    """
    __list_sort_desc_slow(xs)

def __list_sort_desc_slow[T](xs: var list[T]):
    """Sort a list descending, stable. A list stored as T itself (the
    scalar types) whose values are all comparable (no float NaN) has them
    reversed, sorted ascending (`__sort_values`: stable, so the equal
    values come out in the reverse of their order) and reversed again:
    equal values keep their order. Anything else is a bottom-up merge
    sort of the positions by `>` (a NaN is neither above nor below
    another value: where it ends up is the merge's), then the elements
    moved to theirs.

    xs: the list.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        if n < 2:
            return
        var items: ptr[T] = ptr_at(d[0])
        var kind = __kind(items)
        var floats = kind == 102 or kind == 70 or kind == 101 or kind == 103
        var raw = __list_raw(d, items) and kind != 98
        if raw and not (floats and __sort_has_nan(items, n)):
            __sort_reverse(items, n)
            __sort_values(items, n, false)
            __sort_reverse(items, n)
            return
        var perm: ptr[int] = alloc(n)
        var tmp: ptr[int] = alloc(n)
        for i in range(n):
            perm[i] = i
        var width = 1
        while width < n:
            var lo = 0
            while lo < n:
                var mid = lo + width
                if mid > n:
                    mid = n
                var hi = lo + 2 * width
                if hi > n:
                    hi = n
                var a = lo
                var b = mid
                for q in range(lo, hi):
                    # the right one first only when it goes strictly before
                    var right = a >= mid
                    if not right and b < hi:
                        right = __list_get(xs, perm[b]) > __list_get(xs, perm[a])
                    if right:
                        tmp[q] = perm[b]
                        b += 1
                    else:
                        tmp[q] = perm[a]
                        a += 1
                lo += 2 * width
            var t = perm
            perm = tmp
            tmp = t
            width *= 2
        if raw:
            # the values gathered in their order
            var vals: ptr[T] = alloc(n)
            for i in range(n):
                vals[i] = items[perm[i]]
            for i in range(n):
                items[i] = vals[i]
            vals.free()
        else:
            # references: the words permuted (no reference changes hands)
            var words: ptr[int] = ptr_at(d[0])
            for i in range(n):
                tmp[i] = words[perm[i]]
            for i in range(n):
                words[i] = tmp[i]
        perm.free()
        tmp.free()

def __list_permute[T](xs: var list[T], perm: list[int]):
    """Rearrange a list in place so that its element i is the one that was
    at `perm[i]` (a permutation of its positions): the elements move, no
    reference changes hands.

    xs: the list.
    perm: the positions, as many as the list has elements.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        if n < 2:
            return
        var items: ptr[T] = ptr_at(d[0])
        var pp: ptr[int] = ptr_at(__list_data(perm)[0])
        if __list_raw(d, items) and __kind(items) != 98:
            var vals: ptr[T] = alloc(n)
            for i in range(n):
                vals[i] = items[pp[i]]
            for i in range(n):
                items[i] = vals[i]
            vals.free()
        else:
            var words: ptr[int] = ptr_at(d[0])
            var tmp: ptr[int] = alloc(n)
            for i in range(n):
                tmp[i] = words[pp[i]]
            for i in range(n):
                words[i] = tmp[i]
            tmp.free()

def __sortp_insert[K](ak: ptr[K], ap: ptr[int], lo: int, hi: int):
    """Insertion sort of a run of keys with their positions, ascending
    by `<` on the keys, stable.

    ak: the keys.
    ap: their positions.
    lo: the run's first place.
    hi: the place after its last.
    """
    unsafe:
        for i in range(lo + 1, hi):
            var x = ak[i]
            var p = ap[i]
            var j = i
            while j > lo and x < ak[j - 1]:
                ak[j] = ak[j - 1]
                ap[j] = ap[j - 1]
                j -= 1
            ak[j] = x
            ap[j] = p

def __sortp_merge[K](
    dk: ptr[K],
    dp: ptr[int],
    sk: ptr[K],
    sp: ptr[int],
    lo: int,
    mid: int,
    hi: int,
):
    """Merge two sorted runs of keys with their positions into `dk` and
    `dp`, stable, as `__sort_merge` (two merges at once, one from each
    end): each pair moves together, the comparisons read the keys.

    dk: where the merged keys go.
    dp: where their positions go.
    sk: the runs' keys, [lo, mid) and [mid, hi).
    sp: their positions.
    lo: the first run's start.
    mid: the second run's start.
    hi: the place after the second run.
    """
    unsafe:
        var i = lo
        var j = mid
        var k = lo
        var ie = mid - 1
        var je = hi - 1
        var ke = hi - 1
        for _ in range((hi - lo) // 2):
            # from the front: the right pair only when its key is less
            var x = sk[i]
            var y = sk[j]
            var r = int(y < x)
            dk[k] = y if r == 1 else x
            dp[k] = sp[j] if r == 1 else sp[i]
            j += r
            i += 1 - r
            k += 1
            # from the back: the left pair only when its key is greater
            var u = sk[ie]
            var v = sk[je]
            var s = int(v < u)
            dk[ke] = u if s == 1 else v
            dp[ke] = sp[ie] if s == 1 else sp[je]
            ie -= s
            je -= 1 - s
            ke -= 1
        if (hi - lo) % 2 == 1:
            if i <= ie:
                dk[k] = sk[i]
                dp[k] = sp[i]
            else:
                dk[k] = sk[j]
                dp[k] = sp[j]

def __sortp_runs_slow[K](dk: ptr[K], dp: ptr[int], sk: ptr[K], sp: ptr[int], lo: int, hi: int):
    """Sort the keys of [lo, hi) with their positions into `dk` and `dp`,
    using `sk` and `sp` as room (the same pairs there to begin with):
    `__sort_runs_slow` on pairs. Out of line (its name): it calls itself.

    dk: where the sorted keys are left.
    dp: their positions.
    sk: the room for keys.
    sp: the room for positions.
    lo: the run's first place.
    hi: the place after its last.
    """
    unsafe:
        if hi - lo <= 16:
            __sortp_insert(dk, dp, lo, hi)
            return
        var mid = lo + (hi - lo) // 2
        __sortp_runs_slow(sk, sp, dk, dp, lo, mid)
        __sortp_runs_slow(sk, sp, dk, dp, mid, hi)
        __sortp_merge(dk, dp, sk, sp, lo, mid, hi)

def __list_order[K](ks: list[K], reverse: bool) -> list[int]:
    """The positions of ks in sorted order, stable: equal keys keep their
    order, in either direction. The sort itself is out of line
    (`__list_order_slow`): one copy a key type, not one a call.

    ks: the keys.
    reverse: descending instead of ascending.
    returns: the positions.
    """
    return __list_order_slow(ks, reverse)

def __list_order_slow[K](ks: list[K], reverse: bool) -> list[int]:
    """The positions of ks in sorted order, stable. Keys stored as K
    itself (the scalar types) that are all comparable (no float NaN) are
    sorted with their positions (`__sortp_runs_slow`); descending is the
    reverse of the ascending sort of the keys taken in reverse (stable:
    equal keys keep their order). Anything else is a bottom-up merge sort
    of the positions, the right one first only when it goes strictly
    before (`>` when descending). A NaN is neither above nor below
    another key: where it ends up is the merge's.

    ks: the keys.
    reverse: descending instead of ascending.
    returns: the positions.
    """
    unsafe:
        var d = __list_data(ks)
        var n = d[1]
        var out: list[int] = __list_new()
        if n == 0:
            return out
        __list_reserve(out, n)
        var od = __list_data(out)
        var res: ptr[int] = ptr_at(od[0])
        var items: ptr[K] = ptr_at(d[0])
        var kind = __kind(items)
        var floats = kind == 102 or kind == 70 or kind == 101 or kind == 103
        var raw = __list_raw(d, items) and kind != 98
        if raw and not (floats and __sort_has_nan(items, n)):
            var ak: ptr[K] = alloc(n)
            if n <= 16:
                # a short run: insertion, no room needed
                for i in range(n):
                    var j = n - 1 - i if reverse else i
                    ak[i] = items[j]
                    res[i] = j
                __sortp_insert(ak, res, 0, n)
            else:
                var sk: ptr[K] = alloc(n)
                var sp: ptr[int] = alloc(n)
                for i in range(n):
                    var j = n - 1 - i if reverse else i
                    ak[i] = items[j]
                    sk[i] = items[j]
                    res[i] = j
                    sp[i] = j
                __sortp_runs_slow(ak, res, sk, sp, 0, n)
                sk.free()
                sp.free()
            if reverse:
                __sort_reverse(res, n)
            ak.free()
            od[1] = n
            return out
        var perm: ptr[int] = alloc(n)
        var tmp: ptr[int] = alloc(n)
        for i in range(n):
            perm[i] = i
        var width = 1
        while width < n:
            var lo = 0
            while lo < n:
                var mid = lo + width
                if mid > n:
                    mid = n
                var hi = lo + 2 * width
                if hi > n:
                    hi = n
                var a = lo
                var b = mid
                for q in range(lo, hi):
                    # the right one first only when it goes strictly before
                    var right = a >= mid
                    if not right and b < hi:
                        if reverse:
                            right = __list_get(ks, perm[b]) > __list_get(ks, perm[a])
                        else:
                            right = __list_get(ks, perm[b]) < __list_get(ks, perm[a])
                    if right:
                        tmp[q] = perm[b]
                        b += 1
                    else:
                        tmp[q] = perm[a]
                        a += 1
                lo += 2 * width
            var t = perm
            perm = tmp
            tmp = t
            width *= 2
        for i in range(n):
            res[i] = perm[i]
        od[1] = n
        perm.free()
        tmp.free()
        return out

def __list_get_opt[T](xs: list[T], i: int) -> Option[T]:
    """The element at an index, if there is one (a copy: the element
    stays the list's).

    xs: the list.
    i: the index (from the end when negative).
    returns: Some(a copy of the element), or None.
    """
    unsafe:
        var d = __list_data(xs)
        var j = i
        if j < 0:
            j = j + d[1]
        if j < 0 or j >= d[1]:
            return None
        return Some(__clone(__list_get(xs, j)))

def __list_pop[T](xs: var list[T]) -> Option[T]:
    """Remove the last element and return it.

    xs: the list.
    returns: Some(the last element), or None when the list is empty.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        if n == 0:
            return None
        var items: ptr[T] = ptr_at(d[0])
        d[1] = n - 1
        if __list_raw(d, items):
            return Some(items.take(n - 1))
        var boxes: ptr[int] = ptr_at(d[0])
        var v: T = __unbox(boxes[n - 1])
        var old_box: T = __from_addr(boxes[n - 1])
        return Some(v)

def __list_shift[T](xs: var list[T], a: int, b: int):
    """Move the element at position a to position b, the elements between
    shifting one place toward a (no reference changes hands).

    xs: the list.
    a: the position the element leaves.
    b: the position it takes.
    """
    unsafe:
        var d = __list_data(xs)
        var items: ptr[T] = ptr_at(d.meta(0))
        if d.meta(3) & 255 == __kind(items) and __kind(items) != 98:
            # T's own storage, at its width
            var t = items.data(a)
            if a < b:
                for k in range(a, b):
                    items.set_data(k, items.data(k + 1))
            else:
                var k = a
                while k > b:
                    items.set_data(k, items.data(k - 1))
                    k -= 1
            items.set_data(b, t)
            return
        # boxes: the words moved
        var words: ptr[int] = ptr_at(d.meta(0))
        var w = words[a]
        if a < b:
            for k in range(a, b):
                words[k] = words[k + 1]
        else:
            var k = a
            while k > b:
                words[k] = words[k - 1]
                k -= 1
        words[b] = w

def __list_insert[T](xs: var list[T], i: int, x: own T):
    """`xs.insert(i, x)`: x before position i, as Python: a negative i
    counts from the end, and i is clamped to [0, len] (past the end
    appends).

    xs: the list.
    i: the position.
    x: the value, moved in.
    """
    var n = __list_len(xs)
    var j = i
    if j < 0:
        j = j + n
    if j < 0:
        j = 0
    if j > n:
        j = n
    __list_append(xs, x)
    if j < n:
        __list_shift(xs, n, j)

def __list_pop_at[T](xs: var list[T], i: int) -> Option[T]:
    """`xs.pop(i)`: remove the element at position i (from the end when
    negative) and return it.

    xs: the list.
    i: the position.
    returns: Some(the element), or None when i is out of range.
    """
    var n = __list_len(xs)
    var j = i
    if j < 0:
        j = j + n
    if j < 0 or j >= n:
        return None
    if j < n - 1:
        __list_shift(xs, j, n - 1)
    return __list_pop(xs)

def __list_reserve[T](xs: var list[T], n: int):
    """Make room for n more elements (the capacity at least the length
    plus n).

    xs: the list.
    n: the elements to come (none when not positive).
    """
    unsafe:
        var d = __list_data(xs)
        var cap = d[1] + n
        if n <= 0 or cap <= d[2]:
            return
        var items: ptr[T] = ptr_at(d[0])
        if __list_raw(d, items):
            items = items.resize(cap)
        else:
            var boxes: ptr[int] = ptr_at(d[0])
            items = ptr_at(boxes.resize(cap).addr())
        d[0] = items.addr()
        d[2] = cap

def __list_clear[T](xs: var list[T]):
    """Remove every element, keeping the capacity.

    xs: the list.
    """
    unsafe:
        var d = __list_data(xs)
        var n = d[1]
        var items: ptr[T] = ptr_at(d[0])
        var raw = __list_raw(d, items)
        d[1] = 0
        for i in range(n):
            if raw:
                var old: T = items.take(i)
            else:
                var boxes: ptr[int] = ptr_at(d[0])
                var old_box: T = __from_addr(boxes[i])

def __list_clone[T](xs: list[T]) -> list[T]:
    """A deep copy: every element cloned.

    xs: the list.
    returns: the copy.
    """
    var out: list[T] = __list_new()
    unsafe:
        var d = __list_data(xs)
        for i in range(d[1]):
            __list_append(out, __clone(__list_get(xs, i)))
    return out

def __list_slice[T](xs: list[T], lo: int, hi: int) -> list[T]:
    """`xs[lo:hi]`: copies of the elements between two positions, each
    counted from the end when negative and clamped to the list (none
    when the first is not before the last), as Python's.

    xs: the list.
    lo: the first.
    hi: past the last.
    returns: the new list.
    """
    var out: list[T] = __list_new()
    var n = __list_len(xs)
    var a = lo
    var b = hi
    if a < 0:
        a = 0 if a < -n else a + n
    if a > n:
        a = n
    if b < 0:
        b = 0 if b < -n else b + n
    if b > n:
        b = n
    if b < a:
        b = a
    for i in range(a, b):
        __list_append(out, __clone(__list_get(xs, i)))
    return out

def __list_repeat[T](xs: list[T], n: int) -> list[T]:
    """`xs * n`, `n * xs`: copies of the elements, n times over (none
    when n <= 0), as Python's.

    xs: the list.
    n: the count.
    returns: the new list.
    """
    var out: list[T] = __list_new()
    var k = __list_len(xs)
    for _ in range(n):
        for i in range(k):
            __list_append(out, __clone(__list_get(xs, i)))
    return out

def __list_from[S, T](it: S) -> list[T]:
    """`list(it)`: a list of copies of an iterable's elements (the
    elements stay the iterable's).

    it: the iterable (a list, a set, a str, a range, a dict's keys, an
    iterator).
    returns: the list.
    """
    var out: list[T] = __list_new()
    var n = __iter_len(it)
    if n < 0:
        # an iterator: its items until None
        while true:
            match __iter_next(it, 0):
                case Some(x):
                    __list_append(out, x)
                case None:
                    break
        return out
    for i in range(n):
        __list_append(out, __clone(__iter_get(it, i)))
    return out

def __iter_has[S, T](it: S, x: T) -> bool:
    """`x in it` of an iterator: its items taken until one equals x.

    it: the iterator (advanced past x).
    x: the value.
    returns: whether one did.
    """
    while true:
        match __iter_next(it, 0):
            case Some(y):
                if __eq_value(y, x):
                    return true
            case None:
                return false
    return false

def __list_map[T, U](__xs: list[T], __f: fn(T) -> U) -> list[U]:
    """`xs.map(f)`: f of each element, in order.

    __xs: the list.
    __f: the function.
    returns: the new list.
    """
    var __out: list[U] = __list_new()
    for __i in range(__list_len(__xs)):
        __list_append(__out, __f(__list_get(__xs, __i)))
    return __out

def __list_filter[T](__xs: list[T], __f: fn(T) -> bool) -> list[T]:
    """`xs.filter(f)`: the elements f keeps, in order.

    __xs: the list.
    __f: the test.
    returns: the new list.
    """
    var __out: list[T] = __list_new()
    for __i in range(__list_len(__xs)):
        var __x = __list_get(__xs, __i)
        if __f(__x):
            __list_append(__out, move __x)
    return __out

def __list_fold[T, A](__xs: list[T], __init: own A, __f: fn(A, T) -> A) -> A:
    """`xs.fold(init, f)`: f of the running value and each element.

    __xs: the list.
    __init: the first running value.
    __f: the step.
    returns: the last running value.
    """
    var __acc = move __init
    for __i in range(__list_len(__xs)):
        __acc = __f(__acc, __list_get(__xs, __i))
    return __acc
