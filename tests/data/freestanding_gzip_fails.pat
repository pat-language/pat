"""Gzip files read and written under a system whose calls fail, wait or have
little memory, by the part named (tests/freestanding_target.rs)."""

from std.gzip import gz_open

def reads() throws IoError:
    """Three files written, then read.

    throws IoError: one does not open, or is not written.
    """
    for name, mode in [("z", "w"), ("b", "bgzf")]:
        with var g = gz_open(name, mode)?:
            for i in range(3000):
                g.write(f"{i * i % 7919} {i}\n")?
    write_file("t", "text\n" * 3000)?
    for name in ["z", "b", "t"]:
        var g = gz_open(name, "r")?
        print(name, g.lines().map(lambda l: len(l)), g.read_line().is_ok(), g.close())

def wrote(name: str, mode: str) -> str:
    """Write a file.

    name: its name.
    mode: gz_open's.
    returns: what `close` says.
    """
    var g = gz_open(name, mode).unwrap()
    for i in range(9000):
        g.write(f"{i * i % 7919}\n").unwrap()
    return f"{g.close()}"

def seen(name: str) -> int:
    """Read it.

    name: its name.
    returns: the sum of its lines.
    """
    var n = 0
    for line in gz_open(name, "r").unwrap():
        n += int(line)
    return n

def tasks():
    """One task writes what another reads, through a pipe."""
    for mode in ["w", "bgzf"]:
        var a = spawn wrote(f"pipe:{mode}", mode)
        var b = spawn seen(f"pipe:{mode}")
        print(a.join(), b.join(), sum([i * i % 7919 for i in range(9000)]))

def long(times: int) throws IoError:
    """A long gzip file and a long plain one.

    times: how many times 22,000 bytes.
    throws IoError: one is not written.
    """
    var text = "0123456789 abcdefghij\n" * 1000
    with var g = gz_open("z", "w")?:
        for i in range(times):
            g.write(text)?
    with var f = open("t", "w")?:
        for i in range(times):
            f.write(text)?
    for name in ["z", "t"]:
        var g = gz_open(name, "r")?
        var n = 0
        while g.skip_line() >= 0:
            n += 1
        print(name, n)

def main() throws IoError:
    """Run a part.

    throws IoError: it fails.
    """
    var part = argv()[0]
    if part == "reads":
        reads()
    elif part == "tasks":
        tasks()
    else:
        long(int(argv()[1]))
