# names: Arc Rc Mutex RwLock Channel Atomic set_threads yield_now
# calls: fs fmt
"""std.sync in Pat (typed MIR, milestone 19) for the compiled modes (the
interpreter keeps its own, the reference): `Arc`, `Rc`, `Mutex`,
`RwLock` and their guards, at the inner value's type. Each is a box
whose words after the box's three hold the value and its storage kind
(the kind of a `ptr[T]`, 98 for a box): an Arc or Rc (tag 18) those
two; a Mutex (19) or an RwLock (20) its lock's handle third. A guard
(21) holds its lock's box (retained) and the handle of the hold. A
Channel (38) holds its queue's handle in the box's third word, an
Atomic (39) its value. The C platform layer keeps the locks:
`pat_lock_new` (a pthread mutex and rwlock, and whether a task panicked
holding them) and `pat_lock_acquire` (block, register the hold for a
panic to release and poison); the channels: `pat_chan_*` (a ring of the
items' words behind a mutex, the waits helping the pool); the atomics:
`pat_atomic_*`. platform.c destroys the boxes (a guard's drop unlocks, a
channel's releases the items queued). The MIR rewrite (src/
mir_lib.rs) calls these where a program constructs, locks, reads or
writes, and where an Arc or a guard is seen through (`g[i]`, `g.len()`,
`r.hits`, `for x in g`). The names start with `__`: the backends call
them, a program does not."""

extern "C":
    fn __c_pat_lock_new(rw: int) -> int
    fn __c_pat_lock_acquire(lock: int, kind: int) -> int
    fn __c_pat_set_threads(n: int)
    fn __c_pat_yield_now()
    fn __c_pat_chan_new(bound: int, kind: int) -> int
    fn __c_pat_chan_reserve(c: int) -> int
    fn __c_pat_chan_commit(c: int)
    fn __c_pat_chan_take(c: int, block: int) -> int
    fn __c_pat_chan_taken(c: int)
    fn __c_pat_chan_close(c: int)
    fn __c_pat_chan_len(c: int) -> int
    fn __c_pat_atomic_load(a: int) -> int
    fn __c_pat_atomic_store(a: int, v: int)
    fn __c_pat_atomic_add(a: int, d: int) -> int
    fn __c_pat_atomic_cas(a: int, expected: int, v: int) -> int
    fn __c_pat_future_event_new() -> ptr[uint8]
    fn __c_pat_future_event_free(e: ptr[uint8])
    fn __c_pat_future_event_set(e: ptr[uint8])
    fn __c_pat_future_event_clear(e: ptr[uint8])
    fn __c_pat_future_event_is_set(e: ptr[uint8]) -> int
    fn __c_pat_future_event_wait(e: ptr[uint8])

def __future_yield_now():
    """`yield_now()` (std.future)."""
    unsafe:
        __c_pat_yield_now()

def __event_new() -> ptr[uint8]:
    """A new Event's state (std.future, runtime/std/future.pat): not set,
    nobody waiting.

    returns: its handle.
    """
    unsafe:
        return __c_pat_future_event_new()

def __event_free(e: ptr[uint8]):
    """An Event's state let go.

    e: its handle.
    """
    unsafe:
        __c_pat_future_event_free(e)

def __event_set(e: ptr[uint8]):
    """Set an Event: every future waiting on it is woken.

    e: its handle.
    """
    unsafe:
        __c_pat_future_event_set(e)

def __event_clear(e: ptr[uint8]):
    """Clear an Event.

    e: its handle.
    """
    unsafe:
        __c_pat_future_event_clear(e)

def __event_is_set(e: ptr[uint8]) -> bool:
    """Is an Event set?

    e: its handle.
    returns: whether it is.
    """
    unsafe:
        return __c_pat_future_event_is_set(e) != 0

def __event_wait(e: ptr[uint8]):
    """Wait until an Event is set: at once when it is, else the running
    future suspends until `set` wakes it.

    e: its handle.
    """
    unsafe:
        __c_pat_future_event_wait(e)

