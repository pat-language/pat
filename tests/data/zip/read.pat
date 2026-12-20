"""std.zip on the archives tests/data/zip/make.py wrote in the current
directory: each entry listed, read whole and in chunks of 1000 bytes."""

from std.zip import zip_open

def show(path: str):
    """List an archive and read each entry whole and in chunks.

    path: the archive.
    """
    match zip_open(path):
        case Err(e):
            print(e)
        case Ok(z):
            for e in z.entries():
                var line = f"{e.name} {e.size} {e.compressed_size} {e.method} {e.date_time} {e.crc} {e.is_dir()}"
                match z.read(e.name):
                    case Err(err):
                        print(f"{line} {err}")
                    case Ok(b):
                        var total = 0
                        for x in b:
                            total += int(x)
                        var streamed: list[uint8] = []
                        var s = z.open_entry(e).unwrap()
                        while true:
                            var c = s.read(1000).unwrap()
                            if len(c) == 0:
                                break
                            streamed.extend(c)
                        print(f"{line} {total} {streamed == b}")

def main():
    """Every archive, then the errors."""
    for f in [
        "plain.zip",
        "z64.zip",
        "cp437.zip",
        "badcrc.zip",
        "big.zip",
        "bigsize.zip",
        "cut.zip",
        "missing.zip",
        "read.pat",
    ]:
        print(f"== {f}")
        show(f)
    var z = zip_open("plain.zip").unwrap()
    print(z.names())
    print(z.read("nope"))
    print(z.get("dir/").is_some(), z.get("nope").is_some())
    print(z.read_text("dir/été.txt"))
    print(z.read_text("deflated.txt").unwrap().byte_len())
    print(z.read_text("stored.bin"))
    var s = z.open("deflated.txt").unwrap()
    z.close()
    print(len(s.read(10).unwrap()))
    print(z.read("stored.bin"))
