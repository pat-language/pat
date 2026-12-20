"""Equality and copies of the containers in Pat (typed MIR, milestone 9):
`==` and `!=` of lists, tuples, sets, dicts, `Option` and `Result`, and
the deep copy of a dict, a set, a tuple, an `Option` or a `Result`, at
their element types (the interpreter compares and copies its own values,
the reference). `__eq_value(a, b)` and `__clone(x)` are the compiler's:
the MIR rewrite (src/mir_lib.rs) turns them into the comparison or copy
of the values' type — native for a scalar, `__str_eq` for a string, an
instance here for a container, the runtime's for anything else. The
names start with `__`: the backends call them, a program does not."""

extern "C":
    fn __c_pat_type_named(name: str) -> int

def __list_eq[T](a: list[T], b: list[T]) -> bool:
    """Same length, equal elements in order.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    unsafe:
        var n = __list_data(a)[1]
        if n != __list_data(b)[1]:
            return false
        for i in range(n):
            if not __eq_value(__list_get(a, i), __list_get(b, i)):
                return false
        return true

def __list_has[T](xs: list[T], x: T) -> bool:
    """`x in xs`: an element equal to x.

    xs: the list.
    x: the value.
    returns: whether there is one.
    """
    unsafe:
        for i in range(__list_data(xs)[1]):
            if __eq_value(__list_get(xs, i), x):
                return true
        return false

def __set_eq[T: Hash + Eq](a: set[T], b: set[T]) -> bool:
    """Same length, every element of one in the other (order aside).

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    if len(a) != len(b):
        return false
    for x in a:
        if not __set_has(b, x):
            return false
    return true

def __dict_eq[K: Hash + Eq, V](a: dict[K, V], b: dict[K, V]) -> bool:
    """Same length, every key of one in the other with an equal value.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    unsafe:
        var da = __dict_data(a)
        var db = __dict_data(b)
        if da[2] != db[2]:
            return false
        var keys: ptr[K] = ptr_at(da[0])
        var va: ptr[V] = ptr_at(da[1])
        var vb: ptr[V] = ptr_at(db[1])
        for i in range(da[2]):
            var j = __dict_find(db, keys[i])
            if j < 0:
                return false
            if not __eq_value(va[i], vb[j]):
                return false
        return true

def __option_eq[T](a: Option[T], b: Option[T]) -> bool:
    """Both None, or both Some of equal values.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    match a:
        case Some(x):
            match b:
                case Some(y):
                    return __eq_value(x, y)
                case None:
                    return false
        case None:
            return b.is_none()

def __result_eq[T, E](a: Result[T, E], b: Result[T, E]) -> bool:
    """Both Ok or both Err, of equal values.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    match a:
        case Ok(x):
            match b:
                case Ok(y):
                    return __eq_value(x, y)
                case Err(f):
                    return false
        case Err(e):
            match b:
                case Ok(y):
                    return false
                case Err(f):
                    return __eq_value(e, f)

def __tuple2_eq[A, B](a: (A, B), b: (A, B)) -> bool:
    """Equal fields.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    return __eq_value(a[0], b[0]) and __eq_value(a[1], b[1])

