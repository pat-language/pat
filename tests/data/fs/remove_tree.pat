"""std.fs's remove_tree on the tree the test made in the current
directory: `t` (files, a subdirectory, a link to `keep`), `toplink` (a
link to `keep`), `ro` (a subdirectory without write permission)."""

def show(r: Result[none, IoError]):
    """Print a result.

    r: the result.
    """
    match r:
        case Ok(_):
            print("ok")
        case Err(e):
            print(e)

def main():
    """Remove, and say what is left."""
    show(remove_tree("t"))
    print(exists("t"), exists("keep/inner/k.txt"))
    show(remove_tree("toplink"))
    print(is_link("toplink"), exists("keep/inner/k.txt"))
    show(remove_tree("missing"))
    show(remove_tree("keep/inner/k.txt"))
    show(remove_tree("ro"))
    print(exists("ro/sub/f"))
    chmod("ro/sub", 0o755).unwrap()
    show(remove_tree("ro/"))
    print(exists("ro"))
    show(remove_tree("keep"))
    print(list_dir(".").unwrap())
