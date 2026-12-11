"""Fuzz harness for std.bgzf's tabix: the input file as the `.tbi` index
of a fixed BGZF VCF file (the second argument), then fetches over
several regions."""

from std.args import argv
from std.bgzf import tabix_open

def main() throws IoError:
    """Read the case named by the first argument (the index), over the
    data file named by the second.

    throws IoError: a file cannot be read or written.
    """
    var data = argv()[0] + ".vcf.gz"
    write_bytes(data, read_bytes(argv()[1])?)?
    write_bytes(data + ".tbi", read_bytes(argv()[0])?)?
    match tabix_open(data):
        case Ok(t):
            print("names", t.names)
            for chrom in ["chr1", "chr2", "chrX"]:
                for r in [(0, 1), (999, 1200), (49999, 50300), (0, 1 << 29), (399000, 999999)]:
                    match t.fetch(chrom, r[0], r[1]):
                        case Ok(lines):
                            print(chrom, r, len(lines), lines[:3])
                        case Err(e):
                            print(chrom, r, "IoError", e.message().split("\0")[0])
        case Err(e):
            print("IoError", e.message().split("\0")[0])
    remove(data)?
    remove(data + ".tbi")?
