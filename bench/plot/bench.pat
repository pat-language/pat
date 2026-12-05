"""pat PoC for a native graphical layer: render the 1M-point line plot and
the 200k-point scatter to SVG, with min/max binning for the line.

This is what a C-kernel std.plot would do (decimate + emit SVG path data);
here it is plain pat to measure feasibility. Run:

  patc bench/plot/bench.pat -o /tmp/plotbench/bench --release && /tmp/plotbench/bench

Data comes from gen.py (already generated, untimed). Prints one JSON line.
"""

from std.dataframe import read_df

W = 1200
H = 800
ML = 40
MT = 20

def round3(x: float) -> float:
    """Round to milliseconds.

    x: the seconds.
    returns: the rounded value.
    """
    return float(int(x * 1000.0 + 0.5)) / 1000.0

def svg_header(w: int, h: int) -> str:
    """The SVG prolog.

    w: TODO
    h: TODO
    returns: TODO
    """
    return "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"" + str(w) + "\" height=\"" + str(h) + "\" viewBox=\"0 0 " + str(w) + " " + str(h) + "\">\n<rect width=\"100%\" height=\"100%\" fill=\"white\"/>\n"

def main() throws IoError, ValueError:
    """Render line + scatter SVGs, print one JSON line.

    throws IoError: cannot read the data or write the SVGs.
    throws ValueError: a verb failed.
    """
    var ops: list[str] = []

    # ---- line: 1M points, min/max binned to 2400 bins -> one path ----
    var best = -1.0
    var nbytes = 0
    for i in range(3):
        var t0 = perf_counter()
        var df = read_df("/tmp/plotbench/line1m_h.csv")
        var n = df.height
        var nb = 2400
        var ys = df.column("y").unwrap().flts
        var minv: list[float] = []
        var maxv: list[float] = []
        for b in range(nb):
            minv.append(1e30)
            maxv.append(-1e30)
        for r in range(n):
            var b = r * nb / n
            var v = ys[r]
            if v < minv[b]:
                minv[b] = v
            if v > maxv[b]:
                maxv[b] = v
        # y range
        var ylo = 1e30
        var yhi = -1e30
        for b in range(nb):
            if minv[b] < ylo:
                ylo = minv[b]
            if maxv[b] > yhi:
                yhi = maxv[b]
        var pad = (yhi - ylo) * 0.05
        ylo -= pad
        yhi += pad
        var pw = W - 2 * ML
        var ph = H - MT - ML
        var s = svg_header(W, H)
        s += "<path fill=\"none\" stroke=\"#1f77b4\" stroke-width=\"1\" d=\""
        for b in range(nb):
            var px = ML + (b * pw) / nb
            var py1 = MT + ph - ((maxv[b] - ylo) * ph) / (yhi - ylo)
            var py2 = MT + ph - ((minv[b] - ylo) * ph) / (yhi - ylo)
            s += "M" + str(px) + "," + str(py1) + "L" + str(px) + "," + str(py2)
        s += "\"/>\n</svg>\n"
        with var f = open("/tmp/plotbench/out_pat_line.svg", "w"):
            f.write(s)?
        var dt = perf_counter() - t0
        if best < 0.0 or dt < best:
            best = dt
        nbytes = s.len()
    ops.append("\"line_svg\": {\"s\": " + str(round3(best)) + ", \"bytes\": " + str(nbytes) + "}")

    # ---- scatter: 200k points -> one path of move-to dots (small) ----
    best = -1.0
    nbytes = 0
    for i in range(3):
        var t0 = perf_counter()
        var df = read_df("/tmp/plotbench/scatter_h.csv")
        var xs = df.column("x").unwrap().flts
        var ysv = df.column("y").unwrap().flts
        var cs = df.column("c").unwrap().ints
        var n = df.height
        # stream the elements to the buffered file (string += is a copy)
        var nbytes2 = 0
        with var f = open("/tmp/plotbench/out_pat_scatter.svg", "w"):
            var h = svg_header(W, H) + "<g fill=\"#1f77b4\">"
            f.write(h)?
            nbytes2 += h.len()
            for r in range(n):
                if cs[r] == 0:
                    var px = ML + (xs[r] * (W - 2 * ML)) / 10.0
                    var py = H - ML - (ysv[r] * (H - MT - ML)) / 12.0
                    var e = "<circle cx=\"" + str(px) + "\" cy=\"" + str(py) + "\" r=\"1.5\"/>"
                    f.write(e)?
                    nbytes2 += e.len()
            var t = "</g>\n</svg>\n"
            f.write(t)?
            nbytes2 += t.len()
        var dt = perf_counter() - t0
        if best < 0.0 or dt < best:
            best = dt
        nbytes = nbytes2
    ops.append(
        "\"scatter_svg\": {\"s\": " + str(round3(best)) + ", \"bytes\": " + str(nbytes) + "}",
    )

    var j = "{"
    for i in range(ops.len()):
        if i > 0:
            j += ", "
        j += ops[i]
    j += "}"
    print("{\"lib\": \"pat\", \"ops\": " + j + "}")
