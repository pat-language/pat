# k-mer counting: every 21-mer of every read, 2-bit encoded (a k-mer
# with an N is skipped), counted in a hash map (the stdlib's Dict).
#
# Prints the number of k-mers counted, the number of distinct ones, and
# the five most frequent (count descending, then code ascending).
#
# usage: mojo build kmer.mojo && ./kmer <reads.fastq>

from std.sys import argv
from std.collections import Dict

comptime K = 21


def main() raises:
    var path = String(argv()[1])
    var mask: Int = (1 << (2 * K)) - 1
    var text: String
    with open(path, "r") as f:
        text = f.read()
    var counts = Dict[Int, Int]()
    var total = 0
    var line_no = 0
    for line in text.splitlines():
        line_no += 1
        if line_no % 4 != 2:
            continue
        var code = 0
        var valid = 0
        for c in line.as_bytes():
            var b: Int
            if c == UInt8(ord("A")):
                b = 0
            elif c == UInt8(ord("C")):
                b = 1
            elif c == UInt8(ord("G")):
                b = 2
            elif c == UInt8(ord("T")):
                b = 3
            else:
                valid = 0
                code = 0
                continue
            code = ((code << 2) | b) & mask
            valid += 1
            if valid >= K:
                counts[code] = counts.get(code, 0) + 1
                total += 1
    # the five most frequent: a running top five (count desc, code asc)
    var top_n = List[Int]()
    var top_code = List[Int]()
    for item in counts.items():
        top_n.append(item.value)
        top_code.append(item.key)
        var i = len(top_n) - 1
        while i > 0 and (top_n[i] > top_n[i - 1] or (top_n[i] == top_n[i - 1] and top_code[i] < top_code[i - 1])):
            top_n.swap_elements(i, i - 1)
            top_code.swap_elements(i, i - 1)
            i -= 1
        if len(top_n) > 5:
            _ = top_n.pop()
            _ = top_code.pop()
    print(total, len(counts))
    for i in range(len(top_n)):
        print(top_code[i], top_n[i])
