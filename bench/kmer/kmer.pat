"""k-mer counting: every 21-mer of every read, 2-bit encoded (a k-mer
with an N is skipped), counted in a hash map.

Prints the number of k-mers counted, the number of distinct ones, and
the five most frequent (count descending, then code ascending).

usage: pat run kmer.pat <reads.fastq>
"""

from std.args import argv


def main() throws IoError:
    """Count the k-mers of the file named by the first argument.

    throws IoError: the file cannot be read.
    """
    k = 21
    mask = (1 << (2 * k)) - 1
    var f = open(argv()[0], "r")?
    var counts: dict[int, int] = {}
    var total = 0
    var line_no = 0
    for line in f:
        line_no += 1
        if line_no % 4 != 2:
            continue
        var code = 0
        var valid = 0
        for c in line:
            b = match c:
                case 'A': 0
                case 'C': 1
                case 'G': 2
                case 'T': 3
                case _: -1
            if b < 0:
                valid = 0
                code = 0
                continue
            code = ((code << 2) | b) & mask
            valid += 1
            if valid >= k:
                counts[code] = counts.get(code).unwrap_or(0) + 1
                total += 1
    # the five most frequent: a running top five (count desc, code asc)
    var top_n: list[int] = []
    var top_code: list[int] = []
    for kv in counts.items():
        top_n.append(kv[1])
        top_code.append(kv[0])
        var i = len(top_n) - 1
        while i > 0 and (top_n[i] > top_n[i - 1] or (top_n[i] == top_n[i - 1] and top_code[i] < top_code[i - 1])):
            top_n.swap(i, i - 1)
            top_code.swap(i, i - 1)
            i -= 1
        if len(top_n) > 5:
            top_n.pop()
            top_code.pop()
    print(total, len(counts))
    for i in range(len(top_n)):
        print(top_code[i], top_n[i])
