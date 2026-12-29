"""What std.fs answers, in an empty directory, on the host and on a system of a
platform module (tests/freestanding_target.rs)."""

from std.fs import (
    file_size,
    is_dir,
    is_file,
    list_dir,
    makedirs,
    mkdir,
    mtime,
    read_bytes,
    read_head,
    remove,
    rename,
    stat,
    write_bytes,
)

def main() throws IoError:
    """Run.

    throws IoError: a file that does not open.
    """
    print(
        write_file("a", "one\ntwo\nthree"),
        read_file("a"),
        read_bytes("a").unwrap()[0:3],
        read_head("a", 5),
    )
    print(
        exists("a"),
        exists("b"),
        is_file("a"),
        is_dir("a"),
        file_size("a"),
        stat("a").unwrap()[1],
    )
    print(
        read_file("b"),
        write_file("no/x", "x"),
        read_bytes("b"),
        read_head("b", 3),
        file_size("b"),
        mtime("b"),
        stat("b"),
        stat("d"),
        stat("a").unwrap()[0],
    )
    print(
        open("b"),
        open("no/x", "w"),
        open("no/x", "a"),
        list_dir("b"),
        list_dir("a"),
        remove("b"),
        rename("b", "c"),
    )
    print(
        mkdir("d"),
        mkdir("d"),
        mkdir("no/x"),
        makedirs("d/e//f/"),
        makedirs("d/e/f"),
        makedirs("a"),
        makedirs("a/b"),
    )
    print(
        is_dir("d/e/f"),
        is_file("d"),
        is_dir("d"),
        read_file("d"),
        write_file("d", "x"),
        open("d").is_ok(),
        open("d", "w"),
        mkdir(""),
        read_file(""),
    )
    print(
        write_bytes("d/raw", [uint8(0), uint8(255), uint8(10)]),
        read_bytes("d/raw"),
        read_file("d/raw"),
    )
    for i in range(300):
        write_file(f"d/e/f/file number {i} with a long name", str(i)).unwrap()
    var names = list_dir("d/e/f").unwrap()
    print(len(names), sorted(names)[0:3], sorted(list_dir("d").unwrap()), list_dir("d/e/f/none"))
    print(
        rename("a", "d/a"),
        exists("a"),
        read_file("d/a"),
        rename("d/a", "d/raw"),
        read_file("d/raw"),
    )
    with var f = open("w", "w"):
        for i in range(3000):
            f.write(f"line {i}\n").unwrap()
        f.write("é" * 5000).unwrap()
        f.write("").unwrap()
        print(read_file("w").unwrap() != "")
    with var f = open("w", "a"):
        f.write("\nend").unwrap()
        print(f.write("x"))
    print(file_size("w"))
    var n = 0
    with var f = open("w"):
        print(f.read_line(), f.next())
        for line in f:
            n += len(line)
        print(n, f.read_line(), f.write("x"), f.read())
        print(f.close(), f.close())
    var text = read_file("w").unwrap()
    print(len(text), text[len(text) - 6:len(text)], len(read_head("w", 5000).unwrap()))
    print(open("w").unwrap().lines().unwrap()[2998:3000])
    print(remove("w"), remove("w"), exists("d/e"), mtime("d/raw").unwrap() > 1.0e9)
    print(read_file("/dev/stdin"), exists("/dev/null"), is_file("/dev/null"))
