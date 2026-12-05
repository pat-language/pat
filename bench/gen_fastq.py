"""Write the benchmark's synthetic FASTQ file, deterministically.

Reads are 150 bases sampled from a random 1 Mb reference (so k-mers
repeat as in real data), with 1% substitutions and the odd N; the
qualities are Phred+33, mostly high, with a low tail in a quarter of
the reads (so a quality filter has work to do).

usage: python3 gen_fastq.py <reads> <out.fastq>
"""

import random
import sys


def main() -> None:
    n = int(sys.argv[1])
    out = sys.argv[2]
    rng = random.Random(20261025)
    ref = "".join(rng.choice("ACGT") for _ in range(1_000_000))
    with open(out, "w") as f:
        for i in range(n):
            start = rng.randrange(len(ref) - 150)
            seq = list(ref[start:start + 150])
            for j in range(150):
                r = rng.random()
                if r < 0.01:
                    seq[j] = rng.choice("ACGT")
                elif r < 0.0105:
                    seq[j] = "N"
            low = rng.random() < 0.25
            quals = []
            for j in range(150):
                q = rng.randint(30, 41)
                if low and j > 75:
                    q = rng.randint(2, 25)
                quals.append(chr(q + 33))
            f.write(f"@read{i}\n{''.join(seq)}\n+\n{''.join(quals)}\n")


main()
