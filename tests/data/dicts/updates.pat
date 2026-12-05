"""Dict updates that read a pair then write it (`d[k] = d.get(k)... + 1`,
`d[k] += v`, `d[k] = d[k] + v`, `if k in d: d[k] = ...`), which the
compiled modes do over one probe, with keys of every kind; removals
between a read and a write; dicts that grow across several index sizes;
dicts that go through the runtime's dynamic paths (cloned in a list,
compared and displayed in tuples, held by an enum and a closure). Each
mode prints what the interpreter prints."""

class Money:
    """An amount.

    cents: the amount.
    """
    cents: int

    @trait(Add)
    operator +(self: Money, other: Money) -> Money:
        """The sum.

        other: the other.
        returns: the sum.
        """
        return Money(cents = self.cents + other.cents)

def side(d: var dict[int, int], k: int) -> int:
    """Remove a key and say so.

    d: the dict.
    k: the key to remove.
    returns: 1.
    """
    print("side", k)
    d.remove(k)
    return 1

def key_of(x: int) -> int:
    """A key, said.

    x: the input.
    returns: the key.
    """
    print("key_of", x)
    return x % 3

class Box:
    """A dict held in a field.

    counts: the dict.
    """
    counts: dict[str, int]

def bump_all(d: var dict[int, int], n: int, stride: int) -> int:
    """Update n keys in the four forms, in turn.

    d: the dict.
    n: how many updates.
    stride: the step between keys (mod 5003).
    returns: a checksum of the dict after.
    """
    for i in range(n):
        k = i * stride % 5003
        w = i % 4
        if w == 0:
            d[k] = d.get(k).unwrap_or(0) + 1
        elif w == 1:
            if k in d:
                d[k] += 1
            else:
                d[k] = 1
        elif w == 2:
            if k not in d:
                d[k] = 0
            d[k] = d[k] + 1
        else:
            if k in d:
                old = d[k]
                d[k] = old + 1
            else:
                d[k] = d.get(k).unwrap_or(0) + 1
    var sum = 0
    var j = 0
    for k, v in d.items():
        sum = (sum * 31 + k * 7 + v + j) % 1000000007
        j += 1
    return sum

def grow() -> str:
    """Int keys inserted and updated across index sizes 16 to 16384.

    returns: the sizes and checksums seen.
    """
    var d: dict[int, int] = {}
    var out: list[str] = []
    for n in [5, 9, 17, 33, 100, 1000, 5003]:
        c = bump_all(d, n * 3, 7919)
        out.append(f"{len(d)}:{c}")
    return " ".join(out)

def floats() -> str:
    """Float keys: int-valued, fractional, both zeros.

    returns: the dict shown.
    """
    var d: dict[float, int] = {}
    for i in range(40):
        f = float(i % 9) / 2.0 - 1.0
        d[f] = d.get(f).unwrap_or(0) + 1
        d[f] += i
    d[0.0] = d.get(-0.0).unwrap_or(100) + 1
    d[-0.0] += 5
    if -0.0 in d:
        d[-0.0] = d[-0.0] * 2
    return f"{d}"

def chars_bools() -> str:
    """Char and bool keys.

    returns: the two dicts shown.
    """
    var c: dict[char, int] = {}
    for ch in "abracadabra, alakazam":
        if ch in c:
            c[ch] += 1
        else:
            c[ch] = 1
    var b: dict[bool, int] = {}
    for i in range(30):
        t = i % 3 == 0
        b[t] = b.get(t).unwrap_or(0) + i
    return f"{c} {b}"

def strings() -> str:
    """String keys: counts, a dict in a field, removals in between.

    returns: what they hold.
    """
    var d: dict[str, int] = {}
    var bx = Box(counts = {})
    for i in range(300):
        w = f"w{i * 37 % 41}"
        d[w] = d.get(w).unwrap_or(0) + 1
        bx.counts[w] = bx.counts.get(w).unwrap_or(10) + i
        if i % 7 == 0:
            r = f"w{i % 13}"
            seen = d.get(w)
            d.remove(r)
            d[w] = seen.unwrap_or(0) + 100
        if w in bx.counts:
            bx.counts[w] -= 1
    var parts: list[str] = []
    for k, v in d.items():
        parts.append(f"{k}={v}")
    return f"{len(d)} {', '.join(parts)} | {bx.counts}"

def tuples() -> str:
    """Tuple keys, and a key built by an expression.

    returns: the dict shown.
    """
    var d: dict[(int, str), int] = {}
    for i in range(60):
        a = i % 4
        s = f"t{i % 3}"
        d[a, s] = d.get((a, s)).unwrap_or(0) + i
        if (a, s) in d:
            d[a, s] += 1
        if i % 11 == 0:
            d.remove((a + 1, s))
    var e: dict[int, int] = {}
    for i in range(50):
        e[i % 6 + 1] = e.get(i % 6 + 1).unwrap_or(0) + 1
        if i % 5 * 2 in e:
            e[i % 5 * 2] += 10
    return f"{d} {e}"

