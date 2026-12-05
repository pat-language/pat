"""sequences.pat — CSV/TSV, regular expressions and gzip.

A sample sheet (TSV) is parsed, each sequence is scanned for the EcoRI
site with a regular expression, and the results go to a TSV file and to
a BGZF-compressed copy (the block-gzip of htslib), both read back.
"""

from std.csv import csv_split, csv_join, read_csv, write_csv
from std.re import Regex, regex
from std.gzip import gz_open
from std.fs import remove

def main() throws IoError, ValueError:
    """Run.

    throws IoError: a file could not be written or read.
    throws ValueError: a pattern does not compile.
    """
    sheet = "sample\tsequence\tnote\nS1\tACGTTGCAGAATTCGG\tcontrol\nS2\tTTGAATTCAAGAATTC\t\"two, sites\"\nS3\tCCCGGGTTTAAA\t\n"
    var rows: list[list[str]] = []
    for line in sheet.split("\n"):
        if len(line) > 0:
            rows.append(csv_split(line, '\t'))
    print(len(rows), rows[0], rows[2])
    site: Regex = regex("GAATTC")?
    runs = regex("[AT]{3,}")?
    name = regex("^S([0-9]+)$")?
    var out: list[list[str]] = [["sample", "number", "sites", "marked", "at_runs"]]
    for row in rows[1:]:
        seq = row[1]
        var number = ""
        match name.groups(row[0]):
            case Some(g):
                number = g[1]
            case None:
                number = "?"
        found = site.find_all(seq)
        marked = site.replace(seq, "[\\0]")
        print(row[0], len(found), marked, site.split(seq), runs.find(seq), site.matches(seq))
        out.append([row[0], number, f"{len(found)}", marked, csv_join(runs.find_all(seq), ',')])
    write_csv("sequences_example.tsv", out, '\t')?
    back = read_csv("sequences_example.tsv", '\t')?
    print(len(back), back[1], back[3])
    var z = gz_open("sequences_example.tsv.gz", "bgzf")?
    for row in out:
        z.write(csv_join(row, '\t') + "\n")?
    z.close()
    var r = gz_open("sequences_example.tsv.gz", "r")?
    header = r.read_line()?
    rest = r.lines()?
    print(header, len(rest), rest[len(rest) - 1])
    remove("sequences_example.tsv")?
    remove("sequences_example.tsv.gz")?
