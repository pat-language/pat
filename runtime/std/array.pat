# names: ndarray matmul inv eigh load_npy map_npy __array_math_f __array_math_f32
# calls: fs fmt
"""Native arrays in Pat (typed MIR, milestone 16): the operations the
compiled modes call on an `ndarray[T, N]`, compiled with the program once
per element type, over std.ptr and the runtime's array layout (runtime.c,
ArrayData, twelve words: the storage kind, the rank, the size, the
extents, the strides, the offset of the first element, the elements, the
owner of a view's elements, a mapped file and its length, contiguous,
read-only).

The rank in these signatures is a placeholder: each function takes and
returns an array of any rank (every ndarray is a box to the backends),
and the MIR rewrite (src/mir_lib.rs) types each call at the array's own
type. Each element operation is T's scalar operation: an integer
overflow or a division by zero panics, a narrow float rounds.

A float16 or bfloat16 array has no `ptr[T]` in the compiled modes: its
instance is the boxed one, its elements read and written through the
runtime by storage kind (`__array_ld`, `__array_st`).
The names start with `__`: the MIR rewrite calls them, a program does
not.
"""

extern "C":
    fn __c_pat_array_box(items: int, kind: int, pos: int) -> int
    fn __c_pat_array_put(items: int, kind: int, pos: int, v: int)
    fn __c_pat_gemm(kind: int, ta: int, tb: int, m: int, n: int, k: int, x: int, lda: int, y: int, ldb: int, out: int) -> int
    fn __c_pat_eigh(n: int, a: int, w: int)
    fn __c_pat_math1_f32(f: int, x: float) -> float

