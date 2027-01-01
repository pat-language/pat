"""What std.gzip answers, in an empty directory and with a gzip or a plain
text as its input, on the host and on a system of a platform module
(tests/freestanding_target.rs)."""

from std.crypto import encode_utf8
from std.fs import exists, mkdir, read_bytes, write_bytes
from std.gzip import gunzip, gz_open, gzip

def some(n: int) -> list[uint8]:
    """Bytes that compress a little.

    n: how many.
    returns: them.
    """
    var x = 7
    var out: list[uint8] = []
    for i in range(n):
        x = (x * 1103515245 + 12345) % 2147483648
        out.append(uint8((x >> 16) % 7 + i % 50))
    return out

def memory() throws IoError:
    """The functions on bytes.

    throws IoError: never.
    """
    var data = some(3000)
    for n, levels in [(0, [0, 6]), (300, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]), (3000, [1, 6])]:
        for level in levels:
            var z = gzip(data[0:n], level)
            print(n, level, len(z), gunzip(z)? == data[0:n])
            write_bytes(f"{n} at {level}", z)?
    print(gzip(data) == gzip(data, 6))
    print(gzip([uint8(104), uint8(105)]))
    var two = gzip(data[0:200])
    two.extend([uint8(0)] * 5)
    two.extend(gzip([]))
    two.extend(gzip(data[200:300]))
    two.append(uint8(0))
    print(gunzip(two)? == data[0:300], gunzip([]), gunzip([uint8(0)] * 3))
    var z = gzip(data[0:300])
    for n in [1, 2, 9, 10, 40, len(z) - 8, len(z) - 1]:
        print(n, gunzip(z[0:n]))
    for at in [0, 1, 2, 3, 12, len(z) - 8, len(z) - 1]:
        var bad = z[0:len(z)]
        bad[at] = uint8(int(bad[at]) ^ 255)
        print(at, gunzip(bad))
    two.append(uint8(1))
    print(gunzip(two))

def shown(line: str) -> str:
    """A line, or the length of a long one.

    line: the line.
    returns: what to print.
    """
    return line if len(line) < 60 else f"{len(line)} characters, {line[len(line) - 4:len(line)]}"

def told(path: str) -> str:
    """A file read by each method.

    path: its name.
    returns: what they say.
    """
    var out: list[str] = []
    match gz_open(path, "r"):
        case Err(e):
            return e.message()
        case Ok(whole):
            var text = whole.read()
            out.append(f"{text.is_ok()} {shown(text.unwrap_or("none"))}")
            out.append(f"{whole.read()} {whole.read_line()} {whole.lines()}")
            out.append(f"{whole.close()} {whole.close()}")
    var g = gz_open(path, "r").unwrap()
    for i in range(3):
        match g.read_line():
            case Ok(line):
                out.append(f"<{shown(line)}>")
            case Err(e):
                out.append(e.message())
    match g.lines():
        case Ok(rest):
            out.append(f"{len(rest)} {[shown(line) for line in rest[0:3]]}")
        case Err(e):
            out.append(e.message())
    return "\n  ".join(out)

def in_place(path: str) -> none:
    """The lines read where they are.

    path: the file.
    """
    var g = gz_open(path, "r").unwrap()
    while true:
        var n = g.skip_line()
        if n < 0:
            break
        if n > 2 and g.line_byte(0) < uint8(128):
            print(n, g.line_byte(0), g.line_byte(-1), g.line_slice(1, 3), len(g.line_text()))
    var count = 0
    for line in gz_open(path, "r").unwrap():
        count += len(line)
    print(count, [g.line_text()], g)

def written(path: str, mode: str, pieces: list[str]) throws IoError:
    """Write a file.

    path: its name.
    mode: gz_open's.
    pieces: what `write` is given.
    throws IoError: it is not written.
    """
    with var g = gz_open(path, mode)?:
        for p in pieces:
            g.write(p)?

def files() throws IoError:
    """Files written and read again, and files made of bytes.

    throws IoError: one is not written.
    """
    var lines: list[str] = []
    for i in range(1000):
        lines.append(f"line {i} {i * i % 7919}\n")
    var texts = [
        ("empty", [""]),
        ("none", []),
        ("one", ["one"]),
        ("few", ["one\r\n", "\n", "héllo 😀\nn\0ul\0\n\0"]),
        ("lines", lines.clone()),
        ("whole", ["".join(lines)]),
        ("long", ["first\n" + "ébc" * 40000 + "xyz\n", "last " + "z" * 70000]),
    ]
    for name, pieces in texts:
        for mode in ["w", "bgzf"]:
            var path = f"{name}.{mode}"
            written(path, mode, pieces)
            print(path, told(path))
            if name != "long":
                print(gunzip(read_bytes(path)?)? == encode_utf8("".join(pieces)))
        var plain = f"{name}.txt"
        write_file(plain, "".join(pieces))?
        print(plain, told(plain))
    for path in ["few.w", "few.txt", "long.bgzf", "long.txt"]:
        in_place(path)
    # written again, shorter
    written("whole.w", "w", ["short\n"])
    print(told("whole.w"))

def damaged() throws IoError:
    """Files that are no whole gzip.

    throws IoError: one is not written.
    """
    var z = read_bytes("lines.w")?
    var small = gzip(some(40))
    var made: list[tuple[str, list[uint8]]] = [
        ("cut", z[0:len(z) - 1000]),
        ("cut in the length", z[0:len(z) - 2]),
        ("cut in the header", z[0:5]),
        ("magic", z[0:2]),
        ("half", z[0:1]),
    ]
    var bad = z[0:len(z)]
    for i in range(200):
        bad[len(z) - 1000 + i] = uint8(255)
    made.append(("bad", bad))
    var sum = small[0:len(small)]
    sum[len(sum) - 8] = uint8(int(sum[len(sum) - 8]) ^ 1)
    made.append(("bad sum", sum))
    var more = small[0:len(small)]
    more.extend(encode_utf8("no gzip\n"))
    made.append(("more", more))
    var twice = gzip(encode_utf8("a\nb"))
    twice.extend(gzip(encode_utf8("c\nd\n")))
    made.append(("twice", twice))
    for name, bytes in made:
        write_bytes(name, bytes)?
        print(name, told(name))

def refused() throws IoError:
    """What does not open, or is not written.

    throws IoError: a directory is not made.
    """
    mkdir("d")?
    for mode in ["r", "w", "bgzf"]:
        for path in ["", "no", "no/x", "d", "a\0b"]:
            if path == "no" and mode != "r":
                continue
            match gz_open(path, mode):
                case Ok(g):
                    print(mode, [path], g.read_line(), g.read(), g.close())
                case Err(e):
                    print(mode, e.message())
    print(exists("no"), exists("a"))
    for mode in ["w", "bgzf"]:
        var g = gz_open("closed", mode)?
        print(g.write("x"), g.close(), g.close())

def main() throws IoError:
    """Run.

    throws IoError: one of them fails.
    """
    memory()
    files()
    damaged()
    refused()
    print(told("/dev/stdin"))
