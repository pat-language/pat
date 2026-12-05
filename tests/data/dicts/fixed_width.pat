"""Dicts and sets of fixed-width numbers: each key type (int8 to uint64,
float16, bfloat16, float32) against the value types int, float, str,
int8, uint64, float16, bfloat16 and float32, with stores, reads, `in`,
`get`, removal, iteration, `keys`, `values`, `clone`, `==` and display;
the sets of the same element types; dicts that grow; such dicts inside
other values. A dict with a half-precision float on one side and another
number on the other displayed the other side's slots as boxes in the
compiled modes. Each mode prints what the interpreter prints."""

def cell[K: Hash + Eq + Clone, V: Eq + Clone](name: str, ks: list[K], vs: list[V]):
    """One cell of the matrix: a dict of keys K and values V.

    name: the cell's name.
    ks: four keys, the fourth never stored.
    vs: four values.
    """
    var d: dict[K, V] = {}
    d[ks[0].clone()] = vs[0].clone()
    d[ks[1].clone()] = vs[1].clone()
    d[ks[2].clone()] = vs[2].clone()
    print(name, d)
    print(len(d), d[ks[1].clone()] == vs[1], ks[2] in d, ks[3] in d)
    d[ks[1].clone()] = vs[3].clone()
    print(d.get(ks[1].clone()) == Some(vs[3].clone()), d.get(ks[3].clone()) == None)
    d.remove(ks[0].clone())
    print(d)
    for k, v in d.items():
        print(k, v)
    for k in d:
        print(k)
    print(d.keys(), d.values())
    var e = d.clone()
    e[ks[3].clone()] = vs[0].clone()
    print(e == d, len(e), len(d))
    print(e)

def set_cell[K: Hash + Eq + Clone](name: str, ks: list[K]):
    """One set of keys K.

    name: the cell's name.
    ks: four keys, the fourth never added.
    """
    var s: set[K] = set()
    s.add(ks[0].clone())
    s.add(ks[1].clone())
    s.add(ks[2].clone())
    s.add(ks[1].clone())
    print(name, s)
    print(len(s), ks[2] in s, ks[3] in s)
    s.remove(ks[0].clone())
    for k in s:
        print(k)
    print(s)
    var t = s.clone()
    t.add(ks[3].clone())
    print(t == s, len(t), len(s))

