# names: readlink glob remove_tree
# calls: fs filename
"""std.fs's `readlink`, `glob` and `remove_tree`: the same pat in the
interpreter and every compiled mode, `readlink` and `remove_tree` over
the C runtime (`pat_fs_readlink`; `pat_fs_lstat`, `pat_fs_list`,
`pat_fs_remove`), `glob` over std.fs's `list_dir`, `is_dir`, `is_link`
and `lstat`."""

extern "C":
    fn __c_pat_fs_readlink(path: str, out: ptr[int]) -> int
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_free(p: ptr[uint8])
    fn __c_pat_fs_lstat(path: str, n: int, out: ptr[int]) -> int
    fn __c_pat_fs_list(path: str, n: int, out: ptr[int]) -> int
    fn __c_pat_fs_remove(path: str, n: int) -> int

def readlink(path: str) -> Result[str, IoError]:
    """A symbolic link's target as stored (Python's `os.readlink`), not
    resolved and not always a path: `/proc/<pid>/fd/3` gives
    `socket:[21633]`.

    path: the link.
    returns: the target, or an IoError (`readlink x: Invalid argument (os
        error 22)` for a path that is not a link).
    """
    if __name_holds_nul(path):
        return Err(__nul_error("readlink", path))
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

def remove_tree(path: str) -> Result[none, IoError]:
    """Remove a directory and everything in it (Python's
    `shutil.rmtree`). A symbolic link is removed, never followed: its
    target and what it holds are left, the tree's links and `path`
    itself when it is one.

    path: the directory (or a link).
    returns: Ok, or the IoError of the first removal that failed:
        `remove_tree <the path that failed>: <reason> (os error N)`; a
        file that is not a directory is `Not a directory (os error
        20)`. What was removed before stays removed.
    """
    if __name_holds_nul(path):
        return Err(__nul_error("remove_tree", path))
    var kind = __rt_kind(path)
    if kind < 0:
        return Err(__rt_error(path, -kind))
    if kind == 4:
        return __rt_remove(path)
    # a file that is not a directory: its listing fails with the
    # system's ENOTDIR
    return __rt_remove_dir(path)

def __rt_error(path: str, e: int) -> IoError:
    """remove_tree's IoError.

    path: the path that failed.
    e: the errno (5, EIO, when not positive).
    returns: `remove_tree path: <strerror> (os error e)`.
    """
    var code = e if e > 0 else 5
    unsafe:
        var m = __c_strerror(int32(code))
        var reason = __str_make_lossy(m, __c_strlen(m))
        return IoError(f"remove_tree {path}: {reason} (os error {code})")

def __rt_kind(path: str) -> int:
    """What a path is, a link not followed.

    path: the path.
    returns: 1 a file, 2 a directory, 3 another kind, 4 a link, or minus
        the errno.
    """
    unsafe:
        var out: ptr[int] = alloc(3)
        var e = __c_pat_fs_lstat(path, path.byte_len(), out)
        var kind = out[0]
        out.free()
        if e != 0:
            return -e if e > 0 else -5
        return kind

def __rt_remove(path: str) -> Result[none, IoError]:
    """Remove a file, a link or an empty directory.

    path: the path.
    returns: Ok, or the IoError.
    """
    unsafe:
        var e = __c_pat_fs_remove(path, path.byte_len())
        if e != 0:
            return Err(__rt_error(path, e))
    return Ok(none)

def __rt_remove_dir(path: str) -> Result[none, IoError]:
    """Remove a directory (not a link) and what it holds, depth first.

    path: the directory.
    returns: Ok, or the first IoError.
    """
    var names: list[str] = []
    unsafe:
        var out: ptr[int] = alloc(1)
        var n = __c_pat_fs_list(path, path.byte_len(), out)
        var addr = out[0]
        out.free()
        if n < 0:
            return Err(__rt_error(path, -n))
        var buf: ptr[uint8] = ptr_at(addr)
        var start = 0
        for i in range(n):
            if buf[i] == uint8(0):
                names.append(__str_make_lossy(buf.offset(start), i - start))
                start = i + 1
        __c_free(buf)
    var sep = "" if path.ends_with("/") else "/"
    for name in names:
        var child = f"{path}{sep}{name}"
        var kind = __rt_kind(child)
        if kind < 0:
            return Err(__rt_error(child, -kind))
        if kind == 2:
            match __rt_remove_dir(child):
                case Err(e):
                    return Err(e)
                case Ok(_):
                    pass
        else:
            match __rt_remove(child):
                case Err(e):
                    return Err(e)
                case Ok(_):
                    pass
    return __rt_remove(path)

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
