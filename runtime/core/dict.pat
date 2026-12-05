"""Dicts in Pat (typed MIR, milestone 4): the operations the compiled
modes call on a `dict[K, V]`, compiled with the program once per key and
value types, over std.ptr and the runtime's dict layout (runtime.c,
DictData). Its words: the keys' address, the values' address, the
length, the capacity, the index's address and size, two words kept
free, then the storage kinds of the keys and of the values (bytes 64 and
65: programs that walk values read them there).

The pairs are stored in insertion order, keys and values each at their
type's width (a removal moves the later pairs down one place); the index is open addressing over (hash, position) pairs,
a power of two above twice the length, probed linearly. A raw key's hash
is the runtime's (runtime.c, raw_hash: the C code probes the same
index); a box key's is the runtime's too (`__hash`). An update probes
once: `d[k] = d.get(k)... + 1`, `d[k] op= v` and `if k in d: d[k] = ...`
take the pair's position (`__dict_pos`) and read and store at it
(`__dict_get_at`, `__dict_fetch_at`, `__dict_put_at`; src/mir_lib.rs).
The names start with `__`: the backends call them, a program does not.
"""

def __dict_data[K: Hash + Eq, V](d: dict[K, V]) -> ptr[int]:
    """The dict's DictData, as words.

    d: the dict.
    returns: the address of its data.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(d))
        return ptr_at(o[2])

def __mix64(x: int) -> int:
    """The runtime's 64-bit mixer (runtime.c, mix64; splitmix64's).

    x: the bits.
    returns: them mixed.
    """
    # each logical shift: the arithmetic one, its sign bits masked off
    var h = x ^ ((x >> 30) & 17179869183)
    h = h.wrapping_mul(-4658895280553007687)
    h = h ^ ((h >> 27) & 137438953471)
    h = h.wrapping_mul(-7723592293110705685)
    return h ^ ((h >> 31) & 8589934591)

def __key_hash[K](k: K, kind: int) -> int:
    """A key's hash, as the runtime's (runtime.c, its raw and box
    hashes, under which an int and the float of the same value hash
    alike).

    k: the key.
    kind: its storage kind (a char's code).
    returns: the hash.
    """
    if kind == 98:
        return __hash(k)
    return __raw_hash(k, kind)

def __raw_hash[K](k: K, kind: int) -> int:
    """A raw key's hash at a storage kind (its box hashes the same).

    k: the key.
    kind: the storage kind (a char's code), not a box's.
    returns: the hash.
    """
    var bits = __bits(k)
    if kind == 102 or kind == 70 or kind == 101 or kind == 103:
        var f = __float_of_bits(bits)
        if isfinite(f) and f == floor(f) and f >= -9.2e18 and f <= 9.2e18:
            return __mix64(int(f))
        if f == 0.0:
            return __mix64(0)
        return __mix64(bits ^ 1540483477)
    if kind == 111:
        if bits != 0:
            return __mix64(65537)
        return __mix64(65536)
    if kind == 99:
        return __mix64(196608 + bits)
    return __mix64(bits)

def __float_of_bits(bits: int) -> float:
    """The double whose bits these are.

    bits: the bits.
    returns: the float.
    """
    var f: float = __from_bits(bits)
    return f

def __dict_kind(dd: ptr[int], at: int) -> int:
    """A storage kind of the dict (0: the keys', 1: the values').

    dd: the dict's data.
    at: which.
    returns: the kind, a char's code.
    """
    unsafe:
        # the low two bytes of word 6 (the rest is padding)
        return (dd[8] >> (8 * at)) & 255

def __dict_new[K: Hash + Eq, V]() -> dict[K, V]:
    """An empty dict, storing K's and V's storage kinds.

    returns: the dict.
    """
    unsafe:
        var keys: ptr[K] = null()
        var values: ptr[V] = null()
        var o: ptr[int] = ptr_at(__box_new(7, 0))
        var dd: ptr[int] = alloc(9)
        # the storage kinds: the low two bytes of word 6
        dd[8] = __kind(keys) | (__kind(values) << 8)
        o[2] = dd.addr()
        return __from_addr(o.addr())

def __dict_find[K](dd: ptr[int], k: K) -> int:
    """The position of a key among the pairs, or -1.

    dd: the dict's data.
    k: the key.
    returns: its position.
    """
    unsafe:
        var keys: ptr[K] = ptr_at(dd[0])
        # the keys stored at K's own kind: the kind tests fold away
        var kind = __kind(keys)
        if __dict_kind(dd, 0) != kind:
            return __dict_find_slow(dd, k)
        if dd[5] == 0:
            return -1
        var hv = __key_hash(k, kind)
        # a raw key of an integer kind (an int, a bool, a char, a fixed
        # width): its hash is a bijection (mix64), an equal hash an equal
        # key, the key itself not read (runtime.c, dict_find_bits)
        var exact = kind != 98 and kind != 102 and kind != 70 and kind != 101 and kind != 103
        # the index's words in pairs (hash, position): p is twice the
        # slot, probed with wrapping steps (no overflow: p < 2 * size)
        var index: ptr[int] = ptr_at(dd[4])
        var mask2 = dd[5] * 2 - 1
        var p = (hv & (dd[5] - 1)) * 2
        while true:
            var at = index[p.wrapping_add(1)]
            if at < 0:
                return -1
            if index[p] == hv and (exact or __equal(keys[at], k)):
                return at
            p = p.wrapping_add(2) & mask2
        return -1

def __dict_find_slow[K](dd: ptr[int], k: K) -> int:
    """`__dict_find` in a dict whose keys are stored at another kind than
    K's (built by the runtime's dynamic paths).

    dd: the dict's data.
    k: the key.
    returns: its position.
    """
    unsafe:
        var keys: ptr[K] = ptr_at(dd[0])
        var kind = __dict_kind(dd, 0)
        if dd[5] == 0:
            return -1
        var hv = __hash_of(k, kind, keys)
        var exact = kind != 98 and kind != 102 and kind != 70 and kind != 101 and kind != 103
        var index: ptr[int] = ptr_at(dd[4])
        var mask2 = dd[5] * 2 - 1
        var p = (hv & (dd[5] - 1)) * 2
        while true:
            var at = index[p.wrapping_add(1)]
            if at < 0:
                return -1
            if index[p] == hv and (exact or __equal(keys[at], k)):
                return at
            p = p.wrapping_add(2) & mask2
        return -1

def __hash_of[K](k: K, kind: int, keys: ptr[K]) -> int:
    """A key's hash at the storage kind of its dict or set: K's own (the
    kind tests fold away) unless the container was built with another.

    k: the key.
    kind: the container's storage kind.
    keys: its keys, at K.
    returns: the hash.
    """
    if kind == __kind(keys):
        return __key_hash(k, __kind(keys))
    return __key_hash(k, kind)

def __dict_index_put(dd: ptr[int], hv: int, at: int):
    """Put a pair's position in the index (a free slot exists).

    dd: the dict's data.
    hv: the key's hash.
    at: the position.
    """
    unsafe:
        var index: ptr[int] = ptr_at(dd[4])
        var mask2 = dd[5] * 2 - 1
        var p = (hv & (dd[5] - 1)) * 2
        while index[p.wrapping_add(1)] >= 0:
            p = p.wrapping_add(2) & mask2
        index[p] = hv
        index[p.wrapping_add(1)] = at

def __dict_index_grow(dd: ptr[int]):
    """Keep the index above twice the pair count (rebuilt from the
    stored hashes when it grows: no key is read).

    dd: the dict's data.
    """
    unsafe:
        if (dd[2] + 1) * 2 <= dd[5]:
            return
        var cap = 16
        if dd[5] > 0:
            cap = dd[5] * 2
        while (dd[2] + 1) * 2 > cap:
            cap = cap * 2
        var old: ptr[int] = ptr_at(dd[4])
        var old_cap = dd[5]
        var index: ptr[int] = alloc(2 * cap)
        for i in range(cap):
            index[2 * i + 1] = -1
        dd[4] = index.addr()
        dd[5] = cap
        for i in range(old_cap):
            if old[2 * i + 1] >= 0:
                __dict_index_put(dd, old[2 * i], old[2 * i + 1])
        if old_cap > 0:
            old.free()

def __dict_put[K: Hash + Eq, V](d: var dict[K, V], k: own K, v: own V):
    """`d[k] = v`: the value replaced, or the pair appended.

    d: the dict.
    k: the key.
    v: the value.
    """
    unsafe:
        var at = __dict_find(__dict_data(d), k)
        __dict_put_at(d, k, at, v)

def __dict_pos[K: Hash + Eq, V](d: dict[K, V], k: K) -> int:
    """The position of a key among the pairs, or -1: an update's one
    probe (src/mir_lib.rs), its reads and its store at it after.

    d: the dict.
    k: the key.
    returns: its position.
    """
    unsafe:
        return __dict_find(__dict_data(d), k)

def __dict_put_at[K: Hash + Eq, V](d: var dict[K, V], k: own K, at: int, v: own V):
    """`d[k] = v` at the key's position (`__dict_pos`, the dict not
    changed since): the value replaced, or (-1) the pair appended.

    d: the dict.
    k: the key.
    at: its position, or -1.
    v: the value.
    """
    unsafe:
        if at >= 0:
            var values: ptr[V] = ptr_at(__dict_data(d)[1])
            var old = values.take(at)
            values[at] = v
        else:
            __dict_append_slow(d, k, v)

def __dict_append_slow[K: Hash + Eq, V](d: var dict[K, V], k: own K, v: own V):
    """Append a pair whose key is absent (out of line: the arrays and the
    index grown when full).

    d: the dict.
    k: the key.
    v: the value.
    """
    unsafe:
        var dd = __dict_data(d)
        var n = dd[2]
        if n == dd[3]:
            var cap = 4
            if n > 0:
                cap = n * 2
            var keys: ptr[K] = ptr_at(dd[0])
            var values: ptr[V] = ptr_at(dd[1])
            dd[0] = keys.resize(cap).addr()
            dd[1] = values.resize(cap).addr()
            dd[3] = cap
        __dict_index_grow(dd)
        var keys: ptr[K] = ptr_at(dd[0])
        var values: ptr[V] = ptr_at(dd[1])
        var hv = __hash_of(k, __dict_kind(dd, 0), keys)
        keys[n] = k
        values[n] = v
        __dict_index_put(dd, hv, n)
        dd[2] = n + 1

def __dict_fetch[K: Hash + Eq + Display, V](d: dict[K, V], k: K) -> V:
    """`d[k]`: the value, or a KeyError panic.

    d: the dict.
    k: the key.
    returns: the value.
    """
    unsafe:
        return __dict_fetch_at(d, k, __dict_find(__dict_data(d), k))

def __dict_fetch_at[K: Hash + Eq + Display, V](d: dict[K, V], k: K, at: int) -> V:
    """`d[k]` at the key's position (`__dict_pos`): the value, or (-1) a
    KeyError panic.

    d: the dict.
    k: the key.
    at: its position, or -1.
    returns: the value.
    """
    unsafe:
        if at < 0:
            panic(f"KeyError: key not found: {k}")
        var values: ptr[V] = ptr_at(__dict_data(d)[1])
        return values[at]

def __dict_get[K: Hash + Eq, V](d: dict[K, V], k: K) -> Option[V]:
    """`d.get(k)`: a copy of the value, if the key is there.

    d: the dict.
    k: the key.
    returns: Some(the value's copy), or None.
    """
    unsafe:
        return __dict_get_at(d, __dict_find(__dict_data(d), k))

def __dict_get_at[K: Hash + Eq, V](d: dict[K, V], at: int) -> Option[V]:
    """`d.get(k)` at the key's position (`__dict_pos`): a copy of the
    value, or (-1) None.

    d: the dict.
    at: the key's position, or -1.
    returns: Some(the value's copy), or None.
    """
    unsafe:
        if at < 0:
            return None
        var values: ptr[V] = ptr_at(__dict_data(d)[1])
        return Some(__clone(values[at]))

def __dict_has[K: Hash + Eq, V](d: dict[K, V], k: K) -> bool:
    """`k in d`.

    d: the dict.
    k: the key.
    returns: whether the key is there.
    """
    unsafe:
        return __dict_find(__dict_data(d), k) >= 0

def __dict_len[K: Hash + Eq, V](d: dict[K, V]) -> int:
    """The pairs' count (a loop over the dict reads it once).

    d: the dict.
    returns: how many pairs.
    """
    unsafe:
        return __dict_data(d)[2]

def __dict_key_at[K: Hash + Eq, V](d: dict[K, V], i: int) -> K:
    """The key of a pair, in insertion order: a loop's (a copy: the key
    stays the dict's).

    d: the dict.
    i: the pair's position.
    returns: the key.
    """
    unsafe:
        var keys: ptr[K] = ptr_at(__dict_data(d)[0])
        return __clone(keys[i])

def __dict_value_at[K: Hash + Eq, V](d: dict[K, V], i: int) -> V:
    """The value of a pair, in insertion order: a loop's (a copy, as
    `d.values()` gives).

    d: the dict.
    i: the pair's position.
    returns: the value.
    """
    unsafe:
        var values: ptr[V] = ptr_at(__dict_data(d)[1])
        return __clone(values[i])

def __dict_keys[K: Hash + Eq, V](d: dict[K, V]) -> list[K]:
    """`d.keys()`: the keys, in insertion order.

    d: the dict.
    returns: a new list of them.
    """
    var out: list[K] = __list_new()
    unsafe:
        var dd = __dict_data(d)
        var keys: ptr[K] = ptr_at(dd[0])
        for i in range(dd[2]):
            __list_append(out, keys[i])
    return out

def __dict_values[K: Hash + Eq, V](d: dict[K, V]) -> list[V]:
    """`d.values()`: copies of the values, in insertion order.

    d: the dict.
    returns: a new list of them.
    """
    var out: list[V] = __list_new()
    unsafe:
        var dd = __dict_data(d)
        var values: ptr[V] = ptr_at(dd[1])
        for i in range(dd[2]):
            __list_append(out, __clone(values[i]))
    return out

def __dict_items[K: Hash + Eq, V](d: dict[K, V]) -> list[(K, V)]:
    """`d.items()`: (key, a copy of the value) pairs, in insertion order;
    keys and values of one raw kind make packed tuples (no box for
    either, as the runtime builds them).

    d: the dict.
    returns: a new list of them.
    """
    var out: list[(K, V)] = __list_new()
    unsafe:
        var dd = __dict_data(d)
        var keys: ptr[K] = ptr_at(dd[0])
        var values: ptr[V] = ptr_at(dd[1])
        var kind = __dict_kind(dd, 0)
        var packed = kind != 98 and kind == __dict_kind(dd, 1)
        for i in range(dd[2]):
            if packed:
                __list_append(out, __pair_packed(keys[i], values[i], kind))
            else:
                __list_append(out, (keys[i], __clone(values[i])))
    return out

def __pair_packed[K, V](k: own K, v: own V, kind: int) -> (K, V):
    """A tuple of two raw values of one storage kind, stored like a list
    of that kind (runtime.c: a tuple is a list box tagged as one).

    k: the first.
    v: the second.
    kind: their storage kind.
    returns: the tuple.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__box_new(16, 0))
        var td: ptr[int] = alloc(6)
        td[3] = kind
        var a: ptr[K] = alloc(2)
        a[0] = k
        var b: ptr[V] = ptr_at(a.offset(1).addr())
        b[0] = v
        td[0] = a.addr()
        td[1] = 2
        td[2] = 2
        o[2] = td.addr()
        return __from_addr(o.addr())

