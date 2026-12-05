"""FASTQ quality filter: keep the reads whose mean Phred quality (+33)
is at least 30 and which hold at most one N; write them out.

Prints the number of reads, the number kept, and the bases kept.

usage: python3 filter.py <reads.fastq> <kept.fastq>
"""

import sys


def main() -> None:
    reads = kept = bases = 0
    with open(sys.argv[1]) as f, open(sys.argv[2], "w") as out:
        while True:
            name = f.readline()
            if not name:
                break
            seq = f.readline().rstrip("\n")
            plus = f.readline()
            qual = f.readline().rstrip("\n")
            reads += 1
            total = 0
            for q in qual:
                total += ord(q) - 33
            if total >= 30 * len(qual) and seq.count("N") <= 1:
                out.write(name)
                out.write(seq + "\n")
                out.write(plus)
                out.write(qual + "\n")
                kept += 1
                bases += len(seq)
    print(reads, kept, bases)


main()