def __task_set_threads(n: int):
    """`set_threads(n)` (std.task).

    n: the pool's threads, at least 1.
    """
    unsafe:
        __c_pat_set_threads(n)

def __sync_box[T](tag: int, x: own T, words: int) -> ptr[int]:
    """A box of a tag holding a value, with room for more words.

    tag: the box's tag.
    x: the value (moved in).
    words: the words after the box's.
    returns: the box, as words.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__box_new(tag, words * 8))
        var v: ptr[T] = ptr_at(o.addr() + 24)
        v[0] = x
        o[4] = __kind(v)
        return o

def __arc_new[T](x: own T) -> Arc[T]:
    """`Arc(x)`.

    x: the value shared.
    returns: the Arc.
    """
    unsafe:
        var o = __sync_box(18, x, 2)
        return __from_addr(o.addr())

def __rc_new[T](x: own T) -> Rc[T]:
    """`Rc(x)`.

    x: the value shared.
    returns: the Rc.
    """
    unsafe:
        var o = __sync_box(18, x, 2)
        return __from_addr(o.addr())

def __mutex_new[T](x: own T) -> Mutex[T]:
    """`Mutex(x)`.

    x: the value guarded.
    returns: the Mutex.
    """
    unsafe:
        var o = __sync_box(19, x, 3)
        o[5] = __c_pat_lock_new(0)
        return __from_addr(o.addr())

def __rwlock_new[T](x: own T) -> RwLock[T]:
    """`RwLock(x)`.

    x: the value guarded.
    returns: the RwLock.
    """
    unsafe:
        var o = __sync_box(20, x, 3)
        o[5] = __c_pat_lock_new(1)
        return __from_addr(o.addr())

def __sync_get[S, T](s: S) -> T:
    """The value behind an Arc or an Rc, or held by a Mutex or an RwLock.

    s: the box.
    returns: the value (a new reference).
    """
    unsafe:
        var v: ptr[T] = ptr_at(__addr(s) + 24)
        return v[0]

def __sync_share[S](s: S) -> S:
    """`a.clone()` of an Arc or an Rc: the same box, one more holder.

    s: the box.
    returns: it.
    """
    unsafe:
        __c_pat_retain(__addr(s))
        return __from_addr(__addr(s))

def __lock_guard[S, G](m: S, kind: int) -> G:
    """`m.lock()`, `m.read()`, `m.write()`: block until held.

    m: the Mutex or RwLock.
    kind: 0 a mutex, 1 a read, 2 a write.
    returns: the guard (it unlocks when dropped).
    """
    unsafe:
        var mw: ptr[int] = ptr_at(__addr(m))
        var hold = __c_pat_lock_acquire(mw[5], kind)
        var o: ptr[int] = ptr_at(__box_new(21, 16))
        __c_pat_retain(mw.addr())
        o[3] = mw.addr()
        o[4] = hold
        return __from_addr(o.addr())

def __guard_get[G, T](g: G) -> T:
    """The value a guard holds: `g.get()`, and `g` seen through.

    g: the guard.
    returns: the value (a new reference).
    """
    unsafe:
        var gw: ptr[int] = ptr_at(__addr(g))
        var v: ptr[T] = ptr_at(gw[3] + 24)
        return v[0]

def __guard_set[G, T](g: G, x: own T):
    """`g.set(x)`: replace the value a guard holds.

    g: the guard.
    x: the new value (moved in).
    """
    unsafe:
        var gw: ptr[int] = ptr_at(__addr(g))
        var v: ptr[T] = ptr_at(gw[3] + 24)
        var old = v.take(0)
        v[0] = x

def __fmt_lock[S, T](b: ptr[int], m: S, name: str):
    """A Mutex or an RwLock, written: `Mutex(<value>)`.

    b: the buffer.
    m: the lock.
    name: "Mutex" or "RwLock".
    """
    unsafe:
        var v: ptr[T] = ptr_at(__addr(m) + 24)
        __fmt_str(b, name)
        __fmt_str(b, "(")
        __fmt_value(b, v[0])
        __fmt_str(b, ")")

def __chan_new[T](bound: int) -> Channel[T]:
    """`Channel(capacity)`.

    bound: the items it may queue (0: no bound).
    returns: the channel.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__box_new(38, 0))
        var k: ptr[T] = ptr_at(o.addr())
        o[2] = __c_pat_chan_new(bound, __kind(k))
        return __from_addr(o.addr())

