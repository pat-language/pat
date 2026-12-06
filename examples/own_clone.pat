"""`.clone()` of containers holding a class with its own `clone`: a dict, tuples of 2 to 10 elements, an Option, a Result, nested
containers, a derived class's and an enum's fields, a set; each copy
gets its own buffer, so writing it leaves the original as it was and
each buffer is freed once."""

@send
class Buf:
    """A word.

    p: the word's memory.
    """
    p: ptr[int]

    @trait(Clone)
    def clone(self) -> Buf:
        """A copy with its own memory.

        returns: the copy.
        """
        unsafe:
            var q: ptr[int] = alloc(1)
            q[0] = self.p[0]
            return Buf(q)

    def drop(own self):
        """Free."""
        unsafe:
            self.p.free()

    def get(self) -> int:
        """The word.

        returns: it.
        """
        unsafe:
            return self.p[0]

    def put(self, v: int):
        """Store a word.

        v: the word.
        """
        unsafe:
            self.p[0] = v

@clone
class Holder:
    """A dict of buffers and a tuple, without a clone of its own.

    d: the buffers.
    t: a buffer and a number.
    """
    d: dict[str, Buf]
    t: (Buf, int)

enum Slot:
    """A buffer or nothing.

    Full: a buffer.
    Empty: nothing.
    """
    Full(dict[int, Buf])
    Empty

def make(v: int) -> Buf:
    """A buffer.

    v: its word.
    returns: the buffer.
    """
    unsafe:
        var q: ptr[int] = alloc(1)
        q[0] = v
        return Buf(q)

def main():
    """Run."""
    var d = {"a": make(1)}
    var e = d.clone()
    e["a"].put(9)
    print("dict", d["a"].get(), e["a"].get())
    var t = (make(2), 3)
    var u = t.clone()
    u[0].put(8)
    print("tuple2", t[0].get(), u[0].get())
    var t3 = (1, make(4), "x")
    var u3 = t3.clone()
    u3[1].put(7)
    print("tuple3", t3[1].get(), u3[1].get())
    var o = Some(make(5))
    var p = o.clone()
    p.unwrap().put(6)
    print("option", o.unwrap().get(), p.unwrap().get())
    var r: Result[Buf, str] = Ok(make(10))
    var s = r.clone()
    s.unwrap().put(11)
    print("result", r.unwrap().get(), s.unwrap().get())
    var n = {"k": [make(12)]}
    var m = n.clone()
    m["k"][0].put(13)
    print("dict of list", n["k"][0].get(), m["k"][0].get())
    var l = [{"z": make(14)}]
    var l2 = l.clone()
    l2[0]["z"].put(15)
    print("list of dict", l[0]["z"].get(), l2[0]["z"].get())
    var dt = {1: (make(16), 0)}
    var dt2 = dt.clone()
    dt2[1][0].put(17)
    print("dict of tuple", dt[1][0].get(), dt2[1][0].get())
    var t4 = (make(18), 1, 2, 3)
    var u4 = t4.clone()
    u4[0].put(19)
    print("tuple4", t4[0].get(), u4[0].get())
    var h = Holder({"q": make(20)}, (make(22), 0))
    var h2 = h.clone()
    h2.d["q"].put(21)
    h2.t[0].put(23)
    print("class of dict", h.d["q"].get(), h2.d["q"].get(), h.t[0].get(), h2.t[0].get())
    var sl = Full({0: make(24)})
    var sl2 = sl.clone()
    match sl2:
        case Full(dm):
            dm[0].put(25)
        case Empty:
            pass
    match sl:
        case Full(dm):
            print("enum of dict", dm[0].get())
        case Empty:
            pass
    var st = {(1, "a"), (2, "b")}
    var st2 = st.clone()
    st2.add((3, "c"))
    print("set", len(st), len(st2))
    var t8 = (0, 1, 2, 3, 4, 5, 6, make(28))
    var u8 = t8.clone()
    u8[7].put(29)
    print("tuple8", t8[7].get(), u8[7].get())
    var t9 = (make(30), 1, 2, 3, 4, 5, 6, 7, "eight")
    var u9 = t9.clone()
    u9[0].put(31)
    print("tuple9", t9[0].get(), u9[0].get())
    var t10 = (0, 1, 2, 3, 4, 5, 6, 7, 8, make(32))
    var u10 = t10.clone()
    u10[9].put(33)
    print("tuple10", t10[9].get(), u10[9].get())
