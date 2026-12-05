"""String scan: the records of a 100 MB text counted four ways.

Each record of the FASTA-like text starts with a `>`: the scans are the
characters of `for c in s`, `s[i]` by code point, `s.byte(i)` by byte,
and `s.find_from(">", i)`, which jumps to the next marker. Prints each
count and its time in milliseconds.

Run it compiled (`pat run scan.pat [records]`, 1,000,000 records by
default): the interpreter decodes the string at each `s[i]`.
"""

from std.args import argv
from std.time import perf_counter

def text(records: int) -> str:
    """The text: each record a header line and a line of 92 bases.

    records: how many.
    returns: the text, about 100 bytes a record.
    """
    var bases = "ACGTTGCAACGTACGGTACCATGACTTGACGATCGATCGTAGCTAGCTAGGCTAGCATCGATCGACTGACTAGCTAGCATCGACGTAGCTAG"
    var parts: list[str] = []
    for i in range(records):
        parts.append(f">r{i}\n{bases}\n")
    return "".join(parts)

def by_char(s: str) -> int:
    """The markers, character by character.

    s: the text.
    returns: how many.
    """
    var n = 0
    for c in s:
        if c == '>':
            n += 1
    return n

def by_index(s: str) -> int:
    """The markers, by code-point index.

    s: the text.
    returns: how many.
    """
    var n = 0
    for i in range(len(s)):
        if s[i] == '>':
            n += 1
    return n

def by_byte(s: str) -> int:
    """The markers, by byte offset.

    s: the text.
    returns: how many.
    """
    var n = 0
    for i in range(s.byte_len()):
        if s.byte(i) == uint8(62):
            n += 1
    return n

def by_find(s: str) -> int:
    """The markers, each found from the one before.

    s: the text.
    returns: how many.
    """
    var n = 0
    var i = s.find(">")
    while i >= 0:
        n += 1
        i = s.find_from(">", i + 1)
    return n

def main():
    """Build the text, then time each scan."""
    var records = 1000000
    if len(argv()) > 0:
        records = int(argv()[0])
    var s = text(records)
    print(f"text: {s.byte_len()} bytes")
    var t = perf_counter()
    var n = by_char(s)
    print(f"for c in s:   {n} records, {int((perf_counter() - t) * 1000.0)} ms")
    t = perf_counter()
    n = by_index(s)
    print(f"s[i]:         {n} records, {int((perf_counter() - t) * 1000.0)} ms")
    t = perf_counter()
    n = by_byte(s)
    print(f"s.byte(i):    {n} records, {int((perf_counter() - t) * 1000.0)} ms")
    t = perf_counter()
    n = by_find(s)
    print(f"s.find_from:  {n} records, {int((perf_counter() - t) * 1000.0)} ms")