def __tuple3_eq[A, B, C](a: (A, B, C), b: (A, B, C)) -> bool:
    """Equal fields.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    return __eq_value(a[0], b[0]) and __eq_value(a[1], b[1]) and __eq_value(a[2], b[2])

def __dict_clone[K: Hash + Eq, V](d: dict[K, V]) -> dict[K, V]:
    """A deep copy: every key and value cloned, in order.

    d: the dict.
    returns: the copy.
    """
    var out: dict[K, V] = __dict_new()
    unsafe:
        var dd = __dict_data(d)
        var keys: ptr[K] = ptr_at(dd[0])
        var values: ptr[V] = ptr_at(dd[1])
        for i in range(dd[2]):
            __dict_put(out, __clone(keys[i]), __clone(values[i]))
    return out

def __set_clone[T: Hash + Eq](s: set[T]) -> set[T]:
    """A deep copy: every element cloned, in order.

    s: the set.
    returns: the copy.
    """
    var out: set[T] = __set_new()
    for x in s:
        __set_add(out, __clone(x))
    return out

def __option_clone[T](o: Option[T]) -> Option[T]:
    """A deep copy.

    o: the option.
    returns: None, or Some of the value's copy.
    """
    match o:
        case Some(x):
            return Some(__clone(x))
        case None:
            return None

def __result_clone[T, E](r: Result[T, E]) -> Result[T, E]:
    """A deep copy.

    r: the result.
    returns: Ok or Err of the value's copy.
    """
    match r:
        case Ok(x):
            return Ok(__clone(x))
        case Err(e):
            return Err(__clone(e))

def __tuple2_clone[A, B](t: (A, B)) -> (A, B):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (__clone(t[0]), __clone(t[1]))

def __tuple3_clone[A, B, C](t: (A, B, C)) -> (A, B, C):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (__clone(t[0]), __clone(t[1]), __clone(t[2]))

def __tuple4_clone[A, B, C, D](t: (A, B, C, D)) -> (A, B, C, D):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (__clone(t[0]), __clone(t[1]), __clone(t[2]), __clone(t[3]))

def __tuple5_clone[A, B, C, D, E](t: (A, B, C, D, E)) -> (A, B, C, D, E):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (__clone(t[0]), __clone(t[1]), __clone(t[2]), __clone(t[3]), __clone(t[4]))

def __tuple6_clone[A, B, C, D, E, F](t: (A, B, C, D, E, F)) -> (A, B, C, D, E, F):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (
        __clone(t[0]),
        __clone(t[1]),
        __clone(t[2]),
        __clone(t[3]),
        __clone(t[4]),
        __clone(t[5]),
    )

def __tuple7_clone[A, B, C, D, E, F, G](t: (A, B, C, D, E, F, G)) -> (A, B, C, D, E, F, G):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (
        __clone(t[0]),
        __clone(t[1]),
        __clone(t[2]),
        __clone(t[3]),
        __clone(t[4]),
        __clone(t[5]),
        __clone(t[6]),
    )

def __tuple8_clone[A, B, C, D, E, F, G, H](t: (A, B, C, D, E, F, G, H)) -> (A, B, C, D, E, F, G, H):
    """A deep copy.

    t: the tuple.
    returns: its fields' copies.
    """
    return (
        __clone(t[0]),
        __clone(t[1]),
        __clone(t[2]),
        __clone(t[3]),
        __clone(t[4]),
        __clone(t[5]),
        __clone(t[6]),
        __clone(t[7]),
    )

def __error_message[E](e: E) -> str:
    """`e.message()` of a builtin error (IoError, ValueError, ...).

    e: the error.
    returns: its message.
    """
    unsafe:
        # the box's word 2 is runtime.c's ExceptionData: the type's name,
        # then the message (C strings)
        var o: ptr[int] = ptr_at(__addr(e))
        var x: ptr[int] = ptr_at(o[2])
        var m: ptr[uint8] = ptr_at(x[1])
        return __str_make(m, __c_strlen(m))

def __range_len(r: range) -> int:
    """The number of values of a range (runtime.c, range_len: the span
    and the step's size in unsigned 64 bits), saturated at the largest
    int.

    r: the range.
    returns: its length.
    """
    unsafe:
        # the box's word 2: the RangeData (start, stop, step)
        var o: ptr[int] = ptr_at(__addr(r))
        var d: ptr[int] = ptr_at(o[2])
        var start = d[0]
        var stop = d[1]
        var step = d[2]
        if step > 0:
            if stop <= start:
                return 0
            var span: uint64 = __from_bits(stop.wrapping_sub(start))
            var size: uint64 = __from_bits(step)
            return __range_count((span - 1) / size)
        if start <= stop:
            return 0
        var span: uint64 = __from_bits(start.wrapping_sub(stop))
        var size: uint64 = __from_bits(0.wrapping_sub(step))
        return __range_count((span - 1) / size)

def __range_count(last: uint64) -> int:
    """A range's count from its last position, saturated at the largest
    int (a count beyond is never reached by an index or a loop).

    last: the last value's position.
    returns: last + 1, at most 2**63 - 1.
    """
    if last >= 9223372036854775807:
        return 9223372036854775807
    return int(last) + 1

def __range_at(r: range, i: int) -> int:
    """A range's value at a position within it.

    r: the range.
    i: the position.
    returns: start + i * step.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(r))
        var d: ptr[int] = ptr_at(o[2])
        return d[0].wrapping_add(i.wrapping_mul(d[2]))

