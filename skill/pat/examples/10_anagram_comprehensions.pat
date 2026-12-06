# Shows: list and dict comprehensions, set(xs), sorted on chars, grouping into dict[str, list[str]], zip, any/all, map/filter.
"""Group the words on stdin into anagram classes and print the classes of two or more words."""

def signature(word: str) -> str:
    """The letters of a word in sorted order: equal for anagrams.

    word: a lowercase word.
    returns: its sorted letters.
    """
    return "".join([str(c) for c in sorted(word)])

def main() throws IoError:
    """Read the words, group them, print the classes.

    throws IoError: stdin cannot be read.
    """
    text = read_file("/dev/stdin")?
    words = [w.lower() for w in text.split("\n") if w.trim() != ""]
    unique = set(words)
    var groups: dict[str, list[str]] = {}
    for w in sorted(list(unique)):
        key = signature(w)
        if key in groups:
            groups[key].append(w)
        else:
            groups.set(key, [w])
    sizes = {k: len(v) for k, v in groups.items()}
    classes = sorted([k for k in groups.keys() if sizes[k] >= 2], key = lambda k: (-sizes[k], k))
    for k in classes:
        print(f"{sizes[k]}: {", ".join(groups[k])}")
    lengths = [len(w) for w in unique]
    print(f"{len(words)} words, {len(unique)} distinct, {len(classes)} classes")
    print(
        f"all lowercase: {all([w == w.lower() for w in words])}, any longer than 6: {any([n > 6 for n in lengths])}",
    )
    pairs = [f"{a}/{b}" for a, b in zip(classes, classes.map(lambda k: sizes[k]))]
    print(" ".join(pairs.filter(lambda p: not p.starts_with("a"))))
