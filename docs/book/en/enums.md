# Enums and pattern matching (`match`)

## Why a sum type

The names "product" and "sum" come from **algebraic data types**: you count the possible values of a type as you expand an algebraic expression. A type with fields `a: A, b: B` has |A| × |B| possible values — a **product** (hence "product type" for a `class`, a tuple, a record). A union of variants `Circle(float) | Rect(float, float) | Empty` has |float| + |float|² + 1 — a **sum** (hence "sum type", or tagged union, for an `enum`).

A `class` is therefore a **product type**: a value groups all its fields at once. What is missing is the other case: a value that is **one or the other** of several possibilities — a shape that is a circle, a rectangle or nothing; a result that is a success or a failure. That is the **sum type**, declared with `enum` (as in Rust; Python has none in the language, only an `enum` module).

The stdlib already uses it abundantly: `Option[T]` is a two-variant enum, `Some(T)` and `None`, and `Result[T, E]` has two more, `Ok(T)` and `Err(E)` — hence the `match` of the errors chapter.

## Declaring an enum

An enum declares its **variants**, each with zero, one or several fields (the "payloads"). Each variant is described in the enum's docstring (an undescribed variant produces a warning). A variant without fields is used as is, without parentheses; a variant with fields is constructed like a call:

```pat
"""Enums: a sum type with payloads, methods, display, equality."""

enum Shape:
    """A shape.

    Circle: a circle, by its radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

    def area(self) -> float:
        """The shape's area.

        returns: the area.
        """
        return match self:
            case Circle(r): 3.0 * r * r
            case Rect(w, h): w * h
            case Empty: 0.0

def main():
    """Construct, display, compare."""
    var s = Circle(2.0)
    print(s, s.area())
    print(Rect(3.0, 4.0), Empty)
    print(Circle(2.0) == s, Circle(2.0) == Circle(3.0), Empty == Empty)
```

```sh
$ pat run --interp enum_doc.pat
Circle(2.0) 12.0
Rect(3.0, 4.0) Empty
true false true
```

A few properties, without declaring anything more: display shows the variant and its payload (`Circle(2.0)`, `Empty`); equality `==` is **structural** (two values are equal when they have the same variant and equal payloads); and the enum accepts methods like a class — here `area()` does a `match` on `self`. An enum can also be generic (generics chapter) and implement a trait (traits chapter).

## `match`: the first branch that fits

`match` compares a value against **patterns**, top to bottom, and runs the first branch that fits. Two forms: the **statement**, where each `case` has a block of instructions; and the **expression**, where each `case` yields a value on its line and the whole `match` is that value:

```pat
"""Match: statements, guards, tuples, nesting, wildcards, bool."""

enum Shape:
    """A shape.

    Circle: a circle, by its radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

def describe(s: Shape) -> str:
    """Describe a shape with a match statement.

    s: the shape.
    returns: a one-line description.
    """
    var out = ""
    match s:
        case Circle(r) if r > 10.0:
            out = "big circle"
        case Circle(r):
            out = f"circle r={r}"
        case Rect(w, h):
            out = f"rect {w}x{h}"
        case Empty:
            out = "empty"
    return out

def sign(n: int) -> str:
    """A number's sign, by a guard.

    n: the number.
    returns: the word.
    """
    return match n:
        case k if k < 0: "negative"
        case 0: "zero"
        case _: "positive"

def main():
    """Run every form."""
    print(describe(Circle(20.0)), describe(Circle(1.0)), describe(Rect(2.0, 3.0)), describe(Empty))
    print(sign(-4), sign(0), sign(9))
    var pair = (2, "two")
    var named = match pair:
        case (1, s): "one " + s
        case (n, s): str(n) + " " + s
    print(named)
    var flag = match true:
        case true: 1
        case false: 0
    print(flag)
    var nested = match (Circle(2.0), 5):
        case (Circle(r), n) if n > 3: f"circle {r} with {n}"
        case (_, n): "other " + str(n)
    print(nested)
```

```sh
$ pat run --interp match_forms.pat
big circle circle r=1.0 rect 2.0x3.0 empty
negative zero positive
2 two
1
circle 2.0 with 5
```

A tuple written as the subject — `match (a, b):` — is the match's own and is never stored: its elements are read **in place**, nothing is cloned, so matching on two borrowed parameters needs no copy (the bindings borrow, as usual):

