"""Volatile accesses: every element type at its edges, at negative and
computed indices, from generic functions, methods and closures' callers;
a class with methods of the same names."""

from std.ptr import alloc, ptr_at

K = -9223372036854775807 - 1

def swap[T](p: ptr[T], i: int, v: T) -> T:
    """Write a value and give the old one.

    p: where.
    i: the index.
    v: the new value.
    returns: the old value.
    """
    unsafe:
        old = p.read_volatile(i)
        p.write_volatile(i, v)
        return old

class Uart:
    """A device: a flag register, then a data register.

    base: its registers.
    """
    base: ptr[uint32]

    def ready(self) -> bool:
        """Is the flag set?

        returns: whether.
        """
        unsafe:
            return self.base.read_volatile(0) & uint32(1) != uint32(0)

    def send(self, x: uint32):
        """Wait for the flag, then write.

        x: the data.
        """
        while not self.ready():
            pass
        unsafe:
            self.base.write_volatile(1, x)

class Tape:
    """A class with methods of these names.

    cells: its values.
    """
    cells: list[str]

    def read_volatile(self, i: int) -> str:
        """A cell.

        i: which.
        returns: it.
        """
        return self.cells[i]

    def write_volatile(var self, i: int, x: str):
        """Change a cell.

        i: which.
        x: its text.
        """
        self.cells[i] = x

def note(log: list[str], what: str, i: int) -> int:
    """Say that an argument is evaluated.

    log: where.
    what: which.
    i: its value.
    returns: i.
    """
    print("eval", what, len(log))
    return i

def main():
    """Every type, then the uses."""
    unsafe:
        var i: ptr[int] = alloc(4)
        i.write_volatile(0, K)
        i.write_volatile(1, 9223372036854775807)
        i.write_volatile(2, -1)
        print(
            i.read_volatile(0),
            i.read_volatile(1),
            i.read_volatile(2),
            i.read_volatile(3),
            i[0] == K,
        )
        var f: ptr[float] = alloc(4)
        f.write_volatile(0, 1.7976931348623157e308)
        f.write_volatile(1, -0.0)
        f.write_volatile(2, 5e-324)
        f.write_volatile(3, 3)
        print(f.read_volatile(0), f.read_volatile(1), f.read_volatile(2), f.read_volatile(3))
        var s: ptr[float32] = alloc(3)
        s.write_volatile(0, 3.4e38)
        s.write_volatile(1, float32(0.1))
        s.write_volatile(2, 1e-45)
        print(s.read_volatile(0), s.read_volatile(1), s.read_volatile(2))
        # the narrow types, seen byte by byte: each at its own width
        var bytes: ptr[uint8] = alloc(8)
        for k in range(8):
            bytes.write_volatile(k, 0xAA)
        var i8: ptr[int8] = ptr_at(bytes.addr())
        i8.write_volatile(1, -128)
        print(bytes.to_bytes(8), i8.read_volatile(1), i8.read_volatile(0))
        var i16: ptr[int16] = ptr_at(bytes.addr())
        i16.write_volatile(1, -32768)
        print(bytes.to_bytes(8), i16.read_volatile(1), i16.read_volatile(0))
        var u16: ptr[uint16] = ptr_at(bytes.addr())
        u16.write_volatile(2, 65535)
        print(bytes.to_bytes(8), u16.read_volatile(2), u16.read_volatile(3))
        var i32: ptr[int32] = ptr_at(bytes.addr())
        i32.write_volatile(1, -2147483648)
        print(bytes.to_bytes(8), i32.read_volatile(1), i32.read_volatile(0))
        var u32: ptr[uint32] = ptr_at(bytes.addr())
        u32.write_volatile(0, 4294967295)
        print(bytes.to_bytes(8), u32.read_volatile(0), u32.read_volatile(1))
        var u64: ptr[uint64] = ptr_at(bytes.addr())
        u64.write_volatile(0, 18446744073709551615)
        print(u64.read_volatile(0), bytes.read_volatile(7), bytes[7])
        # a pointer
        var pp: ptr[ptr[int]] = alloc(2)
        pp.write_volatile(0, i)
        var there = pp.read_volatile(0)
        print(there.read_volatile(1), there == i, pp.read_volatile(1).is_null(), pp[0] == i)
        var address: ptr[int] = ptr_at(pp.addr())
        address.write_volatile(1, i.addr() + 16)
        print(address.read_volatile(0) == i.addr(), pp.read_volatile(1).read_volatile(0))
        # a negative index, a computed one
        var back = i.offset(2)
        print(back.read_volatile(-1), back.read_volatile(-2) == K)
        back.write_volatile(-1, 41)
        print(
            i[1],
            swap(i, 1, 42),
            swap(i, 1, 43),
            swap(bytes, 0, uint8(9)),
            bytes[0],
            swap(s, 2, float32(2.5)),
            s[2],
        )
        # the operands once each, in order
        var log: list[str] = []
        i.offset(note(log, "p", 0)).write_volatile(
            note(log, "i", 1),
            i.offset(note(log, "q", 0)).read_volatile(note(log, "j", 1)) + note(log, "v", 1),
        )
        print(i[1])
        # reads whose value nobody uses, a write of the same value twice
        i.read_volatile(0)
        i.read_volatile(0)
        i.write_volatile(3, 5)
        i.write_volatile(3, 5)
        print(i.read_volatile(3) + i.read_volatile(3))
        # the runtime's own state behind a device
        var regs: ptr[uint32] = alloc(2)
        regs.write_volatile(0, 1)
        var uart = Uart(regs)
        for c in [104, 105]:
            uart.send(uint32(c))
        print(regs.read_volatile(1))
        var tape = Tape(["a", "b"])
        tape.write_volatile(1, "c")
        print(tape.read_volatile(0), tape.read_volatile(1))
        regs.free()
        pp.free()
        bytes.free()
        s.free()
        f.free()
        i.free()
