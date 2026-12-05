"""std.stats through std.dataframe: a small microbiome table (samples x
genera plus a cohort column) analysed with the frame methods; every
result is a frame. Values print rounded to 6 decimals."""

from std.dataframe import DataFrame, Column
from std.stats import pcoa, permanova

def r6(x: float) -> str:
    """A float rounded to 6 decimals (NaN as NaN).

    x: the value.
    returns: the text.
    """
    if isnan(x):
        return "NaN"
    var v = floor(__absf(x) * 1000000.0 + 0.5) / 1000000.0
    var ip = int(floor(v))
    var fp = int(floor((v - float(ip)) * 1000000.0 + 0.5))
    if fp >= 1000000:
        ip = ip + 1
        fp = fp - 1000000
    var fs = str(fp)
    while fs.len() < 6:
        fs = "0" + fs
    var s = str(ip) + "." + fs
    if x < 0.0 and (ip > 0 or fp > 0):
        return "-" + s
    return s

def __absf(x: float) -> float:
    """|x|.

    x: the value.
    returns: its absolute value.
    """
    if x < 0.0:
        return -x
    return x

def show(df: DataFrame) throws ValueError:
    """Print a frame: its float columns rounded, the others as they are.

    df: the frame.
    throws ValueError: a column unreadable.
    """
    print(" ".join(df.names))
    for r in range(df.height):
        var cells: list[str] = []
        for n in df.names:
            match df.column(n):
                case Some(c):
                    if c.kind == "float":
                        cells.append(r6(c.flts[r]))
                    else:
                        cells.append(c.cell(r))
                case None:
                    cells.append("?")
        print(" ".join(cells))

def main() throws ValueError:
    """Run the analyses.

    throws ValueError: a bad column.
    """
    var cohort = ["healthy", "healthy", "healthy", "healthy", "IBD", "IBD", "IBD", "IBD"]
    var smoker = ["no", "yes", "no", "no", "yes", "yes", "no", "yes"]
    var bact = [40.0, 35.0, 50.0, 42.0, 12.0, 20.0, 15.0, 9.0]
    var prev = [10.0, 22.0, 5.0, 14.0, 30.0, 25.0, 28.0, 40.0]
    var faec = [25.0, 20.0, 30.0, 28.0, 5.0, 3.0, 8.0, 2.0]
    var esch = [1.0, 0.0, 2.0, 1.0, 20.0, 15.0, 18.0, 25.0]
    var age = [34, 45, 29, 51, 38, 47, 33, 60]
    var df = DataFrame(
        ["cohort", "smoker", "age", "Bacteroides", "Prevotella", "Faecalibacterium", "Escherichia"],
        [
            Column("str", [], [], cohort.clone(), []),
            Column("str", [], [], smoker, []),
            Column("int", age, [], [], []),
            Column("float", [], bact, [], []),
            Column("float", [], prev, [], []),
            Column("float", [], faec, [], []),
            Column("float", [], esch, [], []),
        ],
        8,
    )
    var taxa = ["Bacteroides", "Prevotella", "Faecalibacterium", "Escherichia"]
    print("== describe")
    show(df.describe(["age", "Faecalibacterium"], by = "cohort"))
    print("== compare")
    show(df.compare("Faecalibacterium", "cohort"))
    print("== differential abundance")
    show(df.test_features(taxa, "cohort"))
    print("== fisher")
    show(df.fisher("cohort", "smoker"))
    print("== chisq")
    show(df.chisq("cohort", "smoker"))
    print("== correlations")
    show(df.cor(["age", "Bacteroides", "Escherichia"], method = "spearman"))
    print("== clr")
    var c = df.transform(taxa, how = "clr")
    show(c.describe(taxa))
    print("== alpha")
    var a = df.alpha(taxa, index = "shannon")
    show(a.describe(["shannon"], by = "cohort"))
    print("== beta")
    var d = df.dist(taxa, metric = "bray_curtis")
    var pc = pcoa(d)
    print("PCo1", r6(pc.var_pct[0]), "PCo2", r6(pc.var_pct[1]))
    var pm = permanova(d, cohort, permutations = 999)
    print("PERMANOVA F", r6(pm.statistic), "R2", r6(pm.estimate), "p", r6(pm.p))
