"""k-mer counting: every 21-mer of every read, 2-bit encoded (a k-mer
with an N is skipped), counted in a hash map.

Prints the number of k-mers counted, the number of distinct ones, and
the five most frequent (count descending, then code ascending).

usage: python3 kmer.py <reads.fastq>
"""

import sys

K = 21
MASK = (1 << (2 * K)) - 1
CODE = {"A": 0, "C": 1, "G": 2, "T": 3}


def main() -> None:
    counts: dict[int, int] = {}
    total = 0
    with open(sys.argv[1]) as f:
        line_no = 0
        for line in f:
            line_no += 1
            if line_no % 4 != 2:
                continue
            code = 0
            valid = 0
            for c in line.rstrip("\n"):
                b = CODE.get(c, -1)
                if b < 0:
                    valid = 0
                    code = 0
                    continue
                code = ((code << 2) | b) & MASK
                valid += 1
                if valid >= K:
                    counts[code] = counts.get(code, 0) + 1
                    total += 1
    top = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))[:5]
    print(total, len(counts))
    for code, n in top:
        print(code, n)


main()
