#!/bin/bash
# std.bgzf's test data (tests/pat_cli.rs, bgzf_random_access_...): a VCF and a BED,
# bgzipped (the VCF with a .gzi index) and tabix-indexed, and tabix's answers
# (lines, SHA-256 prefix) for the regions check.pat asks; run where htslib's
# bgzip and tabix are installed (made with htslib 1.19)
set -e
cd "$(dirname "$0")"
python3 - <<'PY'
import random
r = random.Random(7)
with open("t.vcf", "w") as f:
    f.write("##fileformat=VCFv4.2\n##contig=<ID=chr1>\n##contig=<ID=chr2>\n#CHROM\tPOS\tID\tREF\tALT\tQUAL\tFILTER\tINFO\n")
    for chrom, n in (("chr1", 4000), ("chr2", 2000)):
        pos = 0
        for i in range(n):
            pos += r.randint(1, 400)
            ref = "".join(r.choice("ACGT") for _ in range(r.choice([1, 1, 1, 3, 12])))
            info = f"DP={r.randint(1, 99)}" + (f";END={pos + 5000}" if i % 500 == 7 else "")
            f.write(f"{chrom}\t{pos}\t{chrom}_{i}\t{ref}\tT\t50\tPASS\t{info}\n")
with open("t.bed", "w") as f:
    for chrom in ("chrA", "chrB"):
        s = 0
        for i in range(1500):
            s += r.randint(0, 300)
            f.write(f"{chrom}\t{s}\t{s + r.randint(1, 2000)}\tf{i}\n")
PY
bgzip -f -i -@1 t.vcf; tabix -f -p vcf t.vcf.gz
bgzip -f t.bed; tabix -f -p bed t.bed.gz
: > expected.txt
for q in chr1:1-1 chr1:1000-1200 chr1:50000-50300 chr1:300000-420000 chr2:1-5000 chr2:399000-999999 chr3:1-100 chr1:780000-800000; do
  echo "vcf $q $(tabix t.vcf.gz $q | wc -l) $(tabix t.vcf.gz $q | sha256sum | cut -c1-16)" >> expected.txt
done
for q in chrA:1-500 chrA:100000-101000 chrB:1-1 chrB:200000-230000; do
  echo "bed $q $(tabix t.bed.gz $q | wc -l) $(tabix t.bed.gz $q | sha256sum | cut -c1-16)" >> expected.txt
done
echo "all $(zcat t.vcf.gz | wc -l) $(zcat t.vcf.gz | sha256sum | cut -c1-16) $(zcat t.vcf.gz | wc -c)" >> expected.txt
ls -la
