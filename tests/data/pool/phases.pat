"""Parallel and serial phases in turn, many times: the counts go from
shared to plain and back at each turn. Each phase's results are checked
against what a serial computation gives; one line a round, then a total.
Run with the number of rounds as its argument (default 20)."""

from std.args import argv
from std.sync import Arc, Atomic, Channel, Mutex
from std.task import par_map

class Item:
    """A value the tasks and the main thread pass around.

    name: a string built from its key.
    key: its number.
    tags: a few strings.
    """
    name: str
    key: int
    tags: list[str]

def make_items(n: int, round: int) -> list[Item]:
    """The input of a round.

    n: the item count.
    round: the round (in the names).
    returns: the items.
    """
    var out: list[Item] = []
    for i in range(n):
        out.append(
            Item("item-" + str(round) + "-" + str(i), i + round, ["a" + str(i), "b" + str(round)]),
        )
    return out

def weigh(it: Item) -> int:
    """A function of an item, run on the pool and on the main thread.

    it: the item.
    returns: its weight.
    """
    var w = it.key * 3
    for t in it.tags:
        w += len(t)
    return w + len(it.name)

def shout(s: str) -> str:
    """A string's upper form, with its length.

    s: the string.
    returns: the new string.
    """
    return s.upper() + ":" + str(len(s))

def relabel(it: Item) -> Item:
    """A new item from an old one (boxes made on the pool, freed on the
    main thread).

    it: the item.
    returns: the new item.
    """
    return Item(it.name + "!", it.key + 1, [it.tags[0], it.name])

def checked(k: int) -> int throws ValueError:
    """Fails on multiples of 7.

    k: the number.
    returns: k * 2.
    throws ValueError: k is a multiple of 7.
    """
    if k % 7 == 0:
        raise ValueError("seven divides " + str(k))
    return k * 2

def leaf(items: Arc[list[Item]], lo: int, hi: int) -> int:
    """The weights of a slice of shared items.

    items: the items, shared.
    lo: the first index.
    hi: past the last.
    returns: their total weight.
    """
    var s = 0
    for i in range(lo, hi):
        s += weigh(items[i])
    return s

def split(items: Arc[list[Item]], lo: int, hi: int, depth: int) -> int:
    """Nested joins: halves spawned and joined, down to `depth`.

    items: the items, shared.
    lo: the first index.
    hi: past the last.
    depth: the levels left.
    returns: their total weight.
    """
    if depth == 0 or hi - lo < 2:
        return leaf(items, lo, hi)
    var mid = (lo + hi) // 2
    var a = spawn split(items.clone(), lo, mid, depth - 1)
    var b = spawn split(items.clone(), mid, hi, depth - 1)
    return a.join() + b.join()

def produce(out: Channel[str], words: Arc[list[str]], times: int):
    """Sends strings built from shared words while the main thread reads
    the same words.

    out: the channel.
    words: the words, shared.
    times: the passes over the words.
    """
    for t in range(times):
        for w in words:
            out.send(w + "/" + str(t))
    out.close()

def note(log: Arc[Mutex[list[str]]], done: Atomic, words: Arc[list[str]], k: int):
    """A detached task: appends to a shared log and counts itself done.

    log: the log.
    done: the counter.
    words: shared words it reads.
    k: its number.
    """
    var s = 0
    for w in words:
        s += len(w)
    var g = log.lock()
    g.append("note" + str(k) + "=" + str(s))
    del g
    done.add(1)

def serial_work(items: list[Item], words: Arc[list[str]]) -> int:
    """A serial phase: boxes made and dropped on the main thread.

    items: the round's items.
    words: shared words.
    returns: a checksum.
    """
    var s = 0
    for rep in range(20):
        var tmp: list[str] = []
        for it in items:
            tmp.append(it.name + str(rep))
            s += weigh(it)
        for w in words:
            tmp.append(w)
        var d: dict[str, int] = {}
        for t in tmp:
            d[t] = len(t)
        s += len(d)
    return s

def round_of(r: int, words: Arc[list[str]], log: Arc[Mutex[list[str]]], done: Atomic) -> int:
    """One round of every phase; panics on a wrong result.

    r: the round.
    words: shared words.
    log: the detached tasks' log.
    done: the detached tasks' counter.
    returns: the round's checksum.
    """
    var items = make_items(24, r)
    var sum = 0
    # par_map over objects: compared with the serial weights
    var serial = 0
    for it in items:
        serial += weigh(it)
    var ws = par_map(items, weigh)
    var total = 0
    for w in ws:
        total += w
    if total != serial:
        panic("par_map over objects: " + str(total) + " != " + str(serial))
    sum += total
    sum += serial_work(items, words)
    # par_map over strings, the results freed here
    var names: list[str] = []
    for it in items:
        names.append(it.name)
    var ss = par_map(names, shout)
    for i in range(len(ss)):
        if ss[i] != shout(names[i]):
            panic("par_map over strings: " + ss[i])
        sum += len(ss[i])
    # objects made on the pool, dropped on the main thread
    var rs = par_map(items, relabel)
    for i in range(len(rs)):
        if rs[i].key != items[i].key + 1 or rs[i].tags[1] != items[i].name:
            panic("relabel")
        sum += rs[i].key
    sum += serial_work(items, words)
    # spawn and join; a task that fails
    var t1 = spawn checked(r * 7 + 1)
    var t2 = spawn checked(r * 7)
    sum += t1.join()
    try:
        t2.join()
        panic("the failing task did not fail")
    except ValueError as e:
        sum += len(e.message())
    # par_map with a failing element
    try:
        var xs = par_map([r * 7 + 2, r * 7 + 7, r * 7 + 3], checked)
        panic("par_map with a failing element succeeded: " + str(len(xs)))
    except ValueError as e:
        sum += len(e.message())
    # nested joins over shared items
    var shared = Arc(items.clone())
    var nested = split(shared.clone(), 0, 24, 3)
    if nested != serial:
        panic("nested joins: " + str(nested) + " != " + str(serial))
    sum += nested
    # a producer still running while the main thread reads what it reads
    var ch: Channel[str] = Channel(4)
    var p = spawn produce(ch, words.clone(), 3)
    var got = 0
    var mine = 0
    while true:
        for w in words:
            mine += len(w)
        match ch.recv():
            case Some(s):
                got += len(s)
            case None:
                break
    p.join()
    sum += got
    # detached tasks, ending while the main thread works alone
    for k in range(3):
        (spawn note(log.clone(), done.clone(), words.clone(), r * 3 + k)).detach()
    sum += serial_work(items, words)
    return sum

def main():
    """The rounds, then the detached tasks' count."""
    var args = argv()
    var rounds = 20
    if len(args) > 0:
        match args[0].parse_int():
            case Some(n):
                rounds = n
            case None:
                pass
    var ws: list[str] = []
    for i in range(16):
        ws.append("word" + str(i * i))
    var words = Arc(ws)
    var log = Arc(Mutex([""]))
    var done = Atomic(0)
    var total = 0
    for r in range(rounds):
        var s = round_of(r, words.clone(), log.clone(), done.clone())
        print("round", r, s)
        total += s
    print("total", total)
