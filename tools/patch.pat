"""patch.pat — line-anchored, verified, reverse-order batch patcher.

Patch file format — one edit per block:

old:
<old lines...>
new:
<new lines...>
end

Method (the safe way to batch edits):

1. edits are grouped by file;
2. each file's edits are checked for overlap;
3. they are sorted by line number DESCENDING and applied bottom-up, so
line numbers never shift under unapplied edits;
4. BEFORE anything is written, every old block is verified to match its
location exactly — a mismatch is a loud error and nothing is applied;
5. after writing, each new block is verified at its location.

Written in pat, running on the pat interpreter — the project's first
real tool dogfooded end to end (it also passes `patc --check`).

usage: pat run tools/patch.pat <patchfile> [not a parameter]
file: src/foo.rs [not a parameter]
at: 42              # 1-based line number of the first old line [not a parameter]
"""

from std.fs import read_file, write_file

@clone
class Edit:
    """One line-anchored edit.

    file: TODO
    at: TODO
    old: TODO
    new: TODO
    """
    file: str
    at: int
    old: list[str]
    new: list[str]

def parse_patch(src: str) -> list[Edit] throws ValueError:
    """Parse a patch file into a list of edits.

    src: TODO
    returns: TODO
    throws ValueError: TODO
    """
    var edits: list[Edit] = []
    var lines = src.split("\n")
    var i = 0
    while i < len(lines):
        var line = lines[i]
        if line == "" or line.starts_with("#"):
            i += 1
        elif line.starts_with("file: "):
            var edit = Edit(line.slice(6, len(line)), 0, [], [])
            i += 1
            if i >= len(lines) or not lines[i].starts_with("at: "):
                raise ValueError("malformed patch: expected `at: N`")
            edit.at = int(lines[i].slice(4, len(lines[i])))
            i += 1
            if i >= len(lines) or lines[i] != "old:":
                raise ValueError("malformed patch: expected `old:`")
            i += 1
            while i < len(lines) and lines[i] != "new:":
                edit.old.append(lines[i])
                i += 1
            if i >= len(lines):
                raise ValueError("malformed patch: missing `new:`")
            i += 1
            while i < len(lines) and lines[i] != "end":
                edit.new.append(lines[i])
                i += 1
            if i >= len(lines):
                raise ValueError("malformed patch: missing `end`")
            edits.append(edit)
            i += 1
        else:
            i += 1
    return edits

def sort_desc(edits: var list[Edit]):
    """Insertion sort in place, descending by start line.

    edits: TODO
    """
    var i = 1
    while i < len(edits):
        var j = i
        while j > 0 and edits[j - 1].at < edits[j].at:
            edits.swap(j - 1, j)
            j -= 1
        i += 1

def lines_eq(a: list[str], b: list[str]) -> bool:
    """Are two line lists equal?

    a: TODO
    b: TODO
    returns: TODO
    """
    if len(a) != len(b):
        return false
    var i = 0
    while i < len(a):
        if a[i] != b[i]:
            return false
        i += 1
    return true

def join_lines(lines: list[str]) -> str:
    """Join lines with newlines (intercalated, preserving a trailing one).

    lines: TODO
    returns: TODO
    """
    var out = ""
    var i = 0
    while i < len(lines):
        if i > 0:
            out += "\n"
        out += lines[i]
        i += 1
    return out

def apply_to_file(path: str, edits: list[Edit]) throws ValueError, IoError:
    """Verify then apply all edits to one file (bottom-up).

    path: TODO
    edits: TODO
    throws ValueError: TODO
    throws IoError: TODO
    """
    var src = read_file(path)?
    var lines = src.split("\n")
    # overlap check (edits are sorted descending by start line)
    var prev = -1
    for e in edits:
        var start = e.at - 1
        if prev >= 0 and (start == prev or start + len(e.old) > prev):
            raise ValueError(f"overlapping edits in {path} at line {e.at}")
        prev = start
    # pass 1: verify every old block matches at its location — before
    # anything is written
    for e in edits:
        var start = e.at - 1
        var end = start + len(e.old)
        if end > len(lines):
            raise ValueError(f"edit at line {e.at} runs past end of {path}")
        if not lines_eq(lines[start:end], e.old):
            raise ValueError(f"old content mismatch at {path}:{e.at}")
    # pass 2: apply bottom-up (highest line first — line numbers never shift)
    for e in edits:
        var start = e.at - 1
        var end = start + len(e.old)
        lines = lines[0:start] + e.new + lines[end:len(lines)]
    write_file(path, join_lines(lines))?
    # pass 3: verify each new block at its FINAL location — edits are
    # sorted descending, so walking them in reverse (ascending) and
    # accumulating each edit's line delta gives the shifted position
    var check = read_file(path)?
    var check_lines = check.split("\n")
    var shift = 0
    var i = len(edits) - 1
    while i >= 0:
        var e = edits[i]
        var start = e.at - 1 + shift
        var end = start + len(e.new)
        if not lines_eq(check_lines[start:end], e.new):
            raise ValueError(f"post-apply verification failed at {path}:{e.at}")
        shift += len(e.new) - len(e.old)
        i -= 1

def main() throws ValueError, IoError:
    """Apply a patch file.

    throws ValueError: TODO
    throws IoError: TODO
    """
    var args = argv()
    if len(args) < 1:
        raise ValueError("usage: pat run tools/patch.pat <patchfile>")
    var patch_src = read_file(args[0])?
    var edits = parse_patch(patch_src)
    # group by file
    var by_file: dict[str, list[Edit]] = dict()
    for e in edits:
        if not by_file.contains(e.file):
            by_file[e.file] = []
        by_file[e.file].append(e.clone())
    for path in by_file.keys():
        sort_desc(by_file[path])
        apply_to_file(path, by_file[path])
        print(f"patched {path} ({len(by_file[path])} edits)")
