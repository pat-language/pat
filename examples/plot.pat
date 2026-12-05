"""std.plot: a small figure with a scatter, a line and a histogram.

The gallery in docs/design/plot.md (log-log scatter, MA/volcano, KM
with a risk table, radar, heatmap) is std.plot's phase 1; this example
writes `plot_example.svg` and `plot_example.png` and prints the layers'
counts — identical in every mode, and the two files byte-identical too.
"""

from std.plot import Figure

def main() throws IoError, ValueError:
    """One figure, three layers, svg and png.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var n = 300
    var xs: list[float] = []
    var ys: list[float] = []
    var i = 0
    while i < n:
        xs.append(float(i))
        ys.append(float((i * i) % 97) / 3.0)
        i = i + 1
    var fig = Figure(900, 600)
    var grid = fig.subplots(1, 2)
    grid[0][0].scatter(xs, ys, label = "points")
    grid[0][0].line(xs, ys, color = 0xFF7F0E, label = "same")
    grid[0][0].set_title("scatter + line")
    grid[0][0].set_xlabel("i")
    grid[0][0].show_legend()
    grid[0][1].hist(ys, bins = 15, label = "ys")
    grid[0][1].set_title("histogram")
    grid[0][1].show_legend()
    for row in move grid:
        for a in move row:
            fig.attach(a)
    fig.savefig("plot_example.svg")
    fig.savefig("plot_example.png")
    print("axes:", fig.axes.len(), "layers:", fig.axes[0].layers.len(), fig.axes[1].layers.len())
