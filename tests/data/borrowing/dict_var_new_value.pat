"""A dict's element of any value and key type, given to a `var` parameter or
as the receiver of a `var self` method that gives it a new value: the dict
holds the new value."""

@copy
class Small:
    """Two words.

    a: a.
    b: b.
    """
    a: int
    b: int

    def reset(var self):
        """Give a new value."""
        self = Small(0, 0)

@copy
class Large:
    """Six words.

    a: a.
    b: b.
    c: c.
    d: d.
    e: e.
    f: f.
    """
    a: int
    b: int
    c: int
    d: int
    e: int
    f: int

    def reset(var self):
        """Give a new value."""
        self = Large(6, 5, 4, 3, 2, 1)

trait Renew:
    """Gives itself a new value."""
    def renew(var self) -> none

class Plain:
    """By reference.

    n: a number.
    o: an option.
    t: a pair.
    d: a dict.
    """
    n: int
    o: Option[int]
    t: (int, int)
    d: dict[str, int]

    @trait(Renew)
    def renew(var self) -> none:
        """Give a new value."""
        self = plain(50)

enum Shape:
    """A shape.

    Dot: nothing.
    Round: its size.
    Named: its name and its size.
    """
    Dot
    Round(int)
    Named(str, float)

    def grow(var self):
        """The next shape."""
        match self:
            case Dot:
                self = Round(1)
            case Round(n):
                self = Named("n", float(n))
            case Named(_, _):
                self = Dot

def plain(n: int) -> Plain:
    """One of n.

    n: the number.
    returns: it.
    """
    return Plain(n, Some(n), (n, n), {"in": n})

def set_int(x: var int):
    """Set.

    x: place.
    """
    x = 9

def set_float(x: var float):
    """Set.

    x: place.
    """
    x = -0.0

def set_bool(x: var bool):
    """Set.

    x: place.
    """
    x = not x

def set_char(x: var char):
    """Set.

    x: place.
    """
    x = 'z'

def set_u8(x: var uint8):
    """Set.

    x: place.
    """
    x = uint8(77)

def set_f32(x: var float32):
    """Set.

    x: place.
    """
    x = float32(2.5)

def set_f16(x: var float16):
    """Set.

    x: place.
    """
    x = float16(1.5)

def set_u64(x: var uint64):
    """Set.

    x: place.
    """
    x = uint64(7)

def set_str(x: var str):
    """Set.

    x: place.
    """
    x += "!"

def set_list(x: var list[int]):
    """Set.

    x: place.
    """
    x = [5, 6]
    x.append(7)

def set_tuple(x: var (int, str)):
    """Set.

    x: place.
    """
    x = (99, "t")

def set_opt(x: var Option[int]):
    """Set.

    x: place.
    """
    x = Some(99)

def set_opt_str(x: var Option[str]):
    """Set.

    x: place.
    """
    x = None

def set_shape(x: var Shape):
    """Set.

    x: place.
    """
    x = Named("s", 0.5)

def set_simd(x: var simd[int32, 4]):
    """Set.

    x: place.
    """
    x = x + x

def set_dict(x: var dict[str, int]):
    """Set.

    x: place.
    """
    x = {"new": 1}

def set_set(x: var set[int]):
    """Set.

    x: place.
    """
    x = {4}

def set_small(x: var Small):
    """Set.

    x: place.
    """
    x = Small(3, 4)

def set_large(x: var Large):
    """Set.

    x: place.
    """
    x = Large(1, 2, 3, 4, 5, 6)

def set_plain(x: var Plain):
    """Set.

    x: place.
    """
    x = plain(7)

def renew_it[T: Renew](x: var T):
    """Through the trait.

    x: place.
    """
    x.renew()

def values():
    """Every kind of value."""
    var i = {"k": 1, "l": 2}
    set_int(i["k"])
    print("int", i)
    var f = {"k": 0.0}
    set_float(f["k"])
    print("float", f)
    var b = {"k": false}
    set_bool(b["k"])
    print("bool", b)
    var c = {"k": 'a'}
    set_char(c["k"])
    print("char", c["k"])
    var u: dict[str, uint8] = {"k": uint8(1)}
    set_u8(u["k"])
    print("uint8", u["k"])
    var w: dict[str, uint64] = {"k": uint64(1)}
    set_u64(w["k"])
    print("uint64", w["k"])
    var h: dict[str, float32] = {"k": float32(1.0)}
    set_f32(h["k"])
    print("float32", h["k"])
    var h2: dict[str, float16] = {"k": float16(1.0)}
    set_f16(h2["k"])
    print("float16", h2["k"])
    var s = {"k": "a"}
    set_str(s["k"])
    set_str(s["k"])
    print("str", s)
    var l = {"k": [1]}
    set_list(l["k"])
    print("list", l)
    var t = {"k": (1, "a")}
    set_tuple(t["k"])
    print("tuple", t)
    var o: dict[str, Option[int]] = {"k": Some(3)}
    set_opt(o["k"])
    print("option", o["k"])
    print("take", o["k"].take(), o["k"])
    var os: dict[str, Option[str]] = {"k": Some("x")}
    set_opt_str(os["k"])
    print("option str", os["k"])
    var v: dict[str, simd[int32, 4]] = {"k": simd([int32(1), int32(2), int32(3), int32(4)])}
    set_simd(v["k"])
    print("simd", v["k"])
    var d = {"k": {"old": 0}}
    set_dict(d["k"])
    print("dict", d)
    var st = {"k": {1, 2}}
    set_set(st["k"])
    print("set", st["k"])

def classes():
    """Enums and classes, functions and methods."""
    var e = {"k": Dot}
    set_shape(e["k"])
    match e["k"]:
        case Named(n, x):
            print("enum", n, x)
        case _:
            print("enum lost")
    e["k"].grow()
    e["k"].grow()
    match e["k"]:
        case Round(n):
            print("enum method", n)
        case _:
            print("enum method lost")
    var a = {"k": Small(1, 2)}
    set_small(a["k"])
    print("small", a["k"].a, a["k"].b)
    a["k"].reset()
    print("small method", a["k"].a, a["k"].b)
    var g = {"k": Large(0, 0, 0, 0, 0, 0)}
    set_large(g["k"])
    print("large", g["k"].a, g["k"].f)
    g["k"].reset()
    print("large method", g["k"].a, g["k"].f)
    var p = {"k": plain(1)}
    set_plain(p["k"])
    print("class", p["k"].n)
    p["k"].renew()
    print("class method", p["k"].n)
    set_plain(p["k"])
    renew_it(p["k"])
    print("trait", p["k"].n)
    set_int(p["k"].n)
    set_opt(p["k"].o)
    set_int(p["k"].d["in"])
    print("fields", p["k"].n, p["k"].o, p["k"].d)

def keys():
    """Every kind of key."""
    var i = {1: 1, 300: 2}
    set_int(i[300])
    print("int key", i)
    var c = {'a': 1}
    set_int(c['a'])
    print("char key", c)
    var b = {true: 1}
    set_int(b[true])
    print("bool key", b)
    var u: dict[uint8, int] = {uint8(3): 1}
    set_int(u[uint8(3)])
    print("uint8 key", u[uint8(3)])
    var t = {(1, "a"): 1, (2, "b"): 2}
    set_int(t[2, "b"])
    print("tuple key", t)
    var p = {(1, 2): "x"}
    set_str(p[1, 2])
    print("pair key", p)
    var name = "ab"
    var s = {"abc": 1}
    set_int(s[name + "c"])
    print("built key", s)

def main():
    """Run."""
    values()
    classes()
    keys()
