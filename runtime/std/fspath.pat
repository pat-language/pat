# names: readlink glob
# calls: fs
"""std.fs's `readlink` and `glob`: the same pat in the interpreter and
every compiled mode, `readlink` over the C runtime (`pat_fs_readlink`),
`glob` over std.fs's `list_dir`, `is_dir`, `is_link` and `lstat`."""

extern "C":
    fn __c_pat_fs_readlink(path: str, out: ptr[int]) -> int
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_free(p: ptr[uint8])

def readlink(path: str) -> Result[str, IoError]:
    """A symbolic link's target as stored (Python's `os.readlink`), not
    resolved and not always a path: `/proc/<pid>/fd/3` gives
    `socket:[21633]`.

    path: the link.
    returns: the target, or an IoError (`readlink x: Invalid argument (os
        error 22)` for a path that is not a link).
    """
    unsafe:
        var out: ptr[int] = alloc(1)
        var n = __c_pat_fs_readlink(path, out)
        var addr = out[0]
        out.free()
        if n < 0:
            var m = __c_strerror(int32(-n))
            var reason = __str_make_lossy(m, __c_strlen(m))
            return Err(IoError(f"readlink {path}: {reason} (os error {-n})"))
        var p: ptr[uint8] = ptr_at(addr)
        var target = __str_make_lossy(p, n)
        __c_free(p)
        return Ok(target)

def glob(pattern: str, recursive: bool = false) -> list[str]:
    """The paths a pattern matches, as Python's `glob.glob` finds them,
    sorted (byte order). `*` matches any characters, `?` one, `[abc]`,
    `[a-z]` one of a set, `[!abc]` one outside it; a name starting with a
    dot is matched only by a pattern starting with one. With `recursive`,
    `**` alone as a component matches any number of directories, this
    one included (not entering a symbolic link). A directory that cannot
    be read gives nothing.

    pattern: the pattern, a path relative to the current directory or
        absolute.
    recursive: `**` matches across directories.
    returns: the paths, sorted.
    """
    var out: list[str] = []
    for p in __glob_iglob(pattern, recursive, false):
        if p != "":
            out.append(p)
    out.sort()
    return out

def __glob_magic(s: str) -> bool:
    """Does a pattern hold a wildcard?

    s: the pattern.
    returns: whether it holds `*`, `?` or `[`.
    """
    return s.contains("*") or s.contains("?") or s.contains("[")

def __glob_split(p: str) -> (str, str):
    """A path's directory and last component (Python's `os.path.split`).

    p: the path.
    returns: the directory (its trailing slashes removed unless it is
        all slashes) and the last component.
    """
    var i = p.byte_len()
    while i > 0 and p.byte(i - 1) != uint8(47):
        i -= 1
    var head = p.byte_slice(0, i)
    var tail = p.byte_slice(i, p.byte_len())
    var all_slashes = true
    for k in range(head.byte_len()):
        if head.byte(k) != uint8(47):
            all_slashes = false
    if head != "" and not all_slashes:
        var j = head.byte_len()
        while j > 0 and head.byte(j - 1) == uint8(47):
            j -= 1
        head = head.byte_slice(0, j)
    return (head, tail)

def __glob_join(a: str, b: str) -> str:
    """Two paths joined (Python's `os.path.join`).

    a: the first.
    b: the second (absolute: it alone).
    returns: the path.
    """
    if b.starts_with("/"):
        return b
    if a == "" or a.ends_with("/"):
        return a + b
    return a + "/" + b

def __glob_listdir(d: str, dironly: bool) -> list[str]:
    """The names in a directory ("": the current one), [] when it
    cannot be read.

    d: the directory.
    dironly: keep the directories alone (a link to one included).
    returns: the names.
    """
    var names: list[str] = []
    match list_dir(d if d != "" else "."):
        case Ok(ns):
            for n in ns:
                if not dironly or is_dir(__glob_join(d, n)):
                    names.append(n)
        case Err(_):
            pass
    return names

