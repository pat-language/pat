"""The header of an ELF file of 64 bits, read in place from its bytes."""

from std.ptr import ptr_at, size_of, static_alloc

@c_layout
class Header:
    """ELF64's file header.

    ident: the magic number and the kind of the file.
    kind: an executable, an object...
    machine: the processor.
    version: 1.
    entry: where it starts.
    phoff: the program headers' place.
    shoff: the section headers' place.
    flags: the processor's.
    ehsize: this header's size.
    phentsize: a program header's.
    phnum: their number.
    shentsize: a section header's.
    shnum: their number.
    shstrndx: the names' section.
    """
    ident: array[uint8, 16]
    kind: uint16
    machine: uint16
    version: uint32
    entry: uint64
    phoff: uint64
    shoff: uint64
    flags: uint32
    ehsize: uint16
    phentsize: uint16
    phnum: uint16
    shentsize: uint16
    shnum: uint16
    shstrndx: uint16

TEXT = "7f454c460201010000000000000000000200b7000100000000000840000000004000000000000000080100000000000000000000400038000300400007000600"
ROOM: ptr[uint8] = static_alloc(size_of(Header), align = 8)

def digit(c: char) -> int:
    """A hexadecimal digit.

    c: the digit.
    returns: its value.
    """
    return int(c) - 48 if int(c) < 58 else int(c) - 87

def main():
    """Run."""
    unsafe:
        for i in range(len(TEXT) // 2):
            ROOM[i] = uint8(digit(TEXT[2 * i]) * 16 + digit(TEXT[2 * i + 1]))
        var h: ptr[Header] = ptr_at(ROOM.addr())
        assert h[0].ident[0] == 0x7f and h[0].ident[1] == 0x45
        print(
            size_of(Header),
            h[0].kind,
            h[0].machine,
            h[0].version,
            h[0].entry,
            h[0].phoff,
            h[0].shoff,
        )
        print(
            h[0].flags,
            h[0].ehsize,
            h[0].phentsize,
            h[0].phnum,
            h[0].shentsize,
            h[0].shnum,
            h[0].shstrndx,
        )
