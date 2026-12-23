"""std.plot's facets, annotations, ticks and PDF (written in the current
directory): the files are compared between the modes, and the errors are
printed."""

from std.plot import Figure

def save(fig: var Figure, name: str) throws IoError, ValueError:
    """Save a figure in the three formats.

    fig: the figure.
    name: the files' name.
    throws IoError: a file cannot be written.
    throws ValueError: the figure.
    """
    fig.savefig(name + ".svg")
    fig.savefig(name + ".png")
    fig.savefig(name + ".pdf")

def annotated() throws IoError, ValueError:
    """Annotations on log axes, inside and outside the limits, and set
    ticks.

    throws IoError: a file cannot be written.
    throws ValueError: the figure.
    """
    var fig = Figure(500, 350)
    fig.scale = 1.0
    var ax = fig.add_axes()
    ax.axvspan(0.0, 0.1)
    ax.axhspan(10.0, inf, color = 0x3366CC)
    ax.line([0.01, 0.1, 1.0, 10.0], [1.0, 10.0, 100.0, 1000.0])
    ax.set_scale("log", "log")
    ax.set_xlim(0.05, 5.0)
    ax.text(1.0, 100.0, "inside", ha = "left", va = "top")
    ax.text(10.0, 100.0, "outside")
    ax.text(-1.0, 100.0, "negative")
    ax.annotate("the target", (0.5, 50.0), (0.2, 500.0), bold = true)
    ax.annotate("lost target", (8.0, 50.0), (0.2, 500.0))
    ax.segment(0.001, 1.0, 1000.0, 1000.0, dashed = true)
    ax.arrow(0.1, 1.0, 1.0, 10.0, width = 2.0)
    ax.set_xticks([-1.0, 0.1, 0.25, 1.0, 100.0])
    ax.set_yticks([1.0, 1000.0], ["low", "high"])
    fig.attach(ax)
    save(fig, "annotated")

def faceted(scales: str) throws IoError, ValueError:
    """Bars split by site, a group and a category missing from panels.

    scales: the panels' ranges.
    throws IoError: a file cannot be written.
    throws ValueError: the figure.
    """
    var site = ["Lyon", "Lyon", "Paris", "Paris", "Nice"]
    var kind = ["x", "y", "x", "z", "y"]
    var arm = ["b", "a", "b", "c", "a"]
    var count = [3.0, 5.0, 8.0, 6.0, 40.0]
    var fig = Figure(700, 300)
    fig.scale = 1.0
    var panels = fig.facet(site, scales = scales)
    for var ax in move panels:
        ax.bar(
            [kind[i] for i in ax.rows],
            [count[i] for i in ax.rows],
            groups = [arm[i] for i in ax.rows],
            label = "arm",
        )
        ax.set_ylabel("count")
        print(ax.strip, ax.rows)
        fig.attach(ax)
    fig.axes[1].set_title("By site")
    fig.axes[0].set_xtick_angle(60.0)
    save(fig, "facet_" + scales)
    # a figure renders the same twice, its panels left as they were
    print(fig.svg() == fig.svg(), fig.axes[0].title == "", fig.axes[0].ylabel)

def marked() throws IoError, ValueError:
    """Every marker, and shapes by group in panels that lack one.

    throws IoError: a file cannot be written.
    throws ValueError: the figure.
    """
    var xs: list[float] = []
    var each: list[str] = []
    for i in range(12):
        xs.append(float(i))
        each.append("g" + str(10 + i))
    var fig = Figure(500, 700)
    fig.scale = 1.0
    var ax = fig.add_axes()
    ax.scatter(xs, xs, shape_by = each, size = 6.0, alpha = 0.5, label = "alone")
    ax.scatter([5.0], [2.0], marker = "open_diamond", label = "one")
    fig.attach(ax)
    save(fig, "markers")
    var group = ["u", "v", "w", "w"]
    var other = ["p", "q", "p", "q"]
    var both = Figure(700, 300)
    both.scale = 1.0
    var panels = both.facet(["left", "left", "right", "right"])
    for var p in move panels:
        gs = [group[i] for i in p.rows]
        os = [other[i] for i in p.rows]
        p.scatter([1.0, 2.0], [1.0, 2.0], color_by = gs, shape_by = gs, label = "group")
        p.scatter(
            [1.0, 2.0],
            [2.0, 1.0],
            color_by = gs,
            shape_by = os,
            label = "group",
            shape_label = "other",
        )
        both.attach(p)
    save(both, "markers_facet")

def hostile() throws IoError, ValueError:
    """Texts and values that must still give valid files.

    throws IoError: a file cannot be written.
    throws ValueError: the figure.
    """
    var bad = "(a) \\ \\( ) <&> 日本 😀 \x01 end"
    var fig = Figure(500, 350)
    fig.scale = 1.0
    var grid = fig.subplots(1, 2)
    grid[0][0].line([1.0, 2.0, nan, 4.0, inf, 6.0], [1.0, 2.0, 3.0, nan, 5.0, 1.0], label = bad)
    grid[0][0].scatter([1.0, inf, nan, 3.0], [1.0, 2.0, 3.0, -inf])
    grid[0][0].text(2.0, 1.5, bad, angle = 90.0)
    grid[0][0].text(nan, inf, "nowhere")
    grid[0][0].segment(nan, 1.0, 2.0, 2.0)
    grid[0][0].axvspan(nan, 2.0)
    grid[0][0].set_title(bad)
    grid[0][0].set_xticks([1.0, nan, inf, 4.0], ["one", "n", "i", bad])
    grid[0][1].heat([[1.0, nan], [inf, 4.0]])
    for row in move grid:
        for a in move row:
            fig.attach(a)
    save(fig, "hostile")

def refused(what: str):
    """Print the error of a wrong setting.

    what: the setting.
    """
    var fig = Figure(300, 200)
    var ax = fig.add_axes()
    ax.line([1.0, 2.0], [1.0, 2.0])
    match what:
        case "x labels":
            ax.set_xticks([1.0, 2.0], ["one"])
        case "y labels":
            ax.set_yticks([], ["one"])
        case "angle":
            ax.set_xtick_angle(120.0)
        case "ha":
            ax.text(1.0, 1.0, "t", ha = "middle")
        case "marker":
            ax.scatter([1.0], [1.0], marker = "o")
        case "shapes":
            ax.scatter([1.0, 2.0], [1.0, 2.0], shape_by = ["a"])
        case "va":
            ax.annotate("t", (1.0, 1.0), (2.0, 2.0), va = "center")
        case _:
            var panels = fig.facet(["a", "b"], scales = "loose")
            for a in move panels:
                if a.strip == "a":
                    fig.attach(a)
    fig.attach(ax)
    try:
        print(what, fig.svg().len())
    except ValueError as e:
        print(e)

def main() throws IoError, ValueError:
    """Draw the figures.

    throws IoError: a file cannot be written.
    throws ValueError: a figure.
    """
    annotated()
    faceted("fixed")
    faceted("free")
    marked()
    hostile()
    for what in ["x labels", "y labels", "angle", "ha", "va", "marker", "shapes", "scales"]:
        refused(what)