def main():
    """Run the matrix."""
    cell("int8 int", [int8(1), int8(2), int8(3), int8(4)], [7, 17, 27, 37])
    cell("int8 float", [int8(1), int8(2), int8(3), int8(4)], [0.5, 1.5, 2.5, 3.5])
    cell("int8 str", [int8(1), int8(2), int8(3), int8(4)], ["a", "b", "c", "d"])
    cell("int8 int8", [int8(1), int8(2), int8(3), int8(4)], [int8(1), int8(2), int8(3), int8(4)])
    cell(
        "int8 uint64",
        [int8(1), int8(2), int8(3), int8(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "int8 float16",
        [int8(1), int8(2), int8(3), int8(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "int8 bfloat16",
        [int8(1), int8(2), int8(3), int8(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "int8 float32",
        [int8(1), int8(2), int8(3), int8(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("int8", [int8(1), int8(2), int8(3), int8(4)])
    cell("int16 int", [int16(1), int16(2), int16(3), int16(4)], [7, 17, 27, 37])
    cell("int16 float", [int16(1), int16(2), int16(3), int16(4)], [0.5, 1.5, 2.5, 3.5])
    cell("int16 str", [int16(1), int16(2), int16(3), int16(4)], ["a", "b", "c", "d"])
    cell(
        "int16 int8",
        [int16(1), int16(2), int16(3), int16(4)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "int16 uint64",
        [int16(1), int16(2), int16(3), int16(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "int16 float16",
        [int16(1), int16(2), int16(3), int16(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "int16 bfloat16",
        [int16(1), int16(2), int16(3), int16(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "int16 float32",
        [int16(1), int16(2), int16(3), int16(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("int16", [int16(1), int16(2), int16(3), int16(4)])
    cell("int32 int", [int32(1), int32(2), int32(3), int32(4)], [7, 17, 27, 37])
    cell("int32 float", [int32(1), int32(2), int32(3), int32(4)], [0.5, 1.5, 2.5, 3.5])
    cell("int32 str", [int32(1), int32(2), int32(3), int32(4)], ["a", "b", "c", "d"])
    cell(
        "int32 int8",
        [int32(1), int32(2), int32(3), int32(4)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "int32 uint64",
        [int32(1), int32(2), int32(3), int32(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "int32 float16",
        [int32(1), int32(2), int32(3), int32(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "int32 bfloat16",
        [int32(1), int32(2), int32(3), int32(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "int32 float32",
        [int32(1), int32(2), int32(3), int32(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("int32", [int32(1), int32(2), int32(3), int32(4)])
    cell("uint8 int", [uint8(1), uint8(2), uint8(3), uint8(4)], [7, 17, 27, 37])
    cell("uint8 float", [uint8(1), uint8(2), uint8(3), uint8(4)], [0.5, 1.5, 2.5, 3.5])
    cell("uint8 str", [uint8(1), uint8(2), uint8(3), uint8(4)], ["a", "b", "c", "d"])
    cell(
        "uint8 int8",
        [uint8(1), uint8(2), uint8(3), uint8(4)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "uint8 uint64",
        [uint8(1), uint8(2), uint8(3), uint8(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "uint8 float16",
        [uint8(1), uint8(2), uint8(3), uint8(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "uint8 bfloat16",
        [uint8(1), uint8(2), uint8(3), uint8(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "uint8 float32",
        [uint8(1), uint8(2), uint8(3), uint8(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("uint8", [uint8(1), uint8(2), uint8(3), uint8(4)])
    cell("uint16 int", [uint16(1), uint16(2), uint16(3), uint16(4)], [7, 17, 27, 37])
    cell("uint16 float", [uint16(1), uint16(2), uint16(3), uint16(4)], [0.5, 1.5, 2.5, 3.5])
    cell("uint16 str", [uint16(1), uint16(2), uint16(3), uint16(4)], ["a", "b", "c", "d"])
    cell(
        "uint16 int8",
        [uint16(1), uint16(2), uint16(3), uint16(4)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "uint16 uint64",
        [uint16(1), uint16(2), uint16(3), uint16(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "uint16 float16",
        [uint16(1), uint16(2), uint16(3), uint16(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "uint16 bfloat16",
        [uint16(1), uint16(2), uint16(3), uint16(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "uint16 float32",
        [uint16(1), uint16(2), uint16(3), uint16(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("uint16", [uint16(1), uint16(2), uint16(3), uint16(4)])
    cell("uint32 int", [uint32(1), uint32(2), uint32(3), uint32(4)], [7, 17, 27, 37])
    cell("uint32 float", [uint32(1), uint32(2), uint32(3), uint32(4)], [0.5, 1.5, 2.5, 3.5])
    cell("uint32 str", [uint32(1), uint32(2), uint32(3), uint32(4)], ["a", "b", "c", "d"])
    cell(
        "uint32 int8",
        [uint32(1), uint32(2), uint32(3), uint32(4)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "uint32 uint64",
        [uint32(1), uint32(2), uint32(3), uint32(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "uint32 float16",
        [uint32(1), uint32(2), uint32(3), uint32(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "uint32 bfloat16",
        [uint32(1), uint32(2), uint32(3), uint32(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "uint32 float32",
        [uint32(1), uint32(2), uint32(3), uint32(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("uint32", [uint32(1), uint32(2), uint32(3), uint32(4)])
    cell("uint64 int", [uint64(1), uint64(2), uint64(3), uint64(4)], [7, 17, 27, 37])
    cell("uint64 float", [uint64(1), uint64(2), uint64(3), uint64(4)], [0.5, 1.5, 2.5, 3.5])
    cell("uint64 str", [uint64(1), uint64(2), uint64(3), uint64(4)], ["a", "b", "c", "d"])
    cell(
        "uint64 int8",
        [uint64(1), uint64(2), uint64(3), uint64(4)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "uint64 uint64",
        [uint64(1), uint64(2), uint64(3), uint64(4)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "uint64 float16",
        [uint64(1), uint64(2), uint64(3), uint64(4)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "uint64 bfloat16",
        [uint64(1), uint64(2), uint64(3), uint64(4)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "uint64 float32",
        [uint64(1), uint64(2), uint64(3), uint64(4)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("uint64", [uint64(1), uint64(2), uint64(3), uint64(4)])
    cell("float16 int", [float16(0.5), float16(1.5), float16(2.5), float16(3.5)], [7, 17, 27, 37])
    cell(
        "float16 float",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        [0.5, 1.5, 2.5, 3.5],
    )
    cell(
        "float16 str",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        ["a", "b", "c", "d"],
    )
    cell(
        "float16 int8",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "float16 uint64",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "float16 float16",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "float16 bfloat16",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "float16 float32",
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("float16", [float16(0.5), float16(1.5), float16(2.5), float16(3.5)])
    cell(
        "bfloat16 int",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [7, 17, 27, 37],
    )
    cell(
        "bfloat16 float",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [0.5, 1.5, 2.5, 3.5],
    )
    cell(
        "bfloat16 str",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        ["a", "b", "c", "d"],
    )
    cell(
        "bfloat16 int8",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "bfloat16 uint64",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "bfloat16 float16",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "bfloat16 bfloat16",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "bfloat16 float32",
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("bfloat16", [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)])
    cell("float32 int", [float32(0.5), float32(1.5), float32(2.5), float32(3.5)], [7, 17, 27, 37])
    cell(
        "float32 float",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        [0.5, 1.5, 2.5, 3.5],
    )
    cell(
        "float32 str",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        ["a", "b", "c", "d"],
    )
    cell(
        "float32 int8",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        [int8(1), int8(2), int8(3), int8(4)],
    )
    cell(
        "float32 uint64",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        [uint64(1), uint64(2), uint64(3), uint64(4)],
    )
    cell(
        "float32 float16",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        [float16(0.5), float16(1.5), float16(2.5), float16(3.5)],
    )
    cell(
        "float32 bfloat16",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        [bfloat16(0.5), bfloat16(1.5), bfloat16(2.5), bfloat16(3.5)],
    )
    cell(
        "float32 float32",
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
        [float32(0.5), float32(1.5), float32(2.5), float32(3.5)],
    )
    set_cell("float32", [float32(0.5), float32(1.5), float32(2.5), float32(3.5)])
    grow()
    nested()

def grow():
    """Dicts that grow across several index sizes, updated and read back."""
    var a: dict[float16, int] = {}
    var b: dict[int, float16] = {}
    var c: dict[bfloat16, uint8] = {}
    var d: dict[float32, float16] = {}
    for i in range(300):
        a[float16(i % 200)] = i
        b[i % 150] = float16(i % 100)
        c[bfloat16(i % 100)] = uint8(i % 250)
        d[float32(i % 120) + 0.25] = float16(i % 64)
    print(len(a), len(b), len(c), len(d))
    print(
        a[float16(7)],
        a[float16(199)],
        b[7],
        b[149],
        c[bfloat16(5)],
        c[bfloat16(99)],
        d[float32(3) + 0.25],
        d[float32(119) + 0.25],
    )
    var total = 0
    for k, v in a.items():
        total += int(k) * 3 + v
    for k, v in b.items():
        total += k + int(v)
    print(total)
    for i in range(0, 200, 2):
        a.remove(float16(i))
    print(len(a), float16(2) in a, float16(3) in a)
    a[float16(4)] = 4
    print(a[float16(4)], len(a))

def nested():
    """Such dicts inside other values, displayed and compared by the runtime's own code."""
    var h: dict[float16, int] = {}
    h[float16(0.0)] = 1
    print(h)
    var hs: list[dict[float16, int]] = [h.clone(), h.clone()]
    hs[1][float16(1.5)] = 2
    print(hs, hs[0] == hs[1])
    var m: dict[str, dict[int8, bfloat16]] = {}
    m["x"] = {int8(1): bfloat16(0.5)}
    m["y"] = {int8(2): bfloat16(1.5), int8(3): bfloat16(2.5)}
    print(m)
    var t = (h.clone(), 5)
    print(t)