def __chan_send[T](c: Channel[T], x: own T):
    """`c.send(x)`: queue an item, waiting while the channel is full.

    c: the channel.
    x: the item (moved in).
    """
    unsafe:
        var w: ptr[int] = ptr_at(__addr(c))
        var slot: ptr[T] = ptr_at(__c_pat_chan_reserve(w[2]))
        slot[0] = x
        __c_pat_chan_commit(w[2])

def __chan_recv[T](c: Channel[T], block: int) -> Option[T]:
    """`c.recv()` (waiting while the channel is empty and open) and
    `c.try_recv()`: the oldest item.

    c: the channel.
    block: 1 to wait, 0 not to.
    returns: the item, or None.
    """
    unsafe:
        var w: ptr[int] = ptr_at(__addr(c))
        var a = __c_pat_chan_take(w[2], block)
        if a == 0:
            return None
        var slot: ptr[T] = ptr_at(a)
        var x = slot.take(0)
        __c_pat_chan_taken(w[2])
        return Some(x)

def __chan_close[T](c: Channel[T]):
    """`c.close()`.

    c: the channel.
    """
    unsafe:
        var w: ptr[int] = ptr_at(__addr(c))
        __c_pat_chan_close(w[2])

def __chan_len[T](c: Channel[T]) -> int:
    """`c.len()`: the items queued.

    c: the channel.
    returns: their count.
    """
    unsafe:
        var w: ptr[int] = ptr_at(__addr(c))
        return __c_pat_chan_len(w[2])

def __fmt_chan[T](b: ptr[int], c: Channel[T]):
    """A channel, written: `Channel(<items queued>)`.

    b: the buffer.
    c: the channel.
    """
    __fmt_str(b, "Channel(")
    __fmt_int(b, __chan_len(c))
    __fmt_str(b, ")")

def __atomic_new(x: int) -> Atomic:
    """`Atomic(x)`.

    x: the value.
    returns: the Atomic.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__box_new(39, 0))
        o[2] = x
        return __from_addr(o.addr())

def __atomic_load(a: Atomic) -> int:
    """`a.load()`.

    a: the Atomic.
    returns: its value.
    """
    unsafe:
        return __c_pat_atomic_load(__addr(a) + 16)

def __atomic_store(a: Atomic, v: int):
    """`a.store(v)`.

    a: the Atomic.
    v: its new value.
    """
    unsafe:
        __c_pat_atomic_store(__addr(a) + 16, v)

def __atomic_add(a: Atomic, d: int) -> int:
    """`a.add(d)`.

    a: the Atomic.
    d: the amount added.
    returns: the value before.
    """
    unsafe:
        return __c_pat_atomic_add(__addr(a) + 16, d)

def __atomic_compare_exchange(a: Atomic, expected: int, v: int) -> bool:
    """`a.compare_exchange(expected, v)`.

    a: the Atomic.
    expected: the value it must hold.
    v: its new value.
    returns: whether it held `expected` (and now holds `v`).
    """
    unsafe:
        return __c_pat_atomic_cas(__addr(a) + 16, expected, v) != 0

def __fmt_atomic(b: ptr[int], a: Atomic):
    """An Atomic, written: `Atomic(<value>)`.

    b: the buffer.
    a: the Atomic.
    """
    __fmt_str(b, "Atomic(")
    __fmt_int(b, __atomic_load(a))
    __fmt_str(b, ")")
