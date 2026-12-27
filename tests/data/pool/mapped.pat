"""Mapped .npy files: views, slices and clones of a mapped array, the
last one let go in another task, a map that fails, a task that panics."""

import std.array
from std.future import sleep
from std.sync import Arc, Channel

def total(a: own ndarray[float, 1], fail: bool) -> float:
    """The sum of an array this task lets go.

    a: the array.
    fail: whether to panic holding it.
    returns: the sum.
    """
    var none_left: list[float] = []
    if fail:
        return none_left[a.size()]
    return a.sum()

def shared(a: Arc[ndarray[float, 1]]) -> float:
    """The sum of a shared mapped array.

    a: the array.
    returns: the sum.
    """
    return a.sum()

def open_one(path: str) -> ndarray[float, 1]:
    """Map a file.

    path: the file.
    returns: a view of it: the array itself is let go here.
    """
    var m: ndarray[float, 1] = map_npy(path).unwrap()
    return m[1:]

def main():
    """Rounds of maps."""
    var path = "stress_map.npy"
    save_npy(path, ndarray([float(i) for i in range(5000)]))
    write_file("stress_bad.npy", "not an array")
    var sum = 0.0
    var bad = 0
    for i in range(100):
        var ts: list[Task[float]] = []
        ts.append(spawn total(open_one(path), false))
        var m: ndarray[float, 1] = map_npy(path).unwrap()
        var c = m.clone()
        c[0] = 1.0
        ts.append(spawn total(c, false))
        ts.append(spawn total(m[10:20], false))
        if i % 25 == 0:
            (spawn total(m[1:], true)).detach()
        var a = Arc(m)
        ts.append(spawn shared(a.clone()))
        ts.append(spawn shared(a))
        var r: Result[ndarray[float, 1], IoError] = map_npy("stress_bad.npy")
        match r:
            case Ok(x):
                sum += x[0]
            case Err(e):
                bad += 1
        for t in move ts:
            sum += t.join()
    print(sum, bad)
    remove(path)
    remove("stress_bad.npy")
