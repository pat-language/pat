"""std.bgzf against htslib: tabix queries, a full read, seeks."""

from std.bgzf import bgzf_open, tabix_open
from std.crypto import sha256_hex, encode_utf8

def digest(lines: list[str]) -> str:
    """The first 16 hex digits of the lines' SHA-256, each with its newline.

    lines: the lines.
    returns: the digest prefix.
    """
    var text = ""
    for l in lines:
        text = text + l + "\n"
    return sha256_hex(encode_utf8(text)).slice(0, 16)

def query(name: str, path: str, chrom: str, beg: int, end: int) throws IoError:
    """One region, printed as the expected file has it (tabix's 1-based
    inclusive region, the count, the digest).

    name: vcf or bed.
    path: the data file.
    chrom: the sequence.
    beg: the 1-based start.
    end: the inclusive end.
    throws IoError: the files cannot be read.
    """
    var t = tabix_open(path)?
    var got = t.fetch(chrom, beg - 1, end)?
    print(f"{name} {chrom}:{beg}-{end} {len(got)} {digest(got)}")

def main() throws IoError:
    """Run the checks on tests/data/bgzf (run from the repository root).

    throws IoError: the fixtures cannot be read.
    """
    var d = "tests/data/bgzf/"
    var vcf = d + "t.vcf.gz"
    query("vcf", vcf, "chr1", 1, 1)
    query("vcf", vcf, "chr1", 1000, 1200)
    query("vcf", vcf, "chr1", 50000, 50300)
    query("vcf", vcf, "chr1", 300000, 420000)
    query("vcf", vcf, "chr2", 1, 5000)
    query("vcf", vcf, "chr2", 399000, 999999)
    query("vcf", vcf, "chr3", 1, 100)
    query("vcf", vcf, "chr1", 780000, 800000)
    var bed = d + "t.bed.gz"
    query("bed", bed, "chrA", 1, 500)
    query("bed", bed, "chrA", 100000, 101000)
    query("bed", bed, "chrB", 1, 1)
    query("bed", bed, "chrB", 200000, 230000)
    # the whole file, line by line, the virtual offset of each line kept
    var r = bgzf_open(vcf)?
    var lines: list[str] = []
    var offs: list[int] = []
    var bytes = 0
    while true:
        offs.append(r.tell())
        match r.next():
            case Some(l):
                bytes += l.byte_len() + 1
                lines.append(l)
            case None:
                break
    print(f"all {len(lines)} {digest(lines)} {bytes}")
    # back to a line in the middle by its virtual offset
    r.seek(offs[3001])?
    print(r.read_line()? == lines[3001], r.read_line()? == lines[3002])
    # an uncompressed offset (through t.vcf.gz.gzi): the rest of the line
    # holding it
    var at = 0
    var k = 0
    while at + lines[k].byte_len() + 1 <= 123456:
        at += lines[k].byte_len() + 1
        k += 1
    r.seek_offset(123456)?
    var rest = r.read_line()?
    print(
        rest == lines[k].byte_slice(123456 - at, lines[k].byte_len()),
        r.read_line()? == lines[k + 1],
    )
    var n = 0
    for _ in r:
        n += 1
    print(n == len(lines) - k - 2)
    match bgzf_open(d + "t.vcf.gz.tbi.missing"):
        case Ok(_):
            print("opened a missing file")
        case Err(e):
            print(e.message())