```pat
"""A tuple as a match subject reads its elements in place."""

def describe(a: int, b: str) -> str:
    """Describe the pair (a, b), read in place.

    a: the number.
    b: the word.
    returns: the description.
    """
    return match (a, b):
        case (0, s): "zero " + s
        case (n, s): str(n) + " " + s

def main():
    """Run."""
    print(describe(0, "zero"))  # zero zero
    print(describe(2, "two"))  # 2 two
```

```sh
$ pat run --interp match_tuple.pat
zero zero
2 two
```

## Patterns

A pattern can be:

- a **constant**: a literal (`0`, `'A'`, `"fig"`, `true`) — the branch fits only if the value is equal;
- the **wildcard** `_`: always fits, binds nothing;
- a **name**: if a variant of that name exists (`case Empty:`), it is a variant pattern; otherwise it is a **binding**, which always fits and gives the value to that name (`case (n, s):` binds `n` and `s`, whatever their case);
- a **variant with payload**: `case Circle(r):` fits if the value is a `Circle`, and binds `r` to its radius — we "destructure" the value;
- a **tuple of patterns**: `case (1, s):` — and they can nest, as in `case (Circle(r), n) if n > 3:`;
- a pattern followed by a **guard** `if expr`: the branch fits only if the guard is true (`case k if k < 0:`).

The bare-name rule deserves attention: `case Empty:` designates the variant `Empty` because it exists; `case x:` binds the value to `x` because no variant is called `x`.

## Exhaustiveness

A `match` expression must cover **all** the values of its subject: every variant of an enum (each of `true`/`false` for a bool), or an unguarded wildcard `_`. Otherwise the compiler refuses the program and says what to add:

```pat
"""A match expression must cover every variant."""

enum Shape:
    """A shape.

    Circle: a circle, by its radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

def area(s: Shape) -> float:
    """The shape's area.

    s: the shape.
    returns: the area.
    """
    return match s:
        case Circle(r): 3.0 * r * r
        case Rect(w, h): w * h

def main():
    """Run."""
    print(area(Circle(1.0)))
```

```sh
$ pat run --interp nonexhaustive.pat
nonexhaustive.pat:20:12: error: a match expression must cover every value of its subject: add `case _:` (or a case for each variant)
```

The statement form is checked the same way: a `match` statement must cover all the values of its subject. To handle only some cases and let the others pass, end with `case _: pass`. Coverage is also checked inside tuples, payloads and class patterns: `case (None, _)` and `case (Some(x), _)` together cover all pairs.

## `match` on `Option` and `Result`

`dict.get(k)`, file reads, parsers return an `Option` or a `Result` — and are read with a two-branch `match` (the same `Some`/`None`/`Ok`/`Err` seen in the errors chapter):

```pat
"""Match on Option and Result, as returned by dict.get and friends."""

def parse_int(s: str) -> Result[int, str]:
    """Parse a word as an int.

    s: the word.
    returns: Ok of the value, or Err of why not.
    """
    if s == "":
        return Err("empty word")
    var n = 0
    for c in s:
        if c < '0' or c > '9':
            return Err("not a digit: " + c)
        n = n * 10 + int(c) - int('0')
    return Ok(n)

def show(r: Result[int, str]) -> str:
    """Render a parse result.

    r: the result.
    returns: a one-line text.
    """
    return match r:
        case Ok(n): f"ok: {n}"
        case Err(e): f"err: {e}"

def main():
    """Run."""
    var table: dict[str, int] = {"apple": 3}
    for key in ["apple", "fig"]:
        match table.get(key):
            case Some(v):
                print(key, "->", v)
            case None:
                print(key, "-> absent")
    for w in ["42", "4x", ""]:
        print(show(parse_int(w)))
```

```sh
$ pat run --interp match_option.pat
apple -> 3
fig -> absent
ok: 42
err: not a digit: x
err: empty word
```

## Summary

- `enum` declares a **sum type**: variants, with or without payloads, described in the docstring; construction by `Variant(...)` or a bare variant; structural display and `==`; methods allowed.
- `match subject:` runs the first branch whose pattern fits — as a statement (blocks) or an expression (one value per branch).
- Patterns: constants, wildcard `_`, bindings, variants with destructuring, nested tuples, `if` guards.
- A `match` expression is **exhaustive**: all variants or a `_`, checked at compile time.
- `Option` and `Result` are matched like any enum — the `match` is the natural way to read values that may be missing or failed.
