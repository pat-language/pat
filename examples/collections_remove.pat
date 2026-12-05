"""collections_remove.pat — taking pairs out of dicts and elements out of
sets, clearing them, and reversing strings.

`remove` takes a pair out and returns its value (None when the key is
absent); the other pairs keep their insertion order, and a key put back
goes last. A removed value is the caller's: a class value with a `drop`
says when it goes, once. Thousands of removals in a pattern leave every
other key reachable. `clear` empties a container that stays usable.
"""

class Res:
    """A resource that says when it is dropped.

    name: what it is called.
    """
    name: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.name}")

def show(d: dict[str, int]):
    """Print a dict four ways: a loop, keys, values, items.

    d: the dict.
    """
    var line = ""
    for k in d:
        line = line + f"{k}={d[k]} "
    print(line, d.keys(), d.values(), d.items(), len(d))

def int_dicts():
    """Remove from a dict[int, int]: present, absent, first, middle,
    last; a removed key put back goes last."""
    var d: dict[int, int] = {1: 10, 2: 20, 3: 30, 4: 40, 5: 50}
    print(d.remove(3), d.remove(3), d.remove(9))
    print(d, d.keys())
    print(d.remove(1), d.remove(5))
    print(d, d.items(), len(d))
    d[1] = 11
    d[3] = 33
    print(d, 1 in d, 5 in d, d.get(4), d[3])

def str_dicts():
    """Remove from a dict[str, int] and a dict[int, str]."""
    var d: dict[str, int] = {"a": 1, "b": 2, "c": 3, "d": 4}
    show(d)
    print(d.remove("a"))
    show(d)
    print(d.remove("c"))
    show(d)
    print(d.remove("d"), d.remove("zz"))
    show(d)
    d["a"] = 5
    show(d)
    var names: dict[int, str] = {1: "one", 2: "two", 3: "three"}
    match names.remove(2):
        case Some(s):
            print("removed", s)
        case None:
            print("absent")
    print(names)
    print(names.remove(2).is_none(), names.values())

def class_dicts():
    """Remove from a dict of class values: each removed value dropped
    once, where its holder lets it go; the rest at the scope's end."""
    var d: dict[str, Res] = {}
    d["x"] = Res("x")
    d["y"] = Res("y")
    d["z"] = Res("z")
    d["w"] = Res("w")
    print("removing y")
    match d.remove("y"):
        case Some(r):
            print("got", r.name)
        case None:
            print("none")
    print("removing x, dropped at once")
    d.remove("x")
    print("removing q", d.remove("q").is_none())
    var kept = d.remove("w")
    print("kept w", kept.is_some(), d.keys())
    d["x"] = Res("x2")
    print(d.keys())
    print("clearing")
    d.clear()
    print("cleared", len(d), d.keys())
    d["v"] = Res("v")
    print("reused", d.keys())
    print("end of class_dicts")

def many_removals():
    """Thousands of int keys, two in three removed, every key looked up
    (the index stays consistent), then the dict cleared and refilled."""
    var d: dict[int, int] = {}
    n = 3000
    for i in range(n):
        d[i * 7] = i
    var removed = 0
    for i in range(n):
        if i % 3 != 0:
            match d.remove(i * 7):
                case Some(v):
                    removed += v
                case None:
                    print("missing", i)
    var found = 0
    var sum = 0
    for i in range(n):
        match d.get(i * 7):
            case Some(v):
                found += 1
                sum += v
            case None:
                pass
    print(len(d), removed, found, sum)
    # the order kept: the multiples of 3, ascending
    var ordered = true
    var prev = -1
    for k in d:
        if k <= prev or (k / 7) % 3 != 0:
            ordered = false
        prev = k
    print("ordered", ordered)
    # removed from the end, then from the front
    for i in range(n):
        if i % 3 == 0 and i >= n / 2:
            d.remove(i * 7)
    for i in range(n):
        if i % 3 == 0 and i < 300:
            d.remove(i * 7)
    var left = 0
    for i in range(n):
        if (i * 7) in d:
            left += 1
    print(len(d), left, d.keys()[0], d.keys()[len(d) - 1])
    var words: dict[str, int] = {}
    for i in range(1000):
        words[f"w{i}"] = i
    for i in range(1000):
        if i % 2 == 1:
            words.remove(f"w{i}")
    var hits = 0
    for i in range(1000):
        if f"w{i}" in words:
            hits += 1
    print(len(words), hits, words.get("w998"), words.get("w999"))
    d.clear()
    print(len(d), d.get(0), d)
    for i in range(5):
        d[i] = i * i
    print(d)

def sets():
    """Remove from sets of ints, strings and class-free values; clear and
    reuse; many removals."""
    var s: set[int] = {1, 2, 3, 4, 5}
    print(s.remove(3), s.remove(3), s.remove(9))
    print(s, len(s))
    print(s.remove(1), s.remove(5), s)
    s.add(1)
    print(s, 1 in s, 3 in s)
    var t: set[str] = {"a", "b", "c"}
    print(t.remove("b"), t, "b" in t)
    t.add("b")
    print(t)
    # a literal keeps the first of equal elements
    var u: set[int] = {7, 8, 7}
    print(len(u), u.remove(7), len(u), u, 7 in u)
    var big: set[int] = set()
    for i in range(3000):
        big.add(i * 5)
    for i in range(3000):
        if i % 4 != 0:
            big.remove(i * 5)
    var hits = 0
    for i in range(3000):
        if (i * 5) in big:
            hits += 1
    print(len(big), hits)
    var ordered = true
    var prev = -1
    for x in big:
        if x <= prev:
            ordered = false
        prev = x
    print("ordered", ordered)
    big.clear()
    print(len(big), 0 in big, big)
    big.add(42)
    print(big, 42 in big)

def reversing():
    """Reverse strings: ASCII, multi-byte UTF-8, empty."""
    print("hello".reversed(), "héllo".reversed(), "".reversed())
    s = "日本語 ok 🧬!"
    r = s.reversed()
    print(r, len(r) == len(s), r.reversed() == s)
    print("ACGT".reversed(), "a".reversed(), len("".reversed()))

def main():
    """Run each part."""
    int_dicts()
    str_dicts()
    class_dicts()
    many_removals()
    sets()
    reversing()
