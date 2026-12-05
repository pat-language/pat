"""FASTQ quality filter: keep the reads whose mean Phred quality (+33)
is at least 30 and which hold at most one N; write them out.

Prints the number of reads, the number kept, and the bases kept.

usage: pat run filter.pat <reads.fastq> <kept.fastq>
"""

from std.args import argv


def main() throws IoError:
    """Filter the file named by the first argument into the second.

    throws IoError: a file cannot be read or written.
    """
    var f = open(argv()[0], "r")?
    var out = open(argv()[1], "w")?
    var reads = 0
    var kept = 0
    var bases = 0
    while true:
        name = f.read_line()?
        if name == "":
            break
        seq = f.read_line()?
        plus = f.read_line()?
        qual = f.read_line()?
        reads += 1
        var total = 0
        var n_count = 0
        for q in qual:
            total += int(q) - 33
        for c in seq:
            if c == 'N':
                n_count += 1
        if total >= 30 * len(qual) and n_count <= 1:
            out.write(name + "\n" + seq + "\n" + plus + "\n" + qual + "\n")?
            kept += 1
            bases += len(seq)
    print(reads, kept, bases)
