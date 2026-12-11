"""The std readers on malformed input: each gives text, a value or the
error its API promises, the same in every mode."""

from std.bgzf import bgzf_open
from std.crypto import decode_utf8_lossy

def gz_bytes() -> list[uint8]:
    """A BGZF file (one stored block, then the end-of-file block) whose
    lines hold ill-formed UTF-8.

    returns: its bytes.
    """
    var b: list[uint8] = []
    for x in [
        31,
        139,
        8,
        4,
        0,
        0,
        0,
        0,
        0,
        255,
        6,
        0,
        66,
        67,
        2,
        0,
        54,
        0,
        1,
        24,
        0,
        231,
        255,
        111,
        107,
        32,
        195,
        169,
        10,
        98,
        97,
        100,
        32,
        255,
        254,
        32,
        101,
        110,
        100,
        10,
        99,
        117,
        116,
        32,
        226,
        130,
        10,
        49,
        220,
        199,
        236,
        24,
        0,
        0,
        0,
        31,
        139,
        8,
        4,
        0,
        0,
        0,
        0,
        0,
        255,
        6,
        0,
        66,
        67,
        2,
        0,
        30,
        0,
        1,
        0,
        0,
        255,
        255,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ]:
        b.append(uint8(x))
    return b

def show(s: str):
    """A line read: its lengths, an end slice and its reverse.

    s: the line.
    """
    print(len(s), s.byte_len(), f"[{s}]", f"<{s[-2:]}>", s.reversed())

def invalid_utf8() throws IoError:
    """Ill-formed UTF-8 is read as U+FFFD by every reader.

    throws IoError: a file cannot be written or read.
    """
    var gz = gz_bytes()
    write_bytes("malformed.gz", gz)?
    write_bytes("malformed.txt", gz[23:47])?
    for line in open("malformed.txt", "r")?:
        show(line)
    print(len(open("malformed.txt", "r")?.read()?))
    for line in gz_open("malformed.gz", "r")?:
        show(line)
    for line in bgzf_open("malformed.gz")?:
        show(line)
    match read_file("malformed.txt"):
        case Ok(t):
            print(t)
        case Err(e):
            print("read_file:", e)
    print(decode_utf8_lossy(gz[23:47]).split("\n"))
    remove("malformed.gz")?
    remove("malformed.txt")?

def main() throws IoError:
    """Run each case.

    throws IoError: a file cannot be written or read.
    """
    invalid_utf8()
