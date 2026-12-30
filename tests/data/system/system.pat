"""What the interpreter takes from the system, the same on every one."""

from std.bgzf import bgzf_open
from std.crypto import encode_utf8, random_bytes, sha256_hex
from std.fs import glob, list_dir, lstat, makedirs, mtime, open, read_bytes, read_file, read_head
from std.fs import (
    readlink,
    realpath,
    remove,
    remove_tree,
    rename,
    write_bytes,
    write_file,
    exists,
    is_dir,
    is_file,
    file_size,
    getcwd,
)
from std.gzip import gunzip, gz_open, gzip
from std.process import env_var, exe_path, getpid, set_env, unset_env
from std.re import regex
from std.time import local_utc_offset

def files() throws IoError:
    """Files, directories, their errors.

    throws IoError: a file could not be closed.
    """
    print(makedirs("d é/a b"), is_dir("d é/a b"), exists("d é/none"))
    print(write_file("d é/x.txt", "un\r\ndeux\nété\n"), file_size("d é/x.txt"))
    print(read_bytes("d é/x.txt").unwrap()[:6], read_head("d é/x.txt", 3))
    for line in open("d é/x.txt").unwrap():
        print("line", line)
    with var f = open("d é/x.txt", "a"):
        print(f.write("trois"))
    print(read_file("d é/x.txt").unwrap().split("\n"))
    print(rename("d é/x.txt", "d é/a b/y.txt"), is_file("d é/a b/y.txt"))
    print(list_dir("d é"), glob("d é/*/*.txt"), glob("**/y.*", true))
    var name = realpath("d é/a b/../a b/y.txt").unwrap()
    print(name.contains("?"), name.ends_with("y.txt"), name.starts_with(getcwd()))
    print(lstat("d é/a b/y.txt").is_ok(), mtime("d é/a b/y.txt").unwrap() > 1.0e9)
    print(
        read_file("d é/none").is_err(),
        open("d é").is_err(),
        remove("d é").is_err(),
        readlink("d é").is_err(),
    )
    print(
        remove_tree("d é/a b/y.txt").is_err(),
        remove_tree("none").is_err(),
        remove_tree("d é"),
        exists("d é"),
    )

def compressed() throws IoError:
    """std.gzip, in memory and in files.

    throws IoError: a file could not be read or written.
    """
    var data = encode_utf8("ligne é\n") * 30000
    var z = gzip(data)
    print(
        len(z) < 5000,
        z[:4],
        z[9],
        gunzip(z)? == data,
        gunzip(z[:100]),
        gunzip([uint8(1), uint8(2)]),
    )
    # an open file can be removed
    var held = open("held.txt", "w")?
    print(remove("held.txt"), exists("held.txt"), held.close())
    with var g = gz_open("é.gz", "w"):
        g.write("a\nb\r\né\n")?
    print(gunzip(read_bytes("é.gz")?).unwrap())
    for line in gz_open("é.gz", "r")?:
        print(line)
    print(gz_open("none.gz", "r").is_err(), bgzf_open("none.gz").is_err(), remove("é.gz"))

def patterns() throws ValueError:
    """std.re over text that is not ASCII.

    throws ValueError: a pattern was refused.
    """
    var r = regex("([[:alpha:]]+)-([0-9]{2,})")?
    print(r.find("x: été-2026, a-1"), r.groups("ÉTÉ-42"), r.matches("-12"))
    print(
        regex("[éîü]")?.find_all("aéîz€ü😀"),
        regex(".")?.find_all("é😀a"),
        regex("^$")?.matches(""),
    )
    print(regex("[[:space:]]+")?.split("a b\t\nc"))
    print(regex("[[:punct:]]")?.replace("a,b;c", "_"), regex("\\\\")?.find("a\\b"))
    for bad in ["(", "[a", "a{2,1}", "[[:nope:]]"]:
        print(regex(bad).is_err())

def environment():
    """The environment, the process, the clock."""
    set_env("PAT_é", "a b é")
    print(env_var("PAT_é"), env_var("PAT_NONE"), env_var(""))
    unset_env("PAT_é")
    print(env_var("PAT_é"), getpid() > 0, exe_path().unwrap().len() > 3)
    print(
        len(random_bytes(20)),
        random_bytes(16) == random_bytes(16),
        sha256_hex(encode_utf8("abc"))[:8],
    )
    print(local_utc_offset(0) % 900 == 0, abs(local_utc_offset(1782000000)) <= 50400)

def main() throws IoError, ValueError:
    """Each part.

    throws IoError: a file's.
    throws ValueError: a pattern's.
    """
    files()
    compressed()
    patterns()
    environment()
