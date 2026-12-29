"""A file's name that holds a NUL, given to std.dataframe and std.plot."""

from std.dataframe import read_df, read_table, write_df
from std.plot import Figure

NAME = "ab\0cd"

def frames():
    """std.dataframe (t.csv: a frame to write)."""
    try:
        print(read_df(NAME).names)
    except IoError as e:
        print(e.message())
    except ValueError as e:
        print(e.message())
    try:
        print(read_table(NAME).names)
    except IoError as e:
        print(e.message())
    except ValueError as e:
        print(e.message())
    try:
        write_df(read_df("t.csv"), NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    except ValueError as e:
        print(e.message())

def figures():
    """std.plot."""
    for ext in ["svg", "png", "pdf"]:
        var fig = Figure(90, 60)
        var ax = fig.add_axes()
        ax.scatter([1.0, 2.0], [1.0, 2.0])
        fig.attach(ax)
        try:
            fig.savefig(f"{NAME}.{ext}")
            print("no error")
        except IoError as e:
            print(e.message())
        except ValueError as e:
            print(e.message())

def main() throws IoError:
    """Each of them.

    throws IoError: t.csv cannot be written.
    """
    write_file("t.csv", "a\n1\n")?
    frames()
    figures()
    print(exists("ab"))
