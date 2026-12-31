"""`File.read_bytes` and `File.write_bytes` on files: the bytes as they are,
in turn with the reads and the writes of text. The argument is the size of
the largest file: 1 for 160 KB, 8 for 1.3 MB."""

from std.crypto import decode_utf8_lossy, encode_utf8

def made(size: int) -> list[uint8]:
    """Lines of every length up to 60, some ended by a CRLF, then a run
    without a newline over the largest buffer, then every byte.

    size: how many times 160 KB.
    returns: them.
    """
    var out: list[uint8] = []
    for i in range(3000 * size):
        for k in range(i * 7 % 61):
            out.append(uint8(97 + (i + k) % 26))
        if i % 5 == 0:
            out.append(uint8(13))
        out.append(uint8(10))
    for i in range(70000 * size):
        out.append(uint8(48 + i % 10))
    for i in range(256):
        out.append(uint8(i))
    return out

def line_at(all: list[uint8], at: int) -> (str, int):
    """The line that starts at a byte.

    all: the file's bytes.
    at: the byte.
    returns: the line, and where the next one starts.
    """
    var end = at
    while end < len(all) and all[end] != uint8(10):
        end += 1
    var next = end + 1 if end < len(all) else end
    if next > end and end > at and all[end - 1] == uint8(13):
        end -= 1
    return (decode_utf8_lossy(all[at:end]), next)

def mixed(path: str, all: list[uint8], sizes: list[int], seed: int) -> str throws IoError:
    """Reads of every kind, in an order that `seed` gives, each compared with
    the bytes that the file has there.

    path: the file.
    all: its bytes.
    sizes: what `read_bytes` asks for.
    seed: the order.
    returns: how many reads there were, and the last one's length.
    throws IoError: no.
    """
    var f = open(path)?
    var at = 0
    var x = seed
    var n = 0
    while at < len(all) - 2000:
        x = (x * 1103515245 + 12345) % 2147483648
        n += 1
        match x // 65536 % 4:
            case 0:
                line, next = line_at(all, at)
                assert f.read_line()? == line, f"read_line at {at}"
                at = next
            case 1:
                line, next = line_at(all, at)
                assert f.next() == Some(line), f"next at {at}"
                at = next
            case _:
                var k = sizes[x // 262144 % len(sizes)]
                var b = f.read_bytes(k)?
                var end = min(at + max(k, 1), len(all))
                assert b == all[at:end], f"read_bytes({k}) at {at}"
                at = end
    var rest = len(all) - at
    if seed % 2 == 0:
        assert f.read()? == decode_utf8_lossy(all[at:]), "read"
    else:
        assert f.read_bytes(1 << 62)? == all[at:], "the rest"
    assert (
        f.read_bytes(10)? == []
        and f.read_bytes(0)? == []
        and f.read_bytes(1 << 20)? == []
    ), "the end"
    assert f.next() == None and f.read()? == "", "the end, as text"
    return f"{n} reads, then {rest} bytes"

def edges(path: str, all: list[uint8], rooms: list[int]) throws IoError:
    """Two reads that meet on each side of a buffer's end.

    path: the file.
    all: its bytes.
    rooms: the buffers' sizes.
    throws IoError: no.
    """
    for room in rooms:
        for first in [room - 1, room, room + 1]:
            for second in [1, room - 1, room, room + 1]:
                var f = open(path)?
                assert f.read_bytes(first)? == all[:first], f"{first}"
                var end = min(first + second, len(all))
                assert f.read_bytes(second)? == all[first:end], f"{first}, {second}"
                line, _ = line_at(all, end)
                assert f.read_line()? == line, f"{first}, {second}, a line"

def small() throws IoError:
    """What each call gives, on few bytes.

    throws IoError: no.
    """
    with var f = open("small", "w"):
        print(f.write("name é\r\n"), f.write_bytes([uint8(0), uint8(255), uint8(13), uint8(10)]))
        print(f.write_bytes([]), f.write("a\nb"), f.write_bytes([uint8(10), uint8(195)]))
    with var f = open("small", "a"):
        f.write_bytes([uint8(169)])?
    with var f = open("small"):
        print(f.read_line()?, f.read_bytes(2)?, f.read_bytes(0)?, f.read_bytes(-7)?, f.next())
        print(f.read_bytes(1)?, f.read()?, f.read_bytes(3)?)
    with var f = open("small"):
        print(f.read_bytes(6)?, f.lines()?, f.read_bytes(1)?)
    var e = open("empty", "w")?
    e.write_bytes([])?
    e.close()?
    e = open("empty")?
    print(e.read_bytes(1)?, e.read_bytes(0)?, e.read_bytes(1 << 62)?, e.read_line()?)

def seen(all: list[uint8]) throws IoError:
    """A program reads what it wrote before the file is closed, and `write`
    and `write_bytes` keep their order over the buffer's end.

    all: bytes to write.
    throws IoError: no.
    """
    var f = open("order", "w")?
    var want: list[uint8] = []
    for i in range(12):
        f.write(f"piece {i}\n")?
        want.extend(encode_utf8(f"piece {i}\n"))
        var b = all[i:i + 4096 * i]
        f.write_bytes(b)?
        want.extend(b)
        if i % 5 == 0:
            assert open("order")?.read_bytes(1 << 30)? == want, f"after {i}"
    f.close()?
    assert open("order")?.read_bytes(len(want))? == want, "all of it"

def main() throws IoError:
    """Each in turn.

    throws IoError: a file that does not open.
    """
    small()
    var size = int(argv()[0])
    var all = made(size)
    with var f = open("all", "w"):
        f.write_bytes(all)?
    print(len(all), open("all")?.read_bytes(len(all))? == all)
    print(mixed("all", all, [1, 7, 100, 0, -1], 1))
    print(mixed("all", all, [4095, 4096, 4097, 3], 2))
    print(mixed("all", all, [65535, 65536, 65537, 5], 3))
    print(mixed("all", all, [1, 4097, 30000, 70000, 200000], 4))
    edges("all", all, [4096, 8192] if size == 1 else [4096, 65536, 1 << 20])
    seen(all)
    var g = open("copy", "w")?
    with var f = open("all"):
        while true:
            var b = f.read_bytes(65536)?
            if len(b) == 0:
                break
            g.write_bytes(b)?
    g.close()?
    print(open("copy")?.read_bytes(1 << 40)? == all)
