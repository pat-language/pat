"""A file's name that holds a NUL, given to every function of std that
takes one: refused, whether or not a file has the name before the NUL."""

from std.array import load_npy, map_npy, save_npy
from std.bgzf import bgzf_open, tabix_open
from std.csv import csv_reader
from std.fs import (
    chmod,
    file_mode,
    file_size,
    glob,
    is_dir,
    is_file,
    is_link,
    list_dir,
    lstat,
    makedirs,
    mkdir,
    mtime,
    read_bytes,
    read_head,
    readlink,
    realpath,
    remove,
    remove_tree,
    rename,
    stat,
    write_bytes,
)
from std.table import byte_reader, index_lines, line_reader
from std.zip import zip_open

NAME = "ab\0cd"

def refused[T](r: Result[T, IoError]):
    """Print a result's IoError.

    r: the result.
    """
    match r:
        case Ok(_):
            print("no error")
        case Err(e):
            print(e.message())

def files():
    """std.fs."""
    print(exists(NAME), is_dir(NAME), is_file(NAME), is_link(NAME))
    refused(open(NAME))
    refused(open(NAME, "w"))
    refused(open(NAME, "a"))
    print(read_file(NAME))
    print(read_bytes(NAME))
    print(read_head(NAME, 3))
    print(write_file(NAME, "x"))
    print(write_bytes(NAME, [uint8(1)]))
    print(remove(NAME))
    print(mkdir(NAME))
    print(makedirs(NAME))
    print(makedirs(f"{NAME}/e"))
    print(rename(NAME, "c"))
    print(rename("main.pat", NAME))
    print(list_dir(NAME))
    print(file_size(NAME))
    print(mtime(NAME))
    print(stat(NAME))
    print(lstat(NAME))
    print(realpath(NAME))
    print(file_mode(NAME))
    print(chmod(NAME, 0o600))
    print(readlink(NAME))
    print(remove_tree(NAME))
    print(glob(NAME), glob(f"{NAME}/*"))

def formats():
    """The modules that read or write a format."""
    refused(gz_open(NAME, "r"))
    refused(gz_open(NAME, "w"))
    refused(gz_open(NAME, "bgzf"))
    refused(bgzf_open(NAME))
    refused(tabix_open(NAME))
    refused(zip_open(NAME))
    print(read_csv(NAME, ','))
    print(write_csv(NAME, [["a"]], ','))
    refused(csv_reader(NAME, ','))
    try:
        _ = line_reader(NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    try:
        _ = byte_reader(NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    try:
        _ = index_lines(NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    var a: ndarray[float, 1] = ndarray([1.0])
    print(save_npy(NAME, a))
    var b: Result[ndarray[float, 1], IoError] = load_npy(NAME)
    refused(b)
    var c: Result[ndarray[float, 1], IoError] = map_npy(NAME)
    refused(c)

def main() throws IoError:
    """Each of them, in a directory without a file `ab`, then with one.

    throws IoError: the directory cannot be read or written.
    """
    files()
    formats()
    print(exists("ab"))
    write_file("ab", "kept")?
    print("again")
    files()
    formats()
    print(read_file("ab")?)
