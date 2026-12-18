"""Stdlib conformance: collections, str, char, Option, Result, io, fs."""

def collections():
    """Every spec'd method once."""
    # list
    var xs = list((3, 1, 2))
    xs.append(4)
    print(xs, len(xs), xs.len())
    print(xs.get(1), xs.get(9))
    print(xs.pop(), xs)
    print(xs.contains(3), xs.contains(7))
    var names: list[str] = ["a", "b"]
    names.reserve(100)
    names.append("c")
    var squares = [i * i for i in range(len(names))]
    var empty = [i for i in range(len(names), 1)]
    print(names, squares, empty)
    names.clear()
    names.append("d")
    print(names, len(names))
    print(xs.map(lambda x: x * 10))
    print(xs.filter(lambda x: x > 1))
    print(xs.fold(0, lambda acc, x: acc + x))
    print(xs[0], xs[0:2])
    xs[0] = 30
    print(xs, xs.clone())
    var ys = [x * 2 for x in xs]
    print(ys)
    # dict
    var d = {"a": 1, "b": 2}
    d.set("c", 3)
    d["d"] = 4
    print(d.get("a"), d.get("z"), d.contains("b"), d.contains("q"))
    print(d.keys(), d.values(), d.items(), d.len(), len(d), d["c"])
    var e: dict[str, int] = dict()
    print(e, e.len())
    # set
    var s = {1, 2}
    s.add(3)
    s.add(2)
    print(s.contains(2), s.contains(5), s.len(), len(s))
    var t: set[int] = set()
    print(t.len())
    # str
    var w = "  Hello, World  "
    print(len(w), w.len(), w.trim(), w.trim().split(", "))
    print(w.contains("World"), w.trim().starts_with("Hel"), w.trim().ends_with("ld"))
    print(w.slice(2, 7), w[2:7], "ab" + "cd", "ab" == "ab")
    # char
    var c = 'a'
    print(c, c + 'b', c == 'a', c < 'b', char("z"), char(66), str(c), "xyz"[1])
    # Option
    var o = Some(5)
    var n: Option[int] = None
    print(o.is_some(), o.is_none(), o.unwrap(), o.expect("five"), o.unwrap_or(0))
    print(o.map(lambda x: x + 1), o.and_then(lambda x: Some(x * 2)), o.or_else(lambda: 9))
    # Result
    var r: Result[int, str] = Ok(3)
    var b: Result[int, str] = Err("bad")
    print(r.is_ok(), r.is_err(), r.unwrap(), r.expect("three"))
    print(r.map(lambda x: x + 1), r.map_err(lambda m: m + "!"), r.and_then(lambda x: Ok(x * 2)))
    print(b.is_ok(), b.map_err(lambda m: m + "!"))
    # type
    print(type(42) == int, type("s") == str, type(xs) == list, type(o) == Option)
    # tuples + unpacking
    var p = (1, "a")
    print(p, p[0], p[1], len(p), p == (1, "a"), p == (2, "a"))
    for k, v in d.items():
        print(k, v)
    print(type(d) == dict, type(1.5) == float, type('c') == char, type(true) == bool)

def io_fs() throws IoError:
    """stdin, stderr, files.

    throws IoError: stdin cannot be read or the temporary file cannot be written or removed.
    """
    print("start")
    eprint("to stderr", 1, 2)
    print("after eprint")
    var name = read_line()?
    print("hello", name)
    var rest = read_line()?
    print("rest:", rest, len(rest))
    var path = "conf2_tmp.txt"
    print(exists(path))
    write_file(path, "l1\nl2\nl3\n")?
    print(exists(path))
    with var f = open(path, "r"):
        print(f.read_line()?)
        print(f.lines()?)
    with var g = open(path, "r"):
        print(g.read()?)
    with var h = open(path, "a"):
        h.write("l4\n")?
    print(read_file(path)?)
    print(read_bytes(path)?.len(), read_bytes(path)?[0])
    remove(path)?
    print(exists(path))
    try:
        remove(path)?
    except IoError as e:
        # the reason without its number: WASI numbers errors its own way
        print(e.message().split(" (os error")[0])
    eprint("done")

def main() throws IoError:
    """Every spec'd method once.

    throws IoError: see io_fs.
    """
    collections()
    io_fs()
