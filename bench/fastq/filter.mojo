# FASTQ quality filter: keep the reads whose mean Phred quality (+33)
# is at least 30 and which hold at most one N; write them out.
#
# Prints the number of reads, the number kept, and the bases kept.
#
# usage: mojo build filter.mojo && ./filter <reads.fastq> <kept.fastq>

from std.sys import argv


def main() raises:
    var text: String
    with open(String(argv()[1]), "r") as f:
        text = f.read()
    var lines = text.splitlines()
    var reads = 0
    var kept = 0
    var bases = 0
    var out = String()
    var i = 0
    while i + 3 < len(lines):
        var seq = lines[i + 1]
        var qual = lines[i + 3]
        reads += 1
        var total = 0
        for q in qual.as_bytes():
            total += Int(q) - 33
        var n_count = 0
        for c in seq.as_bytes():
            if c == UInt8(ord("N")):
                n_count += 1
        if total >= 30 * qual.byte_length() and n_count <= 1:
            out += lines[i] + "\n" + seq + "\n" + lines[i + 2] + "\n" + qual + "\n"
            kept += 1
            bases += seq.byte_length()
        i += 4
    with open(String(argv()[2]), "w") as f:
        f.write(out)
    print(reads, kept, bases)