def __type_named(name: str) -> type:
    """A type value of this name (`type(x)` at x's static type).

    name: the type's name, as the interpreter shows it.
    returns: the type value.
    """
    unsafe:
        return __from_addr(__c_pat_type_named(name))

def __type_eq(a: type, b: type) -> bool:
    """`a == b` of type values: the same name.

    a: one.
    b: the other.
    returns: whether they are equal.
    """
    unsafe:
        # the box's word 2: the name (a C string)
        var x: ptr[int] = ptr_at(__addr(a))
        var y: ptr[int] = ptr_at(__addr(b))
        var n: ptr[uint8] = ptr_at(x[2])
        var m: ptr[uint8] = ptr_at(y[2])
        var len = __c_strlen(n)
        return len == __c_strlen(m) and __str_same(n, m, len)

def __tuple_alloc(n: int) -> int:
    """A tuple box of n slots, each to be given a box by the caller (the
    backends fill it: a tuple leaving its layout).

    n: how many fields.
    returns: the box's address.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__box_new(16, 0))
        var d: ptr[int] = alloc(6)
        var items: ptr[int] = alloc(n)
        d[0] = items.addr()
        d[1] = n
        d[2] = n
        # boxes: the storage kind 'b'
        d[3] = 98
        o[2] = d.addr()
        return o.addr()

def __tuple_field[T](t: int, i: int) -> T:
    """A scalar field of a tuple box: stored at T's own kind (a packed
    tuple, runtime.c) or as a box of T.

    t: the box's address.
    i: the field.
    returns: the value.
    """
    unsafe:
        var o: ptr[int] = ptr_at(t)
        var d: ptr[int] = ptr_at(o[2])
        var items: ptr[T] = ptr_at(d[0])
        if d[3] & 255 == __kind(items):
            return items[i]
        var boxes: ptr[int] = ptr_at(d[0])
        return __unbox(boxes[i])

def __option_map[T, U](__o: Option[T], __f: fn(T) -> U) -> Option[U]:
    """`o.map(f)`: Some of f of the value, or None.

    __o: the option.
    __f: the function.
    returns: the new option.
    """
    match __o:
        case Some(__x):
            return Some(__f(__x))
        case None:
            return None

def __option_and_then[T, U](__o: Option[T], __f: fn(T) -> Option[U]) -> Option[U]:
    """`o.and_then(f)`: f of the value, or None.

    __o: the option.
    __f: the function.
    returns: its option.
    """
    match __o:
        case Some(__x):
            return __f(__x)
        case None:
            return None

def __option_or_else[T](__o: Option[T], __f: fn() -> T) -> T:
    """`o.or_else(f)`: the value, or f's.

    __o: the option.
    __f: the fallback.
    returns: the value.
    """
    match __o:
        case Some(__x):
            return __clone(__x)
        case None:
            return __f()

def __result_map[T, E, U](__r: Result[T, E], __f: fn(T) -> U) -> Result[U, E]:
    """`r.map(f)`: Ok of f of the value, or the error.

    __r: the result.
    __f: the function.
    returns: the new result.
    """
    match __r:
        case Ok(__x):
            return Ok(__f(__x))
        case Err(__e):
            return Err(__clone(__e))

def __result_map_err[T, E, F](__r: Result[T, E], __f: fn(E) -> F) -> Result[T, F]:
    """`r.map_err(f)`: the value, or Err of f of the error.

    __r: the result.
    __f: the function.
    returns: the new result.
    """
    match __r:
        case Ok(__x):
            return Ok(__clone(__x))
        case Err(__e):
            return Err(__f(__e))

def __result_and_then[T, E, U](__r: Result[T, E], __f: fn(T) -> Result[U, E]) -> Result[U, E]:
    """`r.and_then(f)`: f of the value, or the error.

    __r: the result.
    __f: the function.
    returns: its result.
    """
    match __r:
        case Ok(__x):
            return __f(__x)
        case Err(__e):
            return Err(__clone(__e))
