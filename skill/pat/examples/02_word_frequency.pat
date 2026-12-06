# Shows: dict counting with get/unwrap_or and set, a multi-key sort with a tuple key, chars and comparisons.
"""Count the words of the text on stdin; print the top 5 by count, ties by word."""

def normalize(word: str) -> str:
    """Lowercase a word and keep only its ASCII letters.

    word: the raw token.
    returns: the cleaned word, possibly empty.
    """
    var out = ""
    for c in word.lower():
        if c >= 'a' and c <= 'z':
            out += str(c)
    return out

def main() throws IoError:
    """Read the text, count, and print the ranking.

    throws IoError: stdin cannot be read.
    """
    text = read_file("/dev/stdin")?
    var counts: dict[str, int] = {}
    var total = 0
    for line in text.split("\n"):
        for token in line.split(" "):
            w = normalize(token)
            if w == "":
                continue
            counts.set(w, counts.get(w).unwrap_or(0) + 1)
            total += 1
    ranked = sorted(counts.items(), key = lambda kv: (-kv[1], kv[0]))
    print(f"{total} words, {len(counts)} distinct")
    for i, kv in enumerate(ranked):
        if i == 5:
            break
        share = float(kv[1]) / total
        print(f"{i + 1}. {kv[0]:<8} {kv[1]:>3} {share:6.1%}")
