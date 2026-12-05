"""Comparisons and copies at the values' static types: `==`, `!=`, the

order of strings, `in` and `contains` on lists and strings, equality of
lists, tuples, sets, dicts, Option and Result, and deep copies (in Pat in
the compiled modes).
"""

def half(n: int) -> Result[int, str]:
    """Half of an even number.

    n: the number.
    returns: Ok(half), or Err(why).
    """
    if n % 2 == 0:
        return Ok(n / 2)
    return Err("odd")

def words() -> list[str]:
    """Some words.

    returns: them.
    """
    return ["pear", "apple", "fig", "apple"]

def main():
    """Compare and copy every kind of value."""
    var a = "apple"
    var b = "apples"
    print(
        a == "apple",
        a != "apple",
        a == b,
        a < b,
        b < a,
        a <= a,
        "fig" > "apple",
        "" < "a",
        "b" >= "ab",
    )
    print("pp" in a, "x" in a, "" in a, a.contains("ple"), "ppl" not in a)
    var ws = words()
    print("fig" in ws, "kiwi" in ws, ws.contains("pear"), "kiwi" not in ws, 3 in [1, 2, 3])
    print(
        ws == words(),
        ws != words(),
        [1, 2] == [1, 2],
        [1, 2] == [2, 1],
        [[1], [2, 3]] == [[1], [2, 3]],
    )
    print((1, "a") == (1, "a"), (1, "a") != (1, "b"), (1.5, 'c', true) == (1.5, 'c', true))
    var s1 = {1, 2, 3}
    var s2 = {3, 2, 1}
    print(s1 == s2, s1 == {1, 2}, {"a", "b"} == {"b", "a"})
    var d1 = {"x": 1, "y": 2}
    var d2 = {"y": 2, "x": 1}
    print(d1 == d2, d1 == {"x": 1, "y": 3}, d1 != {"x": 1})
    var o: Option[int] = Some(3)
    var n: Option[int] = None
    print(o == Some(3), o == n, n == None, Some("s") == Some("s"), Some([1]) == Some([1]))
    print(half(4) == Ok(2), half(5) == Err("odd"), half(4) == half(6), half(3) != half(5))
    var nested = [[1, 2], [3]]
    var copy = nested.clone()
    copy.append([4])
    print(nested, copy, nested == copy)
    var table = {"k": [1, 2]}
    var got = table.get("k")
    print(got, got == Some([1, 2]))
    var pairs = [(1, "one"), (2, "two")]
    print(pairs.get(1), pairs.get(5), pairs.clone() == pairs)
