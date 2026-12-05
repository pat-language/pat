"""Lists of simd values."""

def main():
    """Run."""
    var r: simd[uint32, 4] = simd([uint32(1), uint32(2), uint32(3), uint32(4)])
    var a = [r, r]
    a[0] = r * uint32(3)
    print(a[0][1], a[1][3], len(a))
    var b = [r] * 3
    b[1] = r + r
    b[-1] = r << uint32(4)
    print(b[0][0], b[1][2], b[2][3])
    b.insert(0, r + uint32(100))
    var p = b.pop().unwrap()
    print(len(b), b[0][0], p[0])
    var s = 0
    for v in b:
        s += int(v.sum())
    print(s)
    var c = b.clone()
    c[0] = r
    print(b[0][0], c[0][0])
    var d = b[1:3]
    print(len(d), d[1][2])
    b.extend(d)
    b.append(r)
    print(len(b), b[5][3])
    var fv: simd[float, 4] = simd([1.5, 2.5, 3.5, 4.5])
    var f = [fv, fv * 2.0]
    print(f[1][2])
    var m: dict[str, simd[uint32, 4]] = {"x": r}
    m["y"] = r + r
    print(m["y"][3], len(m))
    var w: simd[uint64, 8] = simd(uint64(7))
    var ws = [w] * 2
    ws[1] = w * uint64(3)
    print(ws[0][7], ws[1][0])