def __dict_remove[K: Hash + Eq, V](d: var dict[K, V], k: K) -> Option[V]:
    """`d.remove(k)`: the pair taken out, the later pairs moved down one
    place (the order kept), the index's positions above it lowered.

    d: the dict.
    k: the key.
    returns: Some(its value), or None when the key is absent.
    """
    unsafe:
        var at = __dict_find(__dict_data(d), k)
        if at < 0:
            return None
        return Some(__dict_remove_at_slow(d, k, at))

def __dict_remove_at_slow[K: Hash + Eq, V](d: var dict[K, V], k: K, at: int) -> V:
    """Take out the pair at a position (out of line: a removal moves the
    later pairs).

    d: the dict.
    k: the pair's key.
    at: its position.
    returns: its value.
    """
    unsafe:
        var dd = __dict_data(d)
        var n = dd[2]
        var keys: ptr[K] = ptr_at(dd[0])
        var values: ptr[V] = ptr_at(dd[1])
        var kind = __dict_kind(dd, 0)
        __dict_index_delete(dd, __dict_slot(dd, __hash_of(k, kind, keys), at))
        if (n - 1 - at) * 4 >= dd[5]:
            # many pairs move: one pass over the index (no key read)
            var index: ptr[int] = ptr_at(dd[4])
            for i in range(dd[5]):
                if index[2 * i + 1] > at:
                    index[2 * i + 1] = index[2 * i + 1] - 1
        else:
            for j in range(at + 1, n):
                var p = __dict_slot(dd, __hash_of(keys[j], kind, keys), j)
                var index: ptr[int] = ptr_at(dd[4])
                index[2 * p + 1] = j - 1
        var old_key = keys.take(at)
        var v = values.take(at)
        for j in range(at, n - 1):
            keys[j] = keys.take(j + 1)
            values[j] = values.take(j + 1)
        dd[2] = n - 1
        return v

