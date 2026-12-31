"""A figure written to each file named, or why it was not."""

from std.plot import Figure

def draw(path: str) -> str:
    """One figure.

    path: its file.
    returns: what it says.
    """
    var fig = Figure(400, 300)
    var ax = fig.add_axes()
    ax.scatter([1.0, 2.0, 3.0], [2.0, 4.0, 1.0], label = "points")
    ax.line([1.0, 2.0, 3.0], [1.0, 4.0, 9.0], label = "line")
    ax.set_title("Une courbe, trois points")
    ax.show_legend()
    fig.attach(ax)
    try:
        fig.savefig(path)
    except IoError as e:
        return e.message()
    except ValueError as e:
        return e.message()
    return "written"

def main():
    """Draw each file named."""
    for path in argv():
        print(draw(path))
