"""ptr.to_bytes."""


def main():
    """Copy bytes out of memory."""
    unsafe:
        var p: ptr[uint8] = alloc(300)
        for i in range(300):
            p[i] = uint8(i % 251)
        var xs = p.to_bytes(300)
        print(len(xs), xs[0], xs[250], xs[251], xs[299])
        xs.append(uint8(7))
        print(len(xs), xs[300])
        print(p.offset(5).to_bytes(3))
        print(p.to_bytes(0), p.to_bytes(-2))
        var total = 0
        for b in xs:
            total += int(b)
        print(total)
        p.free()