def __glob_iglob(pathname: str, recursive: bool, dironly: bool) -> list[str]:
    """The paths a pattern matches (Python's `glob._iglob`).

    pathname: the pattern.
    recursive: `**` matches across directories.
    dironly: directories alone.
    returns: the paths, "" for the current directory.
    """
    var dirname, basename = __glob_split(pathname)
    var out: list[str] = []
    if not __glob_magic(pathname):
        if basename != "":
            if lstat(pathname).is_ok():
                out.append(pathname)
        elif is_dir(dirname):
            out.append(pathname)
        return out
    if dirname == "":
        if recursive and basename == "**":
            return __glob2("", dironly)
        return __glob1("", basename, dironly)
    var dirs: list[str] = []
    if dirname != pathname and __glob_magic(dirname):
        dirs = __glob_iglob(dirname, recursive, true)
    else:
        dirs.append(dirname)
    for d in dirs:
        var names: list[str] = []
        if recursive and basename == "**":
            names = __glob2(d, dironly)
        elif __glob_magic(basename):
            names = __glob1(d, basename, dironly)
        elif basename != "":
            if lstat(__glob_join(d, basename)).is_ok():
                names.append(basename)
        elif is_dir(d):
            names.append(basename)
        for n in names:
            out.append(__glob_join(d, n))
    return out

def __glob1(d: str, pattern: str, dironly: bool) -> list[str]:
    """The names in a directory one pattern matches (hidden ones only
    by a pattern starting with a dot).

    d: the directory.
    pattern: the pattern of one component.
    dironly: directories alone.
    returns: the names.
    """
    var pat: list[char] = []
    for c in pattern:
        pat.append(c)
    var hidden = pattern.starts_with(".")
    var out: list[str] = []
    for n in __glob_listdir(d, dironly):
        if not hidden and n.starts_with("."):
            continue
        var name: list[char] = []
        for c in n:
            name.append(c)
        if __glob_match(name, pat):
            out.append(n)
    return out

def __glob2(d: str, dironly: bool) -> list[str]:
    """`**`: the directory itself ("") and every path below it, hidden
    names and the inside of symbolic links left out.

    d: the directory.
    dironly: directories alone.
    returns: the paths, relative to d.
    """
    var out: list[str] = []
    if d == "" or is_dir(d):
        out.append("")
    __glob_rlist(d, dironly, out)
    return out

def __glob_rlist(d: str, dironly: bool, out: var list[str]):
    """The paths below a directory (Python's `glob._rlistdir`), not
    entering a symbolic link.

    d: the directory.
    dironly: directories alone.
    out: where they go, relative to d.
    """
    for x in __glob_listdir(d, dironly):
        if x.starts_with("."):
            continue
        out.append(x)
        var path = __glob_join(d, x) if d != "" else x
        if is_link(path):
            continue
        var below: list[str] = []
        __glob_rlist(path, dironly, below)
        for y in below:
            out.append(__glob_join(x, y))

def __glob_class_end(p: list[char], i: int) -> int:
    """Where a `[` set ends (Python's fnmatch: a `]` right after `[` or
    `[!` is one of its characters).

    p: the pattern.
    i: the `[`.
    returns: the offset of its `]`, -1 when there is none (the `[` is
        then a plain character).
    """
    var j = i + 1
    if j < len(p) and p[j] == '!':
        j += 1
    if j < len(p) and p[j] == ']':
        j += 1
    while j < len(p) and p[j] != ']':
        j += 1
    return j if j < len(p) else -1

def __glob_class_has(p: list[char], i: int, end: int, c: char) -> bool:
    """Is a character in a `[...]` set?

    p: the pattern.
    i: the set's `[`.
    end: its `]`.
    c: the character.
    returns: whether the set (negated by `!`) holds it.
    """
    var j = i + 1
    var neg = false
    if p[j] == '!':
        neg = true
        j += 1
    var hit = false
    while j < end:
        if j + 2 < end and p[j + 1] == '-':
            if p[j] <= c and c <= p[j + 2]:
                hit = true
            j += 3
        else:
            if p[j] == c:
                hit = true
            j += 1
    return hit != neg

def __glob_match(name: list[char], p: list[char]) -> bool:
    """Does a name match a pattern of one component (Python's
    `fnmatch.fnmatchcase`)?

    name: the name.
    p: the pattern.
    returns: whether it matches.
    """
    var ni = 0
    var pi = 0
    var star = -1
    var star_n = 0
    while ni < len(name):
        if pi < len(p):
            var c = p[pi]
            if c == '*':
                star = pi
                star_n = ni
                pi += 1
                continue
            if c == '?':
                ni += 1
                pi += 1
                continue
            if c == '[':
                var end = __glob_class_end(p, pi)
                if end >= 0:
                    if __glob_class_has(p, pi, end, name[ni]):
                        ni += 1
                        pi = end + 1
                        continue
                elif name[ni] == '[':
                    ni += 1
                    pi += 1
                    continue
            elif c == name[ni]:
                ni += 1
                pi += 1
                continue
        if star < 0:
            return false
        star_n += 1
        ni = star_n
        pi = star + 1
    while pi < len(p) and p[pi] == '*':
        pi += 1
    return pi == len(p)
