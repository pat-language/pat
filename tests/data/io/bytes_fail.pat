"""`File.read_bytes` and `File.write_bytes` that fail, one case a run (its
name an argument)."""

from std.process import close_fd, fdopen, open_fd, pipe, set_blocking, write_fd

def refused() throws IoError:
    """A directory, a file open for writing, one open for reading.

    throws IoError: they cannot be opened.
    """
    var d = fdopen(open_fd(".")?)?
    print(d.read_bytes(3), d.read_bytes(1 << 62), d.read_bytes(0))
    with var f = open("written", "w"):
        print(f.read_bytes(1), f.write_bytes([uint8(107)]), f.read_bytes(100000), f.write("ept"))
    with var f = open("written"):
        print(f.write_bytes([uint8(1)] * 70000).is_err(), f.read_bytes(9))

def piped() throws IoError:
    """A pipe that has not all the bytes yet: they stay for the next call,
    whichever it is.

    throws IoError: the pipe cannot be made.
    """
    r, w = pipe()?
    set_blocking(r, false)?
    write_fd(w, "one\ntw")?
    var f = fdopen(r)?
    print(f.read_bytes(100), f.read_line(), f.read_bytes(3))
    write_fd(w, "o")?
    print(f.read_bytes(3), f.read_bytes(1))
    # (then more of them than the buffer holds)
    var text = "0123456789" * 6000
    write_fd(w, text)?
    print(f.read_bytes(1 << 62))
    write_fd(w, text)?
    print(f.read_bytes(1 << 62))
    write_fd(w, "end\nof it")?
    var b = f.read_bytes(119999)?
    print(len(b), b[0], b[-1], f.read_bytes(1 << 20), f.next(), f.read())
    write_fd(w, "!")?
    close_fd(w)?
    print(f.read_bytes(1 << 20), f.read_bytes(1 << 20), f.read_bytes(1))

def main() throws IoError:
    """The case asked for.

    throws IoError: what cannot be opened.
    """
    var what = argv()[0]
    write_file("some", "a\nb\n")?
    var f = open("some", "a" if what.ends_with("write") else "r")?
    if what == "refused":
        refused()
    elif what == "piped":
        piped()
    elif what == "closed read":
        f.close()?
        print(f.read_bytes(1))
    elif what == "closed write":
        f.close()?
        print(f.write_bytes([]))
    elif what == "taken read":
        print(f.read_bytes(1)?)
        var g = f.take()
        print(g.read_bytes(1)?)
        flush()
        print(f.read_bytes(1))
    else:
        f.write_bytes([uint8(99)])?
        var g = f.take()
        g.write_bytes([uint8(10)])?
        g.close()?
        print([read_file("some")?])
        flush()
        print(f.write_bytes([uint8(1)]))
