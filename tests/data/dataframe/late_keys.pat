"""Groups that come late: the 48 parts of a frame that `agg` works on at once
have 2,500 rows, and only those after the 2,048 it estimates the groups from
hold more than one key. Each group's count and sum are those a dict gives."""

from std.dataframe import Column, DataFrame, column

ROWS = 120_000

def key(i: int) -> int:
    """The key of a row.

    i: the row.
    returns: 0 for the first 2,200 rows of a part, then one of 300, -1
        among them.
    """
    return 0 if i % 2500 < 2200 else i * 7919 % 300 - 1

def main() throws ValueError:
    """Compare, the keys as int, float and str.

    throws ValueError: no.
    """
    var ints = [key(i) for i in range(ROWS)]
    var counts: dict[int, int] = {}
    var sums: dict[int, int] = {}
    for i in range(ROWS):
        counts[ints[i]] = counts.get(ints[i]).unwrap_or(0) + 1
        sums[ints[i]] = sums.get(ints[i]).unwrap_or(0) + i
    var values = Column("int", [i for i in range(ROWS)], [], [], [])
    for keys in [
        Column("int", [key(i) for i in range(ROWS)], [], [], []),
        Column("float", [], [float(k) for k in ints], [], []),
        Column("str", [], [], [str(k) for k in ints], []),
    ]:
        var df = DataFrame(["k", "v"], [keys.clone(), values.clone()], ROWS)
        var got = df.agg(["k"], [column("v").count().alias("n"), column("v").sum().alias("s")])
        var ns = got.column("n").unwrap().ints
        var ss = got.column("s").unwrap().ints
        var right = 0
        var i = 0
        # the groups are in the order of their first rows, as the dict's keys
        for k, n in counts.items():
            if ns[i] == n and ss[i] == sums[k]:
                right += 1
            i += 1
        print(keys.kind, len(ns), right)
