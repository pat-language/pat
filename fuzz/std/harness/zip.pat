"""Fuzz harness for std.zip: the input opened as an archive, each entry
listed, read whole and read in chunks of 1000 bytes (the two must
agree). An entry is read by its record, not its name, and names and
messages are printed up to a NUL character: a compiled program's str
ends there."""

from std.args import argv
from std.zip import zip_open

def cut(s: str) -> str:
    """A text up to its first NUL character.

    s: the text.
    returns: what comes before the NUL.
    """
    return s.split("\0")[0]

def main():
    """Read the archive named by the first argument."""
    match zip_open(argv()[0]):
        case Err(e):
            print(cut(e.message()))
        case Ok(z):
            print([cut(n) for n in z.names()])
            for e in z.entries():
                var line = f"{cut(e.name)} {e.size} {e.compressed_size} {e.method} {e.date_time} {e.crc} {e.is_dir()}"
                match z.read_entry(e):
                    case Err(err):
                        print(line, cut(err.message()))
                    case Ok(b):
                        var total = 0
                        for x in b:
                            total += int(x)
                        var streamed: list[uint8] = []
                        match z.open_entry(e):
                            case Err(err):
                                panic("open_entry failed where read succeeded: " + cut(err.message()))
                            case Ok(s):
                                while true:
                                    var c = s.read(1000).unwrap()
                                    if len(c) == 0:
                                        break
                                    streamed.extend(c)
                        if streamed != b:
                            panic("read and the chunked read differ")
                        print(line, len(b), total)
            z.close()