def removals() -> str:
    """Removals between the read and the write of a pair, and a removal
    of the key itself inside an `if k in d:`.

    returns: the dict's pairs in order after each step.
    """
    var d: dict[int, int] = {}
    for i in range(12):
        d[i * 10] = i
    var out: list[str] = []
    for k in [30, 0, 110, 50, 70]:
        v = d.get(k)
        d.remove(k - 10)
        d[k] = v.unwrap_or(-1) + 1000
        out.append(f"{list(d.items())}")
    if 50 in d:
        d.remove(50)
        d[50] = d.get(50).unwrap_or(-7)
    if 70 in d:
        x = d[70]
        d.remove(60)
        d[70] = x + 1
    if 110 not in d:
        d[110] = 1
    else:
        d[110] += 1
        d.remove(20)
        d[110] = d[110] * 3
    out.append(f"{list(d.items())}")
    d.clear()
    for k in [5, 6, 7]:
        d[k] = d.get(k).unwrap_or(0) + k
    out.append(f"{list(d.items())}")
    return "\n".join(out)

def dynamic() -> str:
    """Dicts through the runtime's own paths: cloned in a list, held by an
    enum payload and a closure, nested, compared and displayed inside
    tuples (the runtime's C code reads the pairs the library wrote).

    returns: what they show.
    """
    var a: dict[int, int] = {}
    for i in range(20):
        a[i % 7] = a.get(i % 7).unwrap_or(0) + i
    var ds: list[dict[int, int]] = [a.clone(), a.clone()]
    var copy = ds.clone()
    copy[1][3] += 100
    copy[0][99] = copy[0].get(99).unwrap_or(5) + 1
    var back = copy[1].clone()
    back[3] = back[3] + 1
    back.remove(0)
    back[0] = back.get(0).unwrap_or(-1)
    var held: Option[dict[int, int]] = Some(back.clone())
    var out = held.unwrap()
    out[6] += 1000
    if 1 in out:
        out[1] = out[1] - 24
    var nested: dict[str, dict[int, int]] = {}
    for i in range(12):
        name = f"n{i % 3}"
        if name not in nested:
            nested[name] = {}
        nested[name][i % 4] = nested[name].get(i % 4).unwrap_or(0) + i
    snap = a.clone()
    look = lambda k: snap.get(k).unwrap_or(-1) * 2
    same = (a.clone(), 1) == (ds[1].clone(), 1)
    differ = (a.clone(), 1) == (copy[1].clone(), 1)
    return f"{(a.clone(), 1)} {same} {differ} {a == copy[0]} {copy} {back} {out} {nested} {look(3)} {look(50)}"

def edges():
    """What the rewrite leaves alone or must keep in order: a value that
    calls the program's code, a key computed by a call, a class's own
    `+`, list and string values, a rebound key, several stores in one
    branch."""
    var d: dict[int, int] = {}
    for i in range(6):
        d[i] = i * 10
    var x = side(d, 2)
    d[4] = d.get(4).unwrap_or(0) + x
    print(d)
    d[2] = 7
    for i in range(5):
        d[key_of(i)] += 1
    print(d)
    var m: dict[str, Money] = {}
    m["a"] = Money(cents = 5)
    m["a"] += Money(cents = 7)
    if "a" in m:
        m["a"] = m["a"] + Money(cents = 1)
    print(m["a"].cents)
    var l: dict[int, list[int]] = {}
    for i in range(6):
        if i % 2 in l:
            l[i % 2] = [i, len(l[i % 2])]
        else:
            l[i % 2] = [i]
    print(l)
    var s: dict[char, str] = {}
    for c in "hello":
        if c not in s:
            s[c] = ""
        else:
            s[c] += "+"
        s[c] += str(c)
    print(s)
    var n: dict[int, int] = {}
    for k in [1, 2, 1, 3, 1]:
        if k in n:
            n[k] += 1
            n[k] += 2
            v = n[k] * 10
            print("v", v)
        else:
            n[k] = 1
            n[k] += 100
    var k = 1
    if k in n:
        k = k + 1
        n[k] = 5
    print(n)
    var f: dict[float, float] = {}
    for i in range(10):
        key = float(i % 4) * 0.5
        f[key] = max(f.get(key).unwrap_or(0.0), float(i)) + min(1.0, 2.0)
        if key in f:
            f[key] -= 0.25
    print(f)
    var t: dict[(int, int), int] = {}
    for i in range(8):
        t[i % 2, i % 3] = t.get((i % 2, i % 3)).unwrap_or(0) + 1
        t[i % 2, i % 3] *= 2
    print(t)

def main():
    """Print every case."""
    print(grow())
    print(floats())
    print(chars_bools())
    print(strings())
    print(tuples())
    print(removals())
    print(dynamic())
    edges()