def __dict_clear[K: Hash + Eq, V](d: var dict[K, V]):
    """`d.clear()`: every pair dropped in order (its key, then its
    value), the capacity and the index's size kept.

    d: the dict.
    """
    unsafe:
        var dd = __dict_data(d)
        var n = dd[2]
        var keys: ptr[K] = ptr_at(dd[0])
        var values: ptr[V] = ptr_at(dd[1])
        dd[2] = 0
        var index: ptr[int] = ptr_at(dd[4])
        for i in range(dd[5]):
            index[2 * i + 1] = -1
        for i in range(n):
            var old_value = values.take(i)
            var old_key = keys.take(i)

def __dict_slot(dd: ptr[int], hv: int, at: int) -> int:
    """The index slot holding a pair's position.

    dd: the dict's data.
    hv: the pair's key's hash.
    at: the position (in the index).
    returns: the slot.
    """
    unsafe:
        var index: ptr[int] = ptr_at(dd[4])
        var mask = dd[5] - 1
        var p = hv & mask
        while index[2 * p + 1] != at:
            p = (p + 1) & mask
        return p

def __dict_index_delete(dd: ptr[int], slot: int):
    """Empty a slot of the index, the entries after it in its probe run
    moved back (backward shift: every key stays reachable from its
    hash's slot, no tombstone).

    dd: the dict's data.
    slot: the slot.
    """
    unsafe:
        var index: ptr[int] = ptr_at(dd[4])
        var mask = dd[5] - 1
        var i = slot
        var j = slot
        while true:
            j = (j + 1) & mask
            if index[2 * j + 1] < 0:
                break
            # the entry at j moves to i unless its hash's slot lies
            # after i (cyclically) on the way to j
            var home = index[2 * j] & mask
            if ((j - home) & mask) >= ((j - i) & mask):
                index[2 * i] = index[2 * j]
                index[2 * i + 1] = index[2 * j + 1]
                i = j
        index[2 * i + 1] = -1
