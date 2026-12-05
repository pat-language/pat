"""std.plot with French text (written in the current directory): the PNG
draws the letters beyond ASCII (a title in "négatif" and one in
"n?gatif" give two images), and km takes its risk table's title and
its p-value's label."""

from std.fs import read_bytes
from std.plot import Figure

def titled(title: str, path: str) throws IoError, ValueError:
    """A one-line figure with a title, saved.

    title: the title.
    path: the file (.png or .svg).
    throws IoError: the file cannot be written.
    throws ValueError: the figure.
    """
    var fig = Figure(300, 200)
    var ax = fig.add_axes()
    ax.line([1.0, 2.0, 3.0], [1.0, 4.0, 9.0])
    ax.set_title(title)
    fig.attach(ax)
    fig.savefig(path)

def main() throws IoError, ValueError:
    """Draw the figures and print what the test checks.

    throws IoError: a file cannot be written or read.
    throws ValueError: a figure.
    """
    var words = ["négatif", "probabilité", "Œuvre", "«»", "ß¿", "…€"]
    for w in words:
        # what a font of ASCII alone draws: "n?gatif"
        var q = ""
        for c in w:
            if int(c) < 128:
                q += str(c)
            else:
                q += "?"
        titled(w, "t_word.png")
        titled(q, "t_q.png")
        print(w, read_bytes("t_word.png")? != read_bytes("t_q.png")?)
    var times: list[float] = []
    var events: list[int] = []
    var groups: list[str] = []
    for i in range(186):
        times.append(float((i * 37) % 60) + 1.0)
        events.append((i * 7) % 3 % 2)
        if i % 2 == 0:
            groups.append("IOScope 4 négatif")
        else:
            groups.append("IOScope 4 positif")
    var fig = Figure(900, 650)
    var ax = fig.add_axes()
    ax.km(
        times,
        events,
        groups,
        risk_label = "Effectifs à risque",
        pval_label = "Test du log-rank :",
    )
    fig.attach(ax)
    fig.savefig("km.svg")
    fig.savefig("km.png")
