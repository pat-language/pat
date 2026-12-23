"""The std readers on malformed input: each gives text, a value or the
error its API promises, the same in every mode."""

from std.bgzf import bgzf_open, tabix_open
from std.crypto import decode_utf8_lossy
from std.csv import csv_reader, csv_split
from std.json import json_dumps, json_loads
from std.yaml import yaml_loads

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

def patterns():
    """regex() checks a character class name, and refuses a NUL, before
    the C library reads the pattern."""
    for p in [
        "[[:" + "é" * 32 + ":]]",
        "x[^[:dígit:]]",
        "[]a[:alpha:]]+",
        "a" + str(char(0)) + "b",
    ]:
        match regex(p):
            case Ok(r):
                print(r.find_all("a]é1"))
            case Err(e):
                print(e)

def aliases():
    """Nested YAML aliases stop at the document's budget."""
    var text = "a: &a [lol, lol, lol, lol, lol, lol, lol, lol, lol]\n"
    var names = "abcdefghi"
    for k in range(1, 9):
        var p = names.byte_slice(k - 1, k)
        var q = names.byte_slice(k, k + 1)
        text = text + q + ": &" + q + " [" + ", ".join([f"*{p}" for _ in range(9)]) + "]\n"
    try:
        print(json_dumps(yaml_loads(text)).byte_len())
    except ValueError as e:
        print(e)

def unclosed_quote() throws IoError:
    """csv_reader reads a quote never closed in one pass.

    throws IoError: a file cannot be written or read.
    """
    var parts: list[str] = ["x,\""]
    for _ in range(20000):
        parts.append("abcdefghi\n")
    write_file("malformed.csv", "".join(parts))?
    for rec in csv_reader("malformed.csv", ',')?:
        print(len(rec), rec[0], rec[1].byte_len())
    remove("malformed.csv")?

def main() throws IoError:
    """Run each case.

    throws IoError: a file cannot be written or read.
    """
    invalid_utf8()
    parsers()
    patterns()
    aliases()
    unclosed_quote()

def le(v: int, n: int) -> str:
    """A little-endian integer's bytes, each below 128, as text.

    v: the value.
    n: its width.
    returns: the bytes.
    """
    var out: list[str] = []
    var x = v
    for _ in range(n):
        out.append(str(char(x % 256)))
        x = x // 256
    return "".join(out)

def parsers() throws IoError:
    """json, yaml and tabix raise the error their API promises.

    throws IoError: a file cannot be written.
    """
    for text in ["aaé", "[true, falsé]"]:
        try:
            print(json_dumps(json_loads(text)))
        except ValueError as e:
            print(e)
    for text in ["!!%73tr 5", "!!s%C3%A9q [1]", "a: !x%C3 y"]:
        try:
            print(json_dumps(yaml_loads(text), ensure_ascii = false))
        except ValueError as e:
            print(e)
    var g = gz_open("malformed.vcf.gz", "bgzf")?
    g.write("#CHROM\tPOS\tID\tREF\tALT\nchr1\t10\t.\tACGT\tA\nchr1\t20\t.\tA\tC\t50\n")?
    g.close()
    # tabix -p vcf: one sequence, one bin holding one chunk, one linear offset
    var ix = "TBI" + le(1, 1) + le(1, 4) + le(2, 4) + le(1, 4) + le(2, 4) + le(0, 4) + le(35, 4)
    ix = ix + le(0, 4) + le(5, 4) + "chr1" + le(0, 1) + le(1, 4) + le(0, 4) + le(1, 4)
    ix = ix + le(0, 8) + le(0x7F7F7F7F7F7F, 8) + le(1, 4) + le(0, 8)
    for cut in [0, 6]:
        var w = gz_open("malformed.vcf.gz.tbi", "bgzf")?
        w.write(ix.byte_slice(0, ix.byte_len() - cut))?
        w.close()
        match tabix_open("malformed.vcf.gz"):
            case Ok(t):
                var table = move t
                var lines = table.fetch("chr1", 0, 100)?
                print(lines)
            case Err(e):
                print(e)
    remove("malformed.vcf.gz")?
    remove("malformed.vcf.gz.tbi")?
