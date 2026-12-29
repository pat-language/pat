"""Compressed files cut short, or damaged: what is read before the damage
is given, then the reason."""

from std.gzip import gz_open

def counted(path: str) throws IoError:
    """Read the lines one by one.

    path: the file.
    throws IoError: it cannot be opened.
    """
    var g = gz_open(path, "r")?
    var n = 0
    while true:
        match g.read_line():
            case Ok(line):
                if line == "":
                    break
                n += 1
            case Err(e):
                print(n > 1000, e.message())
                break
    print(gz_open(path, "r")?.lines().is_err(), gz_open(path, "r")?.read())

def main() throws IoError:
    """Write a file, damage two copies, read all three.

    throws IoError: a file that cannot be written.
    """
    var g = gz_open("whole.gz", "w")?
    for i in range(20000):
        g.write(f"line {i} {i * i % 7919}\n")?
    g.close()
    var all = read_bytes("whole.gz")?
    print(len(gz_open("whole.gz", "r")?.lines()?))
    write_bytes("cut.gz", all[0:len(all) - 2000])?
    counted("cut.gz")
    var at = len(all) - 2000
    for i in range(at, at + 200):
        all[i] = uint8(255)
    write_bytes("damaged.gz", all)?
    counted("damaged.gz")
    var c = gz_open("cut.gz", "r")?
    while c.skip_line() >= 0:
        pass