def __array_words[T](a: ndarray[T, 1]) -> ptr[int]:
    """The array's ArrayData.

    a: the array.
    returns: the address of its words.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__addr(a))
        return ptr_at(o.meta(2))

def __array_width(kind: int) -> int:
    """The bytes of an element of a storage kind.

    kind: the storage kind.
    returns: 1, 2, 4 or 8.
    """
    # '1' 'B'
    if kind == 49 or kind == 66:
        return 1
    # '2' 'H' 'e' 'g'
    if kind == 50 or kind == 72 or kind == 101 or kind == 103:
        return 2
    # '4' 'I' 'F'
    if kind == 52 or kind == 73 or kind == 70:
        return 4
    return 8

def __array_ld[T](items: ptr[T], kind: int, pos: int) -> T:
    """The element at a position: T itself, or (the boxed instance) a box
    the runtime makes from the storage kind.

    items: the elements.
    kind: their storage kind.
    pos: the position.
    returns: the element.
    """
    unsafe:
        if __kind(items) == 98:
            return __from_addr(__c_pat_array_box(items.addr(), kind, pos))
        return items.data(pos)

def __array_st[T](items: ptr[T], kind: int, pos: int, x: own T):
    """Store an element at a position.

    items: the elements.
    kind: their storage kind.
    pos: the position.
    x: the element.
    """
    unsafe:
        if __kind(items) == 98:
            var b = __box(x)
            __c_pat_array_put(items.addr(), kind, pos, b)
            __c_pat_release(b)
            return
        items.set_data(pos, x)

def __array_box[T](d: ptr[int]) -> ndarray[T, 1]:
    """An array box holding an ArrayData.

    d: the words.
    returns: the array.
    """
    unsafe:
        var o: ptr[int] = ptr_at(__box_new(37, 0))
        o[2] = d.addr()
        return __from_addr(o.addr())

def __array_alloc[T](kind: int, rank: int, shape: ptr[int]) -> ndarray[T, 1]:
    """A new contiguous array of zeros.

    kind: the storage kind.
    rank: the dimensions.
    shape: the extents (copied).
    returns: the array.
    """
    unsafe:
        var d: ptr[int] = alloc(12)
        var sh: ptr[int] = alloc(rank)
        var st: ptr[int] = alloc(rank)
        # the count, the strides (a zero extent counted as one, as
        # NumPy's check does) and the bytes all fit in an int
        var size = 1
        var span = 1
        for i in range(rank):
            var e = shape[i]
            if e < 0:
                panic("RuntimeError: a negative ndarray extent")
            if e > 0 and span > 9223372036854775807 / e:
                panic("RuntimeError: ndarray too large")
            sh[i] = e
            size = size * e
            if e > 0:
                span = span * e
        var width = __array_width(kind)
        if span > 9223372036854775807 / width:
            panic("RuntimeError: ndarray too large")
        var step = 1
        var k = rank - 1
        while k >= 0:
            st[k] = step
            if sh[k] > 0:
                step = step * sh[k]
            k -= 1
        var n = size
        if n == 0:
            n = 1
        var data: ptr[uint8] = alloc(n * width)
        if data.is_null():
            panic("out of memory")
        d[0] = kind
        d[1] = rank
        d[2] = size
        d[3] = sh.addr()
        d[4] = st.addr()
        d[6] = data.addr()
        d[10] = 1
        return __array_box(d)

def __array_like[T](x: ptr[int]) -> ndarray[T, 1]:
    """A new contiguous array of zeros, of an array's kind and shape.

    x: the array's words.
    returns: the array.
    """
    unsafe:
        return __array_alloc(x[0], x[1], ptr_at(x[3]))

def __array_pos(d: ptr[int], i: int) -> int:
    """The position in the elements of the i-th element in row-major
    order.

    d: the array's words.
    i: the element's number.
    returns: its position.
    """
    unsafe:
        if d[10] != 0:
            return d[5] + i
        var sh: ptr[int] = ptr_at(d[3])
        var st: ptr[int] = ptr_at(d[4])
        var pos = d[5]
        var r = i
        var k = d[1] - 1
        while k >= 0:
            var e = sh[k]
            pos += (r % e) * st[k]
            r = r / e
            k -= 1
        return pos

def __array_contiguous(rank: int, shape: ptr[int], strides: ptr[int]) -> int:
    """Is a layout row-major without gaps (an extent of 1 has any stride)?

    rank: the dimensions.
    shape: the extents.
    strides: the strides.
    returns: 1 or 0.
    """
    unsafe:
        var step = 1
        var k = rank - 1
        while k >= 0:
            if shape[k] != 1 and strides[k] != step:
                return 0
            step = step * shape[k]
            k -= 1
        return 1

def __array_view_of[T](
    a: ndarray[T, 1],
    rank: int,
    shape: ptr[int],
    strides: ptr[int],
    offset: int,
) -> ndarray[T, 1]:
    """A view of an array's elements: it keeps their owner alive.

    a: the array.
    rank: the view's dimensions.
    shape: its extents (taken).
    strides: its strides (taken).
    offset: the position of its first element.
    returns: the view.
    """
    unsafe:
        var src = __array_words(a)
        var owner = src[7]
        if owner == 0:
            owner = __addr(a)
        var d: ptr[int] = alloc(12)
        var size = 1
        for i in range(rank):
            size = size * shape[i]
        d[0] = src[0]
        d[1] = rank
        d[2] = size
        d[3] = shape.addr()
        d[4] = strides.addr()
        d[5] = offset
        d[6] = src[6]
        d[7] = __c_pat_retain(owner)
        d[10] = __array_contiguous(rank, shape, strides)
        d[11] = src[11]
        return __array_box(d)

def __array_writable(d: ptr[int]):
    """Panic unless the array's elements may be written.

    d: the array's words.
    """
    unsafe:
        if d.meta(11) != 0:
            panic("RuntimeError: this ndarray is read-only (a mapped file, a broadcast view or a Python array)")

def __array_at(d: ptr[int], dim: int, i: int) -> int:
    """The offset of an index in a dimension (from the end when negative).

    d: the array's words.
    dim: the dimension.
    i: the index.
    returns: the index times the dimension's stride.
    """
    unsafe:
        var sh: ptr[int] = ptr_at(d.meta(3))
        var e = sh.meta(dim)
        var j = i
        if j < 0:
            j = j + e
        if j < 0 or j >= e:
            panic("IndexError: ndarray index out of bounds")
        var st: ptr[int] = ptr_at(d.meta(4))
        # (in bounds: the product is an element's offset, which fits)
        return j.wrapping_mul(st.meta(dim))

def __array_idx(e: int, stride: int, i: int) -> int:
    """The offset of an index in a dimension of extent e and a stride
    (from the end when negative): its words read before by the caller,
    ahead of any branch (a loop then keeps them in registers).

    e: the extent.
    stride: the stride.
    i: the index.
    returns: the index times the stride.
    """
    var j = i
    if j < 0:
        j = j + e
    if j < 0 or j >= e:
        panic("IndexError: ndarray index out of bounds")
    # (in bounds: the product is an element's offset, which fits)
    return j.wrapping_mul(stride)

def __array_unit1[T](a: ndarray[T, 1]) -> bool:
    """Are a rank-1 array's elements adjacent (stride 1)? A versioned
    loop's test (src/mir_lib.rs, version_loop): its unchecked accesses
    then address the elements as the C array they are.

    a: the array.
    returns: whether the stride is 1.
    """
    unsafe:
        var st: ptr[int] = ptr_at(__array_words(a).meta(4))
        return st.meta(0) == 1

def __array_wunit1[T](a: ndarray[T, 1]) -> bool:
    """Is a rank-1 array of stride 1 and writable? A versioned loop's test
    for an array it stores into (its unchecked stores then skip the
    read-only check).

    a: the array.
    returns: whether the stride is 1 and the array writable.
    """
    unsafe:
        var d = __array_words(a)
        var st: ptr[int] = ptr_at(d.meta(4))
        return st.meta(0) == 1 and d.meta(11) == 0

def __array_uget1[T](a: ndarray[T, 1], i: int) -> T:
    """`a[i]` of a rank-1 array of stride 1, i known in bounds and not
    negative (a versioned loop's: src/mir_lib.rs, version_loop): no check.

    a: the array.
    i: the index.
    returns: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        return __array_ld(items, d.meta(0), d.meta(5).wrapping_add(i))

def __array_uset1[T](a: ndarray[T, 1], i: int, x: own T):
    """`a[i] = x` of a rank-1 array of stride 1 and writable (a versioned
    loop's test: __array_wunit1), i known in bounds and not negative: no
    check.

    a: the array.
    i: the index.
    x: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        __array_st(items, d.meta(0), d.meta(5).wrapping_add(i), x)

def __array_get1[T](a: ndarray[T, 1], i: int) -> T:
    """`a[i]` of a rank-1 array.

    a: the array.
    i: the index.
    returns: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        var kind = d.meta(0)
        var off = d.meta(5)
        var sh: ptr[int] = ptr_at(d.meta(3))
        var st: ptr[int] = ptr_at(d.meta(4))
        var e0 = sh.meta(0)
        var s0 = st.meta(0)
        return __array_ld(items, kind, off.wrapping_add(__array_idx(e0, s0, i)))

def __array_get2[T](a: ndarray[T, 1], i: int, j: int) -> T:
    """`a[i, j]` of a rank-2 array.

    a: the array.
    i: the first index.
    j: the second.
    returns: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        var kind = d.meta(0)
        var off = d.meta(5)
        var sh: ptr[int] = ptr_at(d.meta(3))
        var st: ptr[int] = ptr_at(d.meta(4))
        var e0 = sh.meta(0)
        var s0 = st.meta(0)
        var e1 = sh.meta(1)
        var s1 = st.meta(1)
        return __array_ld(
            items,
            kind,
            off.wrapping_add(__array_idx(e0, s0, i)).wrapping_add(__array_idx(e1, s1, j)),
        )

def __array_get3[T](a: ndarray[T, 1], i: int, j: int, k: int) -> T:
    """`a[i, j, k]` of a rank-3 array.

    a: the array.
    i: the first index.
    j: the second.
    k: the third.
    returns: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        return __array_ld(
            items,
            d.meta(0),
            d.meta(5).wrapping_add(__array_at(d, 0, i)).wrapping_add(__array_at(d, 1, j)).wrapping_add(
                __array_at(d, 2, k),
            ),
        )

def __array_getn[T](a: ndarray[T, 1], idx: list[int]) -> T:
    """An element of an array of any rank, one index a dimension.

    a: the array.
    idx: the indices.
    returns: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        var pos = d.meta(5)
        for k in range(len(idx)):
            pos += __array_at(d, k, idx[k])
        return __array_ld(items, d.meta(0), pos)

def __array_set1[T](a: ndarray[T, 1], i: int, x: own T):
    """`a[i] = x` of a rank-1 array.

    a: the array.
    i: the index.
    x: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        var kind = d.meta(0)
        var off = d.meta(5)
        var sh: ptr[int] = ptr_at(d.meta(3))
        var st: ptr[int] = ptr_at(d.meta(4))
        var e0 = sh.meta(0)
        var s0 = st.meta(0)
        var ro = d.meta(11)
        if ro != 0:
            panic("RuntimeError: this ndarray is read-only (a mapped file, a broadcast view or a Python array)")
        __array_st(items, kind, off.wrapping_add(__array_idx(e0, s0, i)), x)

def __array_set2[T](a: ndarray[T, 1], i: int, j: int, x: own T):
    """`a[i, j] = x` of a rank-2 array.

    a: the array.
    i: the first index.
    j: the second.
    x: the element.
    """
    unsafe:
        var d = __array_words(a)
        var items: ptr[T] = ptr_at(d.meta(6))
        var kind = d.meta(0)
        var off = d.meta(5)
        var sh: ptr[int] = ptr_at(d.meta(3))
        var st: ptr[int] = ptr_at(d.meta(4))
        var e0 = sh.meta(0)
        var s0 = st.meta(0)
        var e1 = sh.meta(1)
        var s1 = st.meta(1)
        var ro = d.meta(11)
        if ro != 0:
            panic("RuntimeError: this ndarray is read-only (a mapped file, a broadcast view or a Python array)")
        __array_st(
            items,
            kind,
            off.wrapping_add(__array_idx(e0, s0, i)).wrapping_add(__array_idx(e1, s1, j)),
            x,
        )

def __array_set3[T](a: ndarray[T, 1], i: int, j: int, k: int, x: own T):
    """`a[i, j, k] = x` of a rank-3 array.

    a: the array.
    i: the first index.
    j: the second.
    k: the third.
    x: the element.
    """
    unsafe:
        var d = __array_words(a)
        __array_writable(d)
        var items: ptr[T] = ptr_at(d.meta(6))
        __array_st(
            items,
            d.meta(0),
            d.meta(5).wrapping_add(__array_at(d, 0, i)).wrapping_add(__array_at(d, 1, j)).wrapping_add(
                __array_at(d, 2, k),
            ),
            x,
        )

def __array_setn[T](a: ndarray[T, 1], idx: list[int], x: own T):
    """Store an element of an array of any rank, one index a dimension.

    a: the array.
    idx: the indices.
    x: the element.
    """
    unsafe:
        var d = __array_words(a)
        __array_writable(d)
        var items: ptr[T] = ptr_at(d.meta(6))
        var pos = d.meta(5)
        for k in range(len(idx)):
            pos += __array_at(d, k, idx[k])
        __array_st(items, d.meta(0), pos, x)

def __array_view[T](a: ndarray[T, 1], spec: list[int]) -> ndarray[T, 1]:
    """`a[i, lo:hi, ...]` with fewer indices than dimensions, or a slice:
    a view of the dimensions left. Three numbers a subscript item: 0 and
    an index (from the end when negative), or 1 and a slice's bounds
    (as list slicing: from the end when negative, clamped to the extent).

    a: the array.
    spec: the items.
    returns: the view.
    """
    unsafe:
        var d = __array_words(a)
        var rank = d[1]
        var n = len(spec) / 3
        if n > rank:
            panic("IndexError: too many ndarray indices")
        var sh: ptr[int] = ptr_at(d[3])
        var st: ptr[int] = ptr_at(d[4])
        var shape: ptr[int] = alloc(rank)
        var strides: ptr[int] = alloc(rank)
        var r = 0
        var offset = d[5]
        for k in range(rank):
            if k >= n:
                shape[r] = sh[k]
                strides[r] = st[k]
                r += 1
            elif spec[3 * k] == 1:
                var e = sh[k]
                var lo = spec[3 * k + 1]
                var hi = spec[3 * k + 2]
                if lo < 0:
                    lo = 0 if lo < -e else lo + e
                if lo > e:
                    lo = e
                if hi < 0:
                    hi = 0 if hi < -e else hi + e
                if hi > e:
                    hi = e
                if hi < lo:
                    hi = lo
                offset += lo * st[k]
                shape[r] = hi - lo
                strides[r] = st[k]
                r += 1
            else:
                offset += __array_at(d, k, spec[3 * k + 1])
        return __array_view_of(a, r, shape, strides, offset)

def __array_row_start(d: ptr[int], r: int) -> int:
    """The position of the first element of row r of an array (its rows:
    the runs along the last dimension), from its strides.

    d: the array's words.
    r: the row, in row-major order.
    returns: the position.
    """
    unsafe:
        var sh: ptr[int] = ptr_at(d[3])
        var st: ptr[int] = ptr_at(d[4])
        var pos = d[5]
        var rest = r
        var k = d[1] - 2
        while k >= 0:
            var e = sh[k]
            pos += (rest % e) * st[k]
            rest = rest / e
            k -= 1
        return pos

def __array_rowwise(d: ptr[int]) -> bool:
    """Are an array's rows contiguous (its last stride 1, or one element
    a row)?

    d: the array's words.
    returns: whether they are.
    """
    unsafe:
        var sh: ptr[int] = ptr_at(d[3])
        var st: ptr[int] = ptr_at(d[4])
        var last = d[1] - 1
        return d[1] >= 1 and (st[last] == 1 or sh[last] == 1)

def __array_copy_into[T](o: ptr[int], x: ptr[int], p: ptr[T], q: ptr[T]):
    """Copy an array's elements into another of its size, in row-major
    order.

    o: the destination's words.
    x: the source's words.
    p: the source's elements.
    q: the destination's.
    """
    unsafe:
        var k = x[0]
        # both contiguous, of elements stored as themselves: the bytes at
        # once (memmove: the two may overlap)
        if o[10] != 0 and x[10] != 0 and __kind(p) != 98:
            var w = __array_width(k)
            # (std.fs declares memmove)
            var dst: ptr[uint8] = ptr_at(q.addr() + o[5] * w)
            var src: ptr[uint8] = ptr_at(p.addr() + x[5] * w)
            __c_memmove(dst, src, x[2] * w)
            return
        # contiguous rows (a block of a matrix, a window of an image): a
        # row at a time
        if x[1] >= 1 and x[2] > 0 and __array_rowwise(o) and __array_rowwise(x) and __kind(p) != 98:
            var w = __array_width(k)
            var sh: ptr[int] = ptr_at(x[3])
            var rowlen = sh[x[1] - 1]
            for r in range(x[2] / rowlen):
                var dst: ptr[uint8] = ptr_at(q.addr() + __array_row_start(o, r) * w)
                var src: ptr[uint8] = ptr_at(p.addr() + __array_row_start(x, r) * w)
                __c_memmove(dst, src, rowlen * w)
            return
        for i in range(x[2]):
            __array_st(q, k, __array_pos(o, i), __array_ld(p, k, __array_pos(x, i)))

def __array_assign[T](a: ndarray[T, 1], spec: list[int], v: ndarray[T, 1]):
    """`a[i, lo:hi] = v`: the view's elements from an array of its shape
    (copied first: the two may overlap).

    a: the array.
    spec: the subscript (`__array_view`'s).
    v: the elements.
    """
    unsafe:
        var view = __array_view(a, spec)
        var o = __array_words(view)
        __array_writable(o)
        var y = __array_words(v)
        # contiguous to contiguous: copied in place (memmove handles an
        # overlap); else through a copy of v
        if o[10] != 0 and y[10] != 0:
            __array_same_shape(o, y)
            var pv: ptr[T] = ptr_at(y[6])
            var qv: ptr[T] = ptr_at(o[6])
            __array_copy_into(o, y, pv, qv)
            return
        var src = __array_clone(v)
        var x = __array_words(src)
        __array_same_shape(o, x)
        var p: ptr[T] = ptr_at(x[6])
        var q: ptr[T] = ptr_at(o[6])
        __array_copy_into(o, x, p, q)

def __array_shape_text(d: ptr[int]) -> str:
    """An array's extents, as a tuple prints: `(2, 3)`, `(3,)`.

    d: the array's words.
    returns: the text.
    """
    unsafe:
        var sh: ptr[int] = ptr_at(d[3])
        var s = "("
        for k in range(d[1]):
            if k > 0:
                s = s + ", "
            s = s + str(sh[k])
        if d[1] == 1:
            s = s + ","
        return s + ")"

def __array_same_shape(x: ptr[int], y: ptr[int]):
    """Panic unless two arrays have one shape.

    x: the first's words.
    y: the second's.
    """
    unsafe:
        var same = x[1] == y[1]
        var p: ptr[int] = ptr_at(x[3])
        var q: ptr[int] = ptr_at(y[3])
        var k = 0
        while same and k < x[1]:
            same = p[k] == q[k]
            k += 1
        if not same:
            panic("RuntimeError: ndarray shapes " + __array_shape_text(x) + " and " + __array_shape_text(y) + " differ")

def __array_op[T: Add + Sub + Mul + Div + Mod](op: int, x: T, y: T) -> T:
    """A scalar operation: 0 `+`, 1 `-`, 2 `*`, 3 `/`, 4 `%`.

    op: the operation.
    x: the left operand.
    y: the right.
    returns: x op y.
    """
    if op == 0:
        return x + y
    if op == 1:
        return x - y
    if op == 2:
        return x * y
    if op == 3:
        return x / y
    return x % y

def __array_binop[T: Add + Sub + Mul + Div + Mod](
    a: ndarray[T, 1],
    b: ndarray[T, 1],
    op: int,
) -> ndarray[T, 1]:
    """`a op b` element by element (`__array_op`'s operations); the shapes
    agree.

    a: the left array.
    b: the right.
    op: the operation.
    returns: a new array.
    """
    unsafe:
        var x = __array_words(a)
        var y = __array_words(b)
        __array_same_shape(x, y)
        var out: ndarray[T, 1] = __array_like(x)
        var o: ptr[T] = ptr_at(__array_words(out)[6])
        var n = x[2]
        var k = x[0]
        var p: ptr[T] = ptr_at(x[6])
        var q: ptr[T] = ptr_at(y[6])
        if x[10] != 0 and y[10] != 0 and __kind(o) != 98:
            p = p.offset(x[5])
            q = q.offset(y[5])
            if op == 0:
                for i in range(n):
                    o[i] = p[i] + q[i]
            elif op == 1:
                for i in range(n):
                    o[i] = p[i] - q[i]
            elif op == 2:
                for i in range(n):
                    o[i] = p[i] * q[i]
            elif op == 3:
                for i in range(n):
                    o[i] = p[i] / q[i]
            else:
                for i in range(n):
                    o[i] = p[i] % q[i]
            return out
        # contiguous rows (views of blocks, of windows): a row at a time
        if x[1] >= 1 and n > 0 and __array_rowwise(x) and __array_rowwise(y) and __kind(o) != 98:
            var sh: ptr[int] = ptr_at(x[3])
            var rowlen = sh[x[1] - 1]
            for r in range(n / rowlen):
                var pr = p.offset(__array_row_start(x, r))
                var qr = q.offset(__array_row_start(y, r))
                var orow = o.offset(r * rowlen)
                if op == 0:
                    for i in range(rowlen):
                        orow[i] = pr[i] + qr[i]
                elif op == 1:
                    for i in range(rowlen):
                        orow[i] = pr[i] - qr[i]
                elif op == 2:
                    for i in range(rowlen):
                        orow[i] = pr[i] * qr[i]
                else:
                    for i in range(rowlen):
                        orow[i] = __array_op(op, pr[i], qr[i])
            return out
        for i in range(n):
            __array_st(
                o,
                k,
                i,
                __array_op(
                    op,
                    __array_ld(p, k, __array_pos(x, i)),
                    __array_ld(q, k, __array_pos(y, i)),
                ),
            )
        return out

def __array_binop_s[T: Add + Sub + Mul + Div + Mod](
    a: ndarray[T, 1],
    s: T,
    op: int,
) -> ndarray[T, 1]:
    """`a op s`: a scalar in every element.

    a: the array.
    s: the scalar.
    op: the operation (`__array_op`'s).
    returns: a new array.
    """
    unsafe:
        var x = __array_words(a)
        var out: ndarray[T, 1] = __array_like(x)
        var o: ptr[T] = ptr_at(__array_words(out)[6])
        var n = x[2]
        var k = x[0]
        var p: ptr[T] = ptr_at(x[6])
        if x[10] != 0 and __kind(o) != 98:
            p = p.offset(x[5])
            if op == 0:
                for i in range(n):
                    o[i] = p[i] + s
            elif op == 1:
                for i in range(n):
                    o[i] = p[i] - s
            elif op == 2:
                for i in range(n):
                    o[i] = p[i] * s
            elif op == 3:
                for i in range(n):
                    o[i] = p[i] / s
            else:
                for i in range(n):
                    o[i] = p[i] % s
            return out
        for i in range(n):
            __array_st(o, k, i, __array_op(op, __array_ld(p, k, __array_pos(x, i)), s))
        return out

def __array_s_binop[T: Add + Sub + Mul + Div + Mod](
    s: T,
    a: ndarray[T, 1],
    op: int,
) -> ndarray[T, 1]:
    """`s op a`: a scalar in every element, on the left.

    s: the scalar.
    a: the array.
    op: the operation (`__array_op`'s).
    returns: a new array.
    """
    unsafe:
        var x = __array_words(a)
        var out: ndarray[T, 1] = __array_like(x)
        var o: ptr[T] = ptr_at(__array_words(out)[6])
        var n = x[2]
        var k = x[0]
        var p: ptr[T] = ptr_at(x[6])
        if x[10] != 0 and __kind(o) != 98:
            p = p.offset(x[5])
            if op == 0:
                for i in range(n):
                    o[i] = s + p[i]
            elif op == 1:
                for i in range(n):
                    o[i] = s - p[i]
            elif op == 2:
                for i in range(n):
                    o[i] = s * p[i]
            elif op == 3:
                for i in range(n):
                    o[i] = s / p[i]
            else:
                for i in range(n):
                    o[i] = s % p[i]
            return out
        for i in range(n):
            __array_st(o, k, i, __array_op(op, s, __array_ld(p, k, __array_pos(x, i))))
        return out

def __array_neg[T: Neg](a: ndarray[T, 1]) -> ndarray[T, 1]:
    """`-a`: each element's `-x` (a float negates, an integer is checked).

    a: the array.
    returns: a new array.
    """
    unsafe:
        var x = __array_words(a)
        var out: ndarray[T, 1] = __array_like(x)
        var o: ptr[T] = ptr_at(__array_words(out)[6])
        var k = x[0]
        var p: ptr[T] = ptr_at(x[6])
        for i in range(x[2]):
            __array_st(o, k, i, -__array_ld(p, k, __array_pos(x, i)))
        return out

def __array_eq[T: Eq](a: ndarray[T, 1], b: ndarray[T, 1]) -> bool:
    """`a == b`: one shape, equal elements (a NaN equals nothing).

    a: the first array.
    b: the second.
    returns: whether they are equal.
    """
    unsafe:
        var x = __array_words(a)
        var y = __array_words(b)
        if x[0] != y[0] or x[1] != y[1]:
            return false
        var p: ptr[int] = ptr_at(x[3])
        var q: ptr[int] = ptr_at(y[3])
        for k in range(x[1]):
            if p[k] != q[k]:
                return false
        var u: ptr[T] = ptr_at(x[6])
        var v: ptr[T] = ptr_at(y[6])
        var kind = x[0]
        for i in range(x[2]):
            if __array_ld(u, kind, __array_pos(x, i)) != __array_ld(v, kind, __array_pos(y, i)):
                return false
        return true

def __array_clone[T](a: ndarray[T, 1]) -> ndarray[T, 1]:
    """`a.clone()`: a contiguous copy of the elements.

    a: the array.
    returns: the copy.
    """
    unsafe:
        var x = __array_words(a)
        var out: ndarray[T, 1] = __array_like(x)
        var o = __array_words(out)
        var p: ptr[T] = ptr_at(x[6])
        var q: ptr[T] = ptr_at(o[6])
        __array_copy_into(o, x, p, q)
        return out

def __array_len[T](a: ndarray[T, 1]) -> int:
    """`len(a)`: the first extent.

    a: the array.
    returns: the extent.
    """
    unsafe:
        var sh: ptr[int] = ptr_at(__array_words(a).meta(3))
        return sh.meta(0)

def __array_size[T](a: ndarray[T, 1]) -> int:
    """`a.size()`: the number of elements.

    a: the array.
    returns: the size.
    """
    unsafe:
        return __array_words(a).meta(2)

def __array_shape[T](a: ndarray[T, 1]) -> list[int]:
    """`a.shape()`: the extents.

    a: the array.
    returns: a list of them.
    """
    unsafe:
        var d = __array_words(a)
        var sh: ptr[int] = ptr_at(d[3])
        var out: list[int] = []
        for k in range(d[1]):
            out.append(sh[k])
        return out

def __array_to_list[T](a: ndarray[T, 1]) -> list[T]:
    """`a.to_list()`: the elements in row-major order.

    a: the array.
    returns: a list of them.
    """
    unsafe:
        var d = __array_words(a)
        var p: ptr[T] = ptr_at(d[6])
        var out: list[T] = []
        for i in range(d[2]):
            out.append(__array_ld(p, d[0], __array_pos(d, i)))
        return out

def __array_zero[T](kind: int) -> T:
    """The zero of an element type.

    kind: the storage kind.
    returns: 0 of it.
    """
    unsafe:
        var z: ptr[int] = alloc(1)
        var p: ptr[T] = ptr_at(z.addr())
        var out = __array_ld(p, kind, 0)
        z.free()
        return out

def __array_pairwise[T: Add](p: ptr[T], n: int, k: int) -> T:
    """NumPy's pairwise sum of n consecutive elements (its
    `pairwise_sum`): under 8, one by one from 0; up to 128, eight running
    sums combined as ((r0 + r1) + (r2 + r3)) + ((r4 + r5) + (r6 + r7)),
    then the rest one by one; above, the two halves (the first a multiple
    of 8) summed apart. Faster than one running sum (the eight sums run
    side by side) and more accurate.

    p: the first element.
    n: how many.
    k: the storage kind (its zero).
    returns: their sum, at T's precision.
    """
    unsafe:
        if n < 8:
            var res: T = __array_zero(k)
            for i in range(n):
                res = res + p[i]
            return res
        if n <= 128:
            var r0 = p[0]
            var r1 = p[1]
            var r2 = p[2]
            var r3 = p[3]
            var r4 = p[4]
            var r5 = p[5]
            var r6 = p[6]
            var r7 = p[7]
            var i = 8
            var m = n - n % 8
            while i < m:
                r0 = r0 + p[i]
                r1 = r1 + p[i + 1]
                r2 = r2 + p[i + 2]
                r3 = r3 + p[i + 3]
                r4 = r4 + p[i + 4]
                r5 = r5 + p[i + 5]
                r6 = r6 + p[i + 6]
                r7 = r7 + p[i + 7]
                i += 8
            var res = ((r0 + r1) + (r2 + r3)) + ((r4 + r5) + (r6 + r7))
            while i < n:
                res = res + p[i]
                i += 1
            return res
        var n2 = n // 2
        n2 -= n2 % 8
        return __array_pairwise(p, n2, k) + __array_pairwise(p.offset(n2), n - n2, k)

def __array_sum[T: Add](a: ndarray[T, 1]) -> T:
    """`a.sum()`: of floats (float, float32), NumPy's: 0 plus the pairwise
    sum of the elements in row-major order, at the element's precision
    (NumPy's digits for a contiguous array or a 1-D view); of the other
    kinds, the elements added in row-major order (0 of none).

    a: the array.
    returns: the sum.
    """
    unsafe:
        var d = __array_words(a)
        var k = d[0]
        var p: ptr[T] = ptr_at(d[6])
        var acc: T = __array_zero(k)
        if k == 102 or k == 70:
            var n = d[2]
            if d[10] != 0 and __kind(p) != 98:
                return acc + __array_pairwise(p.offset(d[5]), n, k)
            if n == 0:
                return acc
            # a view: its elements gathered in row-major order
            var raw: ptr[uint8] = alloc(n * __array_width(k))
            var buf: ptr[T] = ptr_at(raw.addr())
            for i in range(n):
                buf[i] = __array_ld(p, k, __array_pos(d, i))
            var total = acc + __array_pairwise(buf, n, k)
            raw.free()
            return total
        if d[10] != 0 and __kind(p) != 98:
            p = p.offset(d[5])
            for i in range(d[2]):
                acc = acc + p[i]
            return acc
        for i in range(d[2]):
            acc = acc + __array_ld(p, k, __array_pos(d, i))
        return acc

def __array_mean[T](a: ndarray[T, 1]) -> float:
    """`a.mean()`: the elements' mean, as a float (of float elements,
    NumPy's: the pairwise sum over the count; of the others, a running
    sum in float).

    a: the array.
    returns: the mean.
    """
    unsafe:
        var d = __array_words(a)
        if d[2] == 0:
            panic("RuntimeError: mean() of an empty ndarray")
        var k = d[0]
        var p: ptr[T] = ptr_at(d[6])
        var acc = 0.0
        if k == 102:
            # float: NumPy's, the pairwise sum (as `sum`) over the count
            var pf: ptr[float] = ptr_at(d[6])
            if d[10] != 0 and __kind(p) != 98:
                return (0.0 + __array_pairwise(pf.offset(d[5]), d[2], k)) / float(d[2])
            var buf: ptr[float] = alloc(d[2])
            for i in range(d[2]):
                buf[i] = float(__array_ld(p, k, __array_pos(d, i)))
            var total = 0.0 + __array_pairwise(buf, d[2], k)
            buf.free()
            return total / float(d[2])
        if d[10] != 0 and __kind(p) != 98:
            p = p.offset(d[5])
            for i in range(d[2]):
                acc += float(p[i])
            return acc / float(d[2])
        for i in range(d[2]):
            acc += float(__array_ld(p, k, __array_pos(d, i)))
        return acc / float(d[2])

def __array_best[T: Ord](a: ndarray[T, 1], name: str, least: bool) -> int:
    """The number of the first least or greatest element (a NaN is never
    less).

    a: the array.
    name: the method, for the message of an empty array.
    least: the least, else the greatest.
    returns: the element's number in row-major order.
    """
    unsafe:
        var d = __array_words(a)
        if d[2] == 0:
            panic("RuntimeError: " + name + "() of an empty ndarray")
        var k = d[0]
        var p: ptr[T] = ptr_at(d[6])
        var best = 0
        var b = __array_ld(p, k, __array_pos(d, 0))
        if d[10] != 0 and __kind(p) != 98:
            p = p.offset(d[5])
            if least:
                for i in range(1, d[2]):
                    if p[i] < b:
                        best = i
                        b = p[i]
            else:
                for i in range(1, d[2]):
                    if b < p[i]:
                        best = i
                        b = p[i]
            return best
        for i in range(1, d[2]):
            var x = __array_ld(p, k, __array_pos(d, i))
            if (least and x < b) or (not least and b < x):
                best = i
                b = x
        return best

def __array_min[T: Ord](a: ndarray[T, 1]) -> T:
    """`a.min()`.

    a: the array.
    returns: the least element.
    """
    unsafe:
        var d = __array_words(a)
        var p: ptr[T] = ptr_at(d[6])
        return __array_ld(p, d[0], __array_pos(d, __array_best(a, "min", true)))

def __array_max[T: Ord](a: ndarray[T, 1]) -> T:
    """`a.max()`.

    a: the array.
    returns: the greatest element.
    """
    unsafe:
        var d = __array_words(a)
        var p: ptr[T] = ptr_at(d[6])
        return __array_ld(p, d[0], __array_pos(d, __array_best(a, "max", false)))

def __array_argmin[T: Ord](a: ndarray[T, 1]) -> int:
    """`a.argmin()`.

    a: the array.
    returns: the least element's number in row-major order.
    """
    return __array_best(a, "argmin", true)

def __array_argmax[T: Ord](a: ndarray[T, 1]) -> int:
    """`a.argmax()`.

    a: the array.
    returns: the greatest element's number in row-major order.
    """
    return __array_best(a, "argmax", false)

def __array_reshape[T](a: ndarray[T, 1], shape: list[int]) -> ndarray[T, 1]:
    """`a.reshape(shape)`: a view of the elements under another shape of
    the same size (a non-contiguous view panics: clone() it first).

    a: the array.
    shape: the extents.
    returns: the view.
    """
    unsafe:
        var d = __array_words(a)
        var rank = len(shape)
        if rank < 1 or rank > 32:
            panic("RuntimeError: an ndarray has 1 to 32 dimensions")
        var sh: ptr[int] = alloc(rank)
        var st: ptr[int] = alloc(rank)
        var size = 1
        for k in range(rank):
            sh[k] = shape[k]
            if sh[k] < 0:
                panic("RuntimeError: a negative ndarray extent")
            size = size * sh[k]
        if size != d[2]:
            panic("RuntimeError: cannot reshape " + __array_shape_text(d) + " to " + str(size) + " elements")
        if d[10] == 0:
            panic("RuntimeError: reshape of a non-contiguous view (clone() it first)")
        var step = 1
        var k = rank - 1
        while k >= 0:
            st[k] = step
            if sh[k] > 0:
                step = step * sh[k]
            k -= 1
        return __array_view_of(a, rank, sh, st, d[5])

def __array_into_shape[T](a: own ndarray[T, 1], shape: list[int]) -> ndarray[T, 1]:
    """`a.into_shape(shape)`: the elements of a (consumed) under another
    shape of the same size, without a copy: an array of its own that
    keeps the elements' owner alive (a non-contiguous view panics, as
    reshape does).

    a: the array, taken.
    shape: the extents.
    returns: the array.
    """
    return __array_reshape(a, shape)

def __array_broadcast_to[T](a: ndarray[T, 1], shape: list[int]) -> ndarray[T, 1]:
    """`a.broadcast_to(shape)`: a read-only view with `shape`, the array's
    dimensions aligned on the last ones (an extent of 1 repeats: stride 0).

    a: the array.
    shape: the extents.
    returns: the view.
    """
    unsafe:
        var d = __array_words(a)
        var rank = len(shape)
        if rank < d[1] or rank > 32:
            panic("RuntimeError: broadcast_to a shape of lower rank")
        var own_sh: ptr[int] = ptr_at(d[3])
        var own_st: ptr[int] = ptr_at(d[4])
        var sh: ptr[int] = alloc(rank)
        var st: ptr[int] = alloc(rank)
        for k in range(rank):
            sh[k] = shape[k]
            var j = k - (rank - d[1])
            if j < 0:
                st[k] = 0
            elif own_sh[j] == sh[k]:
                st[k] = own_st[j]
            elif own_sh[j] == 1:
                st[k] = 0
            else:
                panic("RuntimeError: cannot broadcast " + __array_shape_text(d) + ": extent " + str(own_sh[j]) + " to " + str(sh[k]))
        var v = __array_view_of(a, rank, sh, st, d[5])
        var w = __array_words(v)
        w[10] = 0
        w[11] = 1
        return v

def __array_full[T](shape: list[int], fill: own T, kind: int) -> ndarray[T, 1]:
    """`ndarray(shape, fill)`.

    shape: the extents.
    fill: every element.
    kind: the storage kind.
    returns: the array.
    """
    unsafe:
        var rank = len(shape)
        var sh: ptr[int] = alloc(rank)
        for k in range(rank):
            sh[k] = shape[k]
        var out: ndarray[T, 1] = __array_alloc(kind, rank, sh)
        sh.free()
        var d = __array_words(out)
        var p: ptr[T] = ptr_at(d[6])
        if d[2] > 0:
            __array_st(p, kind, 0, fill)
        for i in range(1, d[2]):
            __array_st(p, kind, i, __array_ld(p, kind, 0))
        return out

def __array_of_range(r: range, kind: int) -> ndarray[int, 1]:
    """`ndarray(range(...))`: a rank-1 array of its values.

    r: the range.
    kind: the storage kind.
    returns: the array.
    """
    unsafe:
        var vals: list[int] = []
        for v in r:
            vals.append(v)
        var sh: ptr[int] = alloc(1)
        sh[0] = len(vals)
        var out: ndarray[int, 1] = __array_alloc(kind, 1, sh)
        sh.free()
        var p: ptr[int] = ptr_at(__array_words(out)[6])
        for i in range(len(vals)):
            p[i] = vals[i]
        return out

def __array_fill[T](d: ptr[int], p: ptr[T], xs: int, dim: int, at: ptr[int]):
    """Store a nested list's numbers, row-major, from `at[0]` on.

    d: the array's words.
    p: its elements.
    xs: the list's box, `dim` levels down.
    dim: its dimension.
    at: the next position (advanced).
    """
    unsafe:
        var o: ptr[int] = ptr_at(xs)
        var ld: ptr[int] = ptr_at(o[2])
        var sh: ptr[int] = ptr_at(d[3])
        var n = ld[1]
        if n != sh[dim]:
            panic("RuntimeError: ndarray(xs): the nested lists have unequal lengths")
        if dim + 1 < d[1]:
            var subs: ptr[int] = ptr_at(ld[0])
            for i in range(n):
                __array_fill(d, p, subs[i], dim + 1, at)
            return
        var kind = d[0]
        var lk = ld[3] & 255
        var q: ptr[T] = ptr_at(ld[0])
        for i in range(n):
            if lk == __kind(p):
                __array_st(p, kind, at[0], q[i])
            else:
                var x: T = __from_addr(__c_pat_array_box(ld[0], lk, i))
                __array_st(p, kind, at[0], x)
            at[0] = at[0] + 1

def __array_of_list[T](xs: list[T], kind: int, rank: int) -> ndarray[T, 1]:
    """`ndarray(xs)`: nested lists, `rank` levels, of one length a level.

    xs: the lists (the element type a placeholder).
    kind: the storage kind.
    rank: the dimensions.
    returns: the array.
    """
    unsafe:
        var sh: ptr[int] = alloc(rank)
        var cur = __addr(xs)
        for k in range(rank):
            var o: ptr[int] = ptr_at(cur)
            var ld: ptr[int] = ptr_at(o[2])
            sh[k] = ld[1]
            if k + 1 < rank and ld[1] > 0:
                var subs: ptr[int] = ptr_at(ld[0])
                cur = subs[0]
            elif k + 1 < rank:
                break
        var out: ndarray[T, 1] = __array_alloc(kind, rank, sh)
        sh.free()
        var d = __array_words(out)
        if d[2] > 0:
            var at: ptr[int] = alloc(1)
            var p: ptr[T] = ptr_at(d[6])
            __array_fill(d, p, __addr(xs), 0, at)
            at.free()
        return out

def __array_gemm_layout(x: ptr[int]) -> (int, int):
    """How BLAS reads a rank-2 operand in place: row-major rows of a
    stride (a contiguous matrix, a block of rows and columns), or the
    columns of one (a transpose view).

    x: the operand's words.
    returns: (0, the row stride), (1, the column stride), or (-1, 0)
        when BLAS cannot read it (a copy then).
    """
    unsafe:
        var sh: ptr[int] = ptr_at(x[3])
        var st: ptr[int] = ptr_at(x[4])
        if st[1] == 1 and st[0] >= sh[1] and st[0] >= 1:
            return (0, st[0])
        if st[0] == 1 and st[1] >= sh[0] and st[1] >= 1:
            return (1, st[1])
        # one row or one column: any stride of the other dimension
        if sh[0] == 1 and st[1] == 1:
            return (0, sh[1] if sh[1] > 1 else 1)
        if sh[1] == 1 and st[0] == 1:
            return (1, sh[0] if sh[0] > 1 else 1)
        return (-1, 0)

def __array_matmul[T: Add + Mul](a: ndarray[T, 1], b: ndarray[T, 1]) -> ndarray[T, 1]:
    """`matmul(a, b)`: the matrix product of two rank-2 arrays, by the
    system's BLAS for `float` and `float32` where the process has one
    (an operand that is a transpose or a block of a matrix is read in
    place), else by the loops (each step T's rules).

    a: the left matrix.
    b: the right.
    returns: the product.
    """
    unsafe:
        var x = __array_words(a)
        var y = __array_words(b)
        var xs: ptr[int] = ptr_at(x[3])
        var ys: ptr[int] = ptr_at(y[3])
        if x[1] != 2 or y[1] != 2 or xs[1] != ys[0]:
            panic("RuntimeError: matmul of shapes " + __array_shape_text(x) + " and " + __array_shape_text(y))
        var la = __array_gemm_layout(x)
        var lb = __array_gemm_layout(y)
        # an operand BLAS cannot read in place, copied
        if la[0] < 0:
            return __array_matmul(__array_clone(a), b)
        if lb[0] < 0:
            return __array_matmul(a, __array_clone(b))
        var m = xs[0]
        var kk = xs[1]
        var n = ys[1]
        var sh: ptr[int] = alloc(2)
        sh[0] = m
        sh[1] = n
        var kind = x[0]
        var out: ndarray[T, 1] = __array_alloc(kind, 2, sh)
        sh.free()
        var o = __array_words(out)
        var p: ptr[T] = ptr_at(x[6])
        var q: ptr[T] = ptr_at(y[6])
        p = p.offset(x[5])
        q = q.offset(y[5])
        var r: ptr[T] = ptr_at(o[6])
        if (
            __c_pat_gemm(kind, la[0], lb[0], m, n, kk, p.addr(), la[1], q.addr(), lb[1], r.addr())
            != 0
        ):
            return out
        var xst: ptr[int] = ptr_at(x[4])
        var yst: ptr[int] = ptr_at(y[4])
        for i in range(m):
            for j in range(n):
                var acc: T = __array_zero(kind)
                for t in range(kk):
                    acc = (
                        acc
                        + __array_ld(p, kind, i * xst[0] + t * xst[1]) * __array_ld(q, kind, t * yst[0] + j * yst[1])
                    )
                __array_st(r, kind, i * n + j, acc)
        return out

def __math1(f: int, x: float) -> float:
    """A std.math function of one float, by its position in src/num.rs's
    MATH1.

    f: the function's position.
    x: the argument.
    returns: f(x).
    """
    if f == 0:
        return sqrt(x)
    if f == 1:
        return cbrt(x)
    if f == 2:
        return exp(x)
    if f == 3:
        return log(x)
    if f == 4:
        return log2(x)
    if f == 5:
        return log10(x)
    if f == 6:
        return sin(x)
    if f == 7:
        return cos(x)
    if f == 8:
        return tan(x)
    if f == 9:
        return asin(x)
    if f == 10:
        return acos(x)
    if f == 11:
        return atan(x)
    if f == 12:
        return sinh(x)
    if f == 13:
        return cosh(x)
    if f == 14:
        return tanh(x)
    if f == 15:
        return floor(x)
    if f == 16:
        return ceil(x)
    if f == 17:
        return trunc(x)
    if f == 18:
        return fabs(x)
    if f == 19:
        return log1p(x)
    if f == 20:
        return expm1(x)
    if f == 21:
        return erf(x)
    if f == 22:
        return erfc(x)
    if f == 23:
        return erfinv(x)
    if f == 24:
        return erfcinv(x)
    if f == 25:
        return ndtr(x)
    return ndtri(x)

def __array_math_f(a: ndarray[float, 1], f: int) -> ndarray[float, 1]:
    """`f(a)` of a std.math function of one float (its position in
    src/num.rs's MATH1), element by element: a new array of a's shape
    (computed in double precision, rounded to float). The functions LLVM
    vectorizes (sqrt, fabs, floor, ceil, trunc) in loops of their own.

    a: the array.
    f: the function's position.
    returns: the results.
    """
    unsafe:
        var x = __array_words(a)
        var out: ndarray[float, 1] = __array_like(x)
        var o: ptr[float] = ptr_at(__array_words(out)[6])
        var n = x[2]
        var p: ptr[float] = ptr_at(x[6])
        if x[10] != 0:
            p = p.offset(x[5])
            if f == 0:
                for i in range(n):
                    o[i] = float(sqrt(float(p[i])))
            elif f == 18:
                for i in range(n):
                    o[i] = float(fabs(float(p[i])))
            elif f == 15:
                for i in range(n):
                    o[i] = float(floor(float(p[i])))
            elif f == 16:
                for i in range(n):
                    o[i] = float(ceil(float(p[i])))
            elif f == 17:
                for i in range(n):
                    o[i] = float(trunc(float(p[i])))
            else:
                for i in range(n):
                    o[i] = float(__math1(f, float(p[i])))
            return out
        for i in range(n):
            o[i] = float(__math1(f, float(p[__array_pos(x, i)])))
        return out

def __array_math_f32(a: ndarray[float32, 1], f: int) -> ndarray[float32, 1]:
    """`f(a)` of a std.math function of one float (its position in
    src/num.rs's MATH1), element by element: a new array of a's shape
    (runtime/c/math.c's pat_math1_f32: CORE-MATH's float32 function,
    correctly rounded at float32, which the double's result rounded again
    is not on every input). The exact functions LLVM vectorizes (sqrt,
    fabs, floor, ceil, trunc) in loops of their own, at float, rounded.

    a: the array.
    f: the function's position.
    returns: the results.
    """
    unsafe:
        var x = __array_words(a)
        var out: ndarray[float32, 1] = __array_like(x)
        var o: ptr[float32] = ptr_at(__array_words(out)[6])
        var n = x[2]
        var p: ptr[float32] = ptr_at(x[6])
        if x[10] != 0:
            p = p.offset(x[5])
            if f == 0:
                for i in range(n):
                    o[i] = float32(sqrt(float(p[i])))
            elif f == 18:
                for i in range(n):
                    o[i] = float32(fabs(float(p[i])))
            elif f == 15:
                for i in range(n):
                    o[i] = float32(floor(float(p[i])))
            elif f == 16:
                for i in range(n):
                    o[i] = float32(ceil(float(p[i])))
            elif f == 17:
                for i in range(n):
                    o[i] = float32(trunc(float(p[i])))
            else:
                for i in range(n):
                    o[i] = float32(__c_pat_math1_f32(f, float(p[i])))
            return out
        for i in range(n):
            o[i] = float32(__c_pat_math1_f32(f, float(p[__array_pos(x, i)])))
        return out

def __array_transpose[T](a: ndarray[T, 1]) -> ndarray[T, 1]:
    """`a.transpose()`: a view of the elements with the dimensions in
    reverse order (a matrix's transpose; no copy).

    a: the array.
    returns: the view.
    """
    unsafe:
        var d = __array_words(a)
        var rank = d[1]
        var sh: ptr[int] = alloc(rank)
        var st: ptr[int] = alloc(rank)
        var dsh: ptr[int] = ptr_at(d[3])
        var dst: ptr[int] = ptr_at(d[4])
        for k in range(rank):
            sh[k] = dsh[rank - 1 - k]
            st[k] = dst[rank - 1 - k]
        return __array_view_of(a, rank, sh, st, d[5])

def __array_eigh[T](a: ndarray[T, 1]) -> (ndarray[T, 1], ndarray[T, 1]):
    """`eigh(a)`: the eigenvalues (ascending) and eigenvectors (the
    columns) of a symmetric float or float32 matrix, computed in double
    precision by LAPACK's dsyevd where the process has one, else by
    Householder tridiagonalization and implicit QL (runtime/c/platform.c).
    The lower triangle is read.

    a: the matrix.
    returns: the values (rank 1) and the vectors (rank 2).
    """
    var shp = __array_shape(a)
    unsafe:
        var d = __array_words(a)
        if d[1] != 2 or shp[0] != shp[1]:
            panic("RuntimeError: eigh of a non-square matrix of shape " + __array_shape_text(d))
        var kind = d[0]
        if kind != 102 and kind != 70:
            panic("RuntimeError: eigh of a matrix that is not float or float32")
        var n = shp[0]
        var nn = n * n
        if nn == 0:
            nn = 1
        var buf: ptr[float] = alloc(nn)
        var w: ptr[float] = alloc(n + 1)
        for i in range(n):
            for j in range(n):
                # the lower triangle mirrored: LAPACK reads it
                if j <= i:
                    buf[i * n + j] = float(__array_get2(a, i, j))
                else:
                    buf[i * n + j] = float(__array_get2(a, j, i))
        __c_pat_eigh(n, buf.addr(), w.addr())
        var sh: ptr[int] = alloc(2)
        sh[0] = n
        sh[1] = n
        var vecs: ndarray[T, 1] = __array_alloc(kind, 2, sh)
        var vals: ndarray[T, 1] = __array_alloc(kind, 1, sh)
        sh.free()
        var vo = __array_words(vecs)
        var wo = __array_words(vals)
        if kind == 102:
            var vp: ptr[float] = ptr_at(vo[6])
            var wp: ptr[float] = ptr_at(wo[6])
            for i in range(n * n):
                vp[i] = buf[i]
            for i in range(n):
                wp[i] = w[i]
        else:
            var vp: ptr[float32] = ptr_at(vo[6])
            var wp: ptr[float32] = ptr_at(wo[6])
            for i in range(n * n):
                vp[i] = float32(buf[i])
            for i in range(n):
                wp[i] = float32(w[i])
        buf.free()
        w.free()
        return (vals, vecs)

def __fmt_array[T](b: ptr[int], a: ndarray[T, 1]):
    """`[[1.0, 2.0], [3.0, 4.0]]`: nested brackets, one level a dimension.

    b: the buffer.
    a: the array.
    """
    unsafe:
        var d = __array_words(a)
        var rank = d[1]
        var sh: ptr[int] = ptr_at(d[3])
        if d[2] == 0:
            for k in range(rank):
                __buf_byte(b, 91)
            for k in range(rank):
                __buf_byte(b, 93)
            return
        var p: ptr[T] = ptr_at(d[6])
        for i in range(d[2]):
            if i > 0:
                __buf_byte(b, 44)
                __buf_byte(b, 32)
            # the dimensions this element opens: those where it is first
            var rest = i
            var k = rank - 1
            while k >= 0 and rest % sh[k] == 0:
                __buf_byte(b, 91)
                rest = rest / sh[k]
                k -= 1
            __fmt_value(b, __array_ld(p, d[0], __array_pos(d, i)))
            rest = i + 1
            k = rank - 1
            while k >= 0 and rest % sh[k] == 0:
                __buf_byte(b, 93)
                rest = rest / sh[k]
                k -= 1

def __array_one[T](kind: int) -> T:
    """The one of an element type, by storage kind (raw bits: 1 for the
    int kinds, the IEEE bits of 1.0 for the float kinds).

    kind: the storage kind ('i', 'f', or a fixed-width tag 25..34).
    returns: 1 of it.
    """
    unsafe:
        match kind:
            case 102:  # float64
                return __from_bits(4607182418800017408)
            case 34:  # float32
                return __from_bits(1065353216)
            case 32:  # float16
                return __from_bits(15360)
            case 33:  # bfloat16
                return __from_bits(16256)
            case _:
                return __from_bits(1)

def __array_eye[T](kind: int, n: int) -> ndarray[T, 1]:
    """The n×n identity matrix.

    kind: the element's storage kind.
    n: the extent.
    returns: I.
    """
    unsafe:
        var sh: ptr[int] = alloc(2)
        sh[0] = n
        sh[1] = n
        var out: ndarray[T, 1] = __array_alloc(kind, 2, sh)
        sh.free()
        for i in range(n):
            __array_set2(out, i, i, __array_one(kind))
        return out

def __array_inv[T: Add + Sub + Mul + Div](a: ndarray[T, 1]) -> ndarray[T, 1]:
    """`inv(a)` / `a ** -1`: the inverse of a square rank-2 array, by
    Gauss-Jordan with partial pivoting (the input is not modified).

    a: the matrix.
    returns: its inverse; panics RuntimeError on a singular matrix.
    """
    var shp = __array_shape(a)
    unsafe:
        var d = __array_words(a)
        if d[1] != 2 or shp[0] != shp[1]:
            panic("RuntimeError: inv of a non-square matrix of shape " + __array_shape_text(d))
        var kind = d[0]
        var n = shp[0]
        # the augmented [a | I]
        var sh2: ptr[int] = alloc(2)
        sh2[0] = n
        sh2[1] = 2 * n
        var m: ndarray[T, 1] = __array_alloc(kind, 2, sh2)
        sh2.free()
        for i in range(n):
            for j in range(2 * n):
                __array_set2(m, i, j, __array_zero(kind))
            for j in range(n):
                __array_set2(m, i, j, __array_get2(a, i, j))
            __array_set2(m, i, n + i, __array_one(kind))
        for col in range(n):
            # partial pivot: the largest magnitude in this column
            var piv = col
            var zero = __array_zero(kind)
            var best = __array_get2(m, col, col)
            if best < zero:
                best = zero - best
            for r in range(col + 1, n):
                var v = __array_get2(m, r, col)
                if v < zero:
                    v = zero - v
                if v > best:
                    best = v
                    piv = r
            if best == zero:
                panic("RuntimeError: singular matrix")
            if piv != col:
                for j in range(2 * n):
                    var t = __array_get2(m, col, j)
                    __array_set2(m, col, j, __array_get2(m, piv, j))
                    __array_set2(m, piv, j, t)
            # normalize the pivot row, eliminate the column everywhere
            var dv = __array_get2(m, col, col)
            for j in range(2 * n):
                __array_set2(m, col, j, __array_get2(m, col, j) / dv)
            for r in range(n):
                if r != col:
                    var f = __array_get2(m, r, col)
                    if f != zero:
                        for j in range(2 * n):
                            __array_set2(
                                m,
                                r,
                                j,
                                __array_get2(m, r, j) - f * __array_get2(m, col, j),
                            )
        # the right half is a^-1
        var sh3: ptr[int] = alloc(2)
        sh3[0] = n
        sh3[1] = n
        var out: ndarray[T, 1] = __array_alloc(kind, 2, sh3)
        sh3.free()
        for i in range(n):
            for j in range(n):
                __array_set2(out, i, j, __array_get2(m, i, n + j))
        return out

def __array_pow[T: Add + Sub + Mul + Div](a: ndarray[T, 1], n: int) -> ndarray[T, 1]:
    """`a ** n`: the matrix power — n >= 0 by repeated squaring, n < 0 as
    the inverse's power (the array must be square rank-2, checked at run
    time).

    a: the matrix.
    n: the exponent (an int).
    returns: a^n.
    """
    var shp = __array_shape(a)
    unsafe:
        var d = __array_words(a)
        if d[1] != 2 or shp[0] != shp[1]:
            panic("RuntimeError: matrix power of a non-square matrix of shape " + __array_shape_text(d))
        var kind = d[0]
        if n < 0:
            return __array_pow(__array_inv(a), -n)
        var result = __array_eye(kind, shp[0])
        var base = a
        var e = n
        while e > 0:
            if e % 2 == 1:
                result = __array_matmul(result, base)
            base = __array_matmul(base, base)
            e = e / 2
        return result
