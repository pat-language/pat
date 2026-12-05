"""Embedding Python: run statements and evaluate expressions from pat."""

from std.python import py_run, py_eval

def main() throws ValueError:
    """Python state persists across calls; errors come back as ValueError.

    throws ValueError: never: every Python error is caught and printed.
    """
    py_run("x = 6 * 7")?
    print(py_eval("x + 1")?)
    print(py_eval("[i * i for i in range(4)]")?)
    print(py_eval("', '.join(sorted({'pear', 'apple'}))")?)
    py_run("def twice(n):\n    return 2 * n\n")?
    print(py_eval("twice(x)")?)
    try:
        py_eval("1 / 0")?
    except ValueError as e:
        print("python raised:", e.message())
    try:
        py_run("import nosuchmodule")?
    except ValueError as e:
        print("python raised:", e.message())
