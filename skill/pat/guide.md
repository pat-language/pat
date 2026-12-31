# pat for Python and Rust programmers

pat reads like Python (indentation, `def`, f-strings, comprehensions,
`try`/`except`, tuple assignment) and checks like Rust (static types,
ownership, no garbage collector, `Option`/`Result`). This guide lists
what you need to write correct pat and, above all, what your Python or
Rust habits would get wrong. It is checked against pat main at commit
34c5286: every `pat` block below compiles, and its `#>` lines are exactly what it
prints (`#<` lines, where present, are its stdin). A single-file program
is built with `patc sol.pat -o sol --release` or run with
`pat run sol.pat`.

## The rules that bite most often

1. Every module, function, method, class, enum and trait has a
   **docstring**. A missing one is a compile error.
2. `'x'` (one character in single quotes) is a `char`, not a `str`:
   write `" ".join(xs)`, compare `s[0] == 'a'`, and write strings in
   double quotes.
3. Integer `/` **truncates** and stays an `int` (`7 / 2` is 3, `-7 / 2`
   is -3), where Python's `/` gives a float. `//` and `%` are Python's
   (floored: `-7 // 2` is -4, `-7 % 2` is 1); Rust's and C's `%` is
   `a.rem(b)`. For a fraction write `float(a) / b`.
4. A plain `x = ...` binding is immutable; `var x = ...` can be rebound
   and mutated. Parameters are annotated and read-only (a Python
   `n += 1` on a parameter becomes `var n2 = n`); a parameter typed
   `var T` mutates the caller's value.
5. `d.get(k)`, `xs.get(i)`, `xs.pop()`, `s.parse_int()` and
   `s.parse_float()` return an `Option`. `?` works on a `Result` only.
6. Storing a non-`Copy` value (list, dict, set, tuple, class instance)
   into a container, field or return value **moves** it: write
   `move x` or `x.clone()` when the checker asks.
7. A float accumulator starts as a float: `var total = 0.0`. An int
   widens to a float where a float is expected (`n * 0.5`, `sqrt(n)`, a
   `float` parameter), but `var total = 0` is an `int` binding and
   `total += 1.5` is a type error.
8. To exit with a status, call `exit(code)` (it flushes stdout and
   stderr first), or return it from `def main() -> int`.
9. `print` prints lists, tuples, bools and `Option`s in pat's own form
   (`[a, b]`, `true`, `Some(3)`), not Python's (`['a', 'b']`, `True`):
   build output text yourself with f-strings and `join`.

## Program shape

```pat
"""Sum the integers on stdin, one per line; exit 2 on a bad line."""

def parse_line(text: str, n: int) -> int:
    """Read one integer.

    text: the line.
    n: its number, from 1.
    returns: the value.
    """
    match text.trim().parse_int():
        case Some(v):
            return v
        case None:
            eprint(f"line {n}: not an integer: '{text}'")
            exit(2)
    return 0

def main() throws IoError:
    """Read stdin and print the total.

    throws IoError: stdin cannot be read.
    """
    lines = open("/dev/stdin", "r")?.lines()?
    var total = 0
    for i, line in enumerate(lines, 1):
        total += parse_line(line, i)
    print(total)
#< 3
#< 4
#< -2
#> 5
```

- The module docstring comes first. Top-level statements are for
  constants (`LIMIT = 100`, ALL_CAPS) and definitions; the work happens
  in `main()`, which the runtime calls (there is no
  `if __name__ == "__main__"`).
- **Docstring template.** A summary line, then one `name: meaning` line
  per parameter (never `self`), `returns:` when there is a result, and
  `throws Type:` per declared error; classes list their fields, enums
  their variants. A summary-only docstring compiles with warnings;
  `patfmt -w file.pat` fills in the missing lines as `TODO`s. A function
  with no parameters, no result and no `throws` needs only the summary.
- **Exit status.** A normal end is status 0, or `main`'s result when it
  is `def main() -> int` (with or without `throws`); an uncaught
  declared error prints `error: Type: message` on stderr and exits 1; a
  panic prints `panic: ...` and exits 1. `exit(code)` ends the program at
  once from any function.
- `-> none` or no return type for a function that returns nothing
  (`-> None` is an error: `None` is the empty `Option`).
- Every prelude and stdlib name (`print`, `sorted`, `sqrt`, `pi`,
  `read_file`, `open`, `argv`) is available with no import.
- Nested functions are allowed; lambdas are one expression
  (`lambda x: x * 2`).

## Bindings and types

| Python / Rust | pat |
|---|---|
| `x = 1; x = 2` | `var x = 1` then `x = 2` (a plain `x = 1` cannot be rebound or mutated) |
| `xs = []` | `var xs: list[int] = []` (an empty collection needs an annotation or a later use that pins it) |
| `a, b = b, a + b` | the same (the right side is evaluated first); `var lo, hi = 0, n` declares two `var`s |
| `a, b = pair` | the same; also `for a, b in pairs:` and `match pair: case (a, b): ...` |
| `True`, `False`, `None` | `true`, `false`; `None` is the empty `Option`; `none` is the unit value |
| `def f(x):` | `def f(x: int) -> int:` (parameters annotated; the return type may be inferred) |
| `fn f(v: &mut Vec<i64>)` | `def f(v: var list[int]):`, called `f(xs)` with `xs` a `var` binding |
| `x: i32` | `int` is 64-bit; `float` is 64-bit; `int32`, `uint8`, `float32` exist |
| `isinstance`, `hash`, `ord`, `chr`, `input`, `divmod`, `pow` | not available (see below for each replacement) |

Types: `int`, `float`, `bool`, `char`, `str`, `list[T]`, `dict[K, V]`,
`set[T]`, tuples `(int, str)` (also `tuple[int, str]`), `Option[T]`,
`Result[T, E]`, function types `fn(int) -> int`. A loop variable is a
fresh binding each pass (`for var i in ...` makes it mutable). A
function binds each name once: declaring a name the function already
binds (a parameter, a local of an enclosing block) with `var`, as a
loop variable or in a pattern is an error, where Python reuses names
freely; give the new value another name.

**Numbers.** A literal takes the type the context expects; otherwise
`19` is an `int` and `19.5` a `float`. An `int` widens to `float` as in
Python: mixed arithmetic and comparisons are float ones, and an int
goes where a float is expected (a float parameter, variable, field,
return value or list element; `[0, 1.5]` is a `list[float]`). A
`list[int]` stays a `list[int]`. Convert with `float(n)`, `int(x)`
(truncates toward zero), `round(x)` (an `int`, ties to even),
`round(x, 2)`.

```pat
n = 3
var x: float = 0
var total = 0.0
total += n
print(x, total, n * 0.5, sqrt(n), [0, 1.5], 2 == 2.0, max(1, 2.5))
#> 0.0 3.0 1.5 1.7320508075688772 [0.0, 1.5] true 2.5
var a = 0
var b = 1
for _ in range(5):
    a, b = b, a + b
k, v = ("x", 7)
print(a, b, k, v)
#> 5 8 x 7
```

## Integer semantics

| Expression | pat | Python |
|---|---|---|
| `7 / 2`, `-7 / 2` | `3`, `-3` (truncates, an `int`) | `3.5`, `-3.5` |
| `-7 // 2`, `-7 % 2` | `-4`, `1` | the same |
| `(-7).rem(2)` | `-1` (C's and Rust's `%`) | `math.fmod` |
| `float(7) / 2` | `3.5` | `7 / 2` |
| `var f: float = a / b` | compile error: "integer `/` truncates: write `float(a) / b`" | a float |
| `2 ** 10` | `1024`; `10 ** -1` panics | `1024`; `0.1` |
| `9223372036854775807 + 1` | panic `RuntimeError: integer overflow` | big int |

- The checker refuses an integer `/`, `//` or `%` whose result would
  widen to a float (`x * (a / b)`, `a / b < 0.5`), so a truncation never
  slips into float code. A mean: `float(sum(xs)) / len(xs)`.
- Every integer operation is checked: overflow and division by zero
  panic. `a.wrapping_add(b)`, `wrapping_sub`, `wrapping_mul`,
  `wrapping_neg()` keep the low 64 bits (hashes);
  `uint8.wrapping(x)` converts keeping the low bits (`uint8(x)` panics if
  x does not fit);
  `a.checked_add(b)`, `checked_sub`, `checked_mul`, `checked_div`,
  `checked_mod` return `Option[int]`.
- Floats follow IEEE 754 and never panic (`1.0 / 0.0` is `inf`).
  `sqrt`, `floor`, `ceil`, `log`, `exp`, `fabs`, `isnan`, `pi`, `inf`
  give `float` (`int(floor(x))` for an int).
- Bits: `& | ^ ~ << >>` as in Python; `x.swap_bytes()` for the other
  byte order.

```pat
a = -7
b = 2
print(a / b, a // b, a % b, a.rem(b), float(a) / b, 7 % -2)
#> -3 -4 1 -1 -3.5 -1
```

## Strings and chars

`str` is immutable UTF-8 and `Copy` (assigning or storing one never
moves it). Indexing, slicing and `len` count characters; `s[i]` and
`for c in s` give `char`s. Slices are Python's, negative bounds included
(`s[-3:]`, `s[:-1]`), but take no step (`s[::-1]` is a syntax error).

| Python | pat |
|---|---|
| `s.strip()`, `s.lstrip()`, `s.rstrip()` | `s.trim()`, `s.trim_start()`, `s.trim_end()` |
| `s.startswith(p)`, `s.endswith(p)` | `s.starts_with(p)`, `s.ends_with(p)` |
| `s.split()` | `[w for w in s.split(" ") if w != ""]` (`split` always takes a separator string; no maxsplit) |
| `s.split(",")` | `s.split(",")` (empty fields kept: `"a,,b"` gives 3 parts) |
| `", ".join(xs)` | the same, `xs: list[str]`; join chars with `"".join([str(c) for c in cs])` |
| `sub in s`, `c in s` | the same (`sub: str` or `c: char`), or `s.contains(sub)` |
| `s.find(sub)` | `s.find(sub)`: a byte offset, `-1` if absent (equal to the index for ASCII) |
| `s.lower()`, `s.upper()`, `s.replace(a, b)` | the same (ASCII letters only for case) |
| `s[::-1]` | `s.reversed()` |
| `"-" * n` | the same (also `[0] * n` for lists) |
| `int(s)` on bad text raises | `s.parse_int()` gives `Option[int]` (accepts blanks around, a sign); `int(s)` panics on bad text |
| `float(s)` | `s.parse_float()` gives `Option[float]` |
| `str(42)`, `str(c)` | the same; `f"{x}"` is usually shorter |
| `c.isdigit()`, `s.isalpha()`, `isalnum`, `isspace`, `isupper`, `islower` | the same on a `str` and on a `char` (ASCII only: `"é".isalpha()` is false) |
| `ord(c)`, `chr(n)` | `int(c)`, `char(n)` |
| `list(s)` | `list(s)` gives `list[char]` |
| `s.count(x)`, `s.index(x)`, `s.zfill(n)`, `s.ljust(n)` | none: a loop, `s.find(x)`, `f"{n:05d}"`, `f"{s:<10}"` |

`+` between any mix of `str` and `char` gives a `str`. Build a string
in a loop with `var out = ""` and `out += piece`.

```pat
word = "Hello"
var letters = 0
for c in word:
    if (c >= 'a' and c <= 'z') or (c >= 'A' and c <= 'Z'):
        letters += 1
first = word[0]  # a char
print(letters, first == 'H', int(first), char(72), str(first) + "i", word[-3:])
#> 5 true 72 H Hi llo
```

## Formatting

f-strings take Python's format-spec mini-language, checked at compile
time: `[[fill]align][sign][#][0][width][,|_][.precision][type]`. The
braces hold any expression, string literals in either quote included.

```pat
x = 3.14159
n = 1234567
name = "ab"
xs = ["a", "b"]
print(f"{x:.2f}|{x:8.3f}|{n:,}|{n:>10}|{name:<5}|{name:^6}|{0.256:.1%}")
#> 3.14|   3.142|1,234,567|   1234567|ab   |  ab  |25.6%
print(f"{n:08d}|{255:#x}|{x:.3e}|{-5:+d}|{7:03}|{2.5:.0f}|{1234.5:,.2f}")
#> 01234567|0xff|3.142e+00|-5|007|2|1,234.50
print(f"[{", ".join(xs)}] {len(xs) * 2} {xs[-1] + "!"} {n // 1000}")
#> [a, b] 4 b! 1234
width = 7
print(format(x, ".1f"), format(42, f">{width}"), format("s", "*^5"))
#> 3.1      42 **s**
print(f"{{braces}} {name}!")
#> {braces} ab!
```

- `format(x, spec)` applies a spec at run time: the way to a computed
  width (nested specs `{x:{w}}` are not supported).
- Rounding is Python's (exact value, correctly rounded:
  `f"{0.125:.2f}"` is `0.12`; `round(2.675, 2)` is `2.67`).
- No `%` formatting, no `str.format`, no `{x!r}` or `{x=}`.
- `print(a, b)` separates with one space and ends the line; it takes no
  `end=` or `sep=`. A float prints as Python's `repr` does
  (`0.1 + 0.2` is `0.30000000000000004`, `1e16` is `1e+16`).

## Input and output

```pat
"""Two ways to read stdin."""

def main() throws IoError:
    """Read the first line, then the rest line by line.

    throws IoError: stdin cannot be read.
    """
    var f = open("/dev/stdin", "r")?
    first = f.read_line()?
    print(f"first: {first}")
    for line in f:
        print(len(line))
#< header
#< abc
#< de
#> first: header
#> 3
#> 2
```

- `open(path, "r")?.lines()?` gives a `list[str]` of the lines without
  their `\n` and no trailing empty element; `read_file(path)?` gives the
  whole text (`text.split("\n")` on input ending in `\n` has a final
  `""`).
- `for line in f` over `var f = open(...)?` reads one line per pass, in
  constant memory.
- `read_line()` (stdin) and `f.read_line()` return `Result[str,
  IoError]` and give `""` both for an empty line and at end of input:
  use them when the input says how many lines follow, `lines()` or
  `for` otherwise.
- A read that fails (a disk that goes away) is the `Err` of these; in
  `for line in f` it is a `RuntimeError` panic.
- `open`, `read_file` return a `Result`: `?` needs the function to
  declare `throws IoError` (as `main() throws IoError:`), or take the
  value with `.unwrap()`, `.expect("msg")` or `.unwrap_or(default)`.
- A path or a host that holds a NUL (`"a\0b"`) is refused by every
  function of std: an `IoError`, and `exists` is false.
- `print` writes stdout, `eprint` stderr (stdout is flushed first).
  `write_file(path, text)?` writes a file; `argv()` gives the arguments.
- To write piece by piece: `with var f = open(path, "w"):` and
  `f.write(text)?`. The end of the block closes the file and raises the
  `IoError` of a text that could not be written; without a `with`, end
  with `f.close()?`.
- Bytes: `f.read_bytes(n)?` gives the next `n` as a `list[uint8]`, fewer
  at the end alone, `[]` once there are none; `f.write_bytes(b)?` writes
  them. A loop on `f.read_bytes(65536)?` copies a file of any size in
  constant memory, and both mix with the lines and texts of the same
  file.

## Collections

```pat
var xs = [3, 1, 2]
xs.append(4)
last = xs.pop()  # Some(4): pop returns an Option
xs.extend([5, 6])
xs.insert(0, 9)
first = xs.pop(0)  # Some(9)
xs.sort()  # in place, ascending; no key argument
print(xs, len(xs), xs[0], xs[-1], xs[1:3], xs[-2:], xs.get(10), 2 in xs, first)
#> [1, 2, 3, 5, 6] 5 1 6 [2, 3] [5, 6] None true Some(9)
var counts: dict[str, int] = {}
for w in ["b", "a", "b"]:
    counts[w] = counts.get(w).unwrap_or(0) + 1
counts["z"] = 1  # insert or replace
counts["z"] += 4  # the key must exist
removed = counts.remove("z")  # Some(5)
print(counts, counts["b"], "a" in counts, counts.get("q"), removed)
#> {b: 2, a: 1} 2 true None Some(5)
for k, v in counts.items():
    print(k, v)
#> b 2
#> a 1
var seen: set[int] = set()
seen.add(3)
print(3 in seen, len(seen), seen.remove(3))
#> true 1 true
var grid = [[0] * 3] * 2  # two separate rows: the elements are copied
grid[1][2] = 7
print(grid)
#> [[0, 0, 0], [0, 0, 7]]
```

- **list**: `append`, `extend(other)` (owned: a fresh list,
  `move ys` or `ys.clone()`), `insert(i, v)`, `pop() -> Option`,
  `pop(i) -> Option`, `get(i) -> Option`, `sort()`, `swap(i, j)`,
  `contains(v)`, `clear()`, `map(f)`, `filter(f)`, `fold(init, f)`,
  `clone()`, `xs[i:j]` (a copy), `xs * n`. There is no `remove`,
  `index`, `count`, `reverse`, `copy`: use a comprehension, a loop,
  `clone()`, or `range(len(xs) - 1, -1, -1)` for reverse order.
  `a + b` on lists is an error: `a.extend(b.clone())`. `xs[i]` out of
  range panics.
- `[[0] * 3] * 2` makes independent rows (each element is cloned),
  where Python's rows would be one list twice.
- **dict**: `d[k] = v` or `d.set(k, v)`; `d.get(k) -> Option[V]` (no
  default argument: `.unwrap_or(d)`); `d[k]` panics with `KeyError` when
  absent; `k in d`; `remove(k) -> Option[V]`; `keys()`, `values()`,
  `items()` (lists, in insertion order); `len(d)`. No `setdefault`,
  `pop`, `defaultdict`, `Counter`.
- **set**: `{1, 2}`, `set()`, `set(xs)`; `add`, `remove(v) -> bool`,
  `v in s`, `len`. No `|`, `&`, `union`, `intersection`: loop or use a
  comprehension.
- **tuple**: `t[0]`; unpack with `a, b = t`, in `for a, b in ...` and in
  `match`. Tuples compare lexicographically and hash when their
  elements do: they are the sort keys and composite dict keys
  (`dict[(str, int), int]`). Tuples are **not** `Copy`: storing a named
  tuple moves it (`.clone()` to keep it).
- **Comprehensions**: list `[f(x) for x in xs if p(x)]` and dict
  `{k: v for k, v in d.items()}`, one `for` each (nest them for 2D).
  There is no set comprehension: `set([...])`.
- **Builtins**: `len`, `range(a, b, step)` (also `a..b`),
  `enumerate(xs, 1)`, `zip(xs, ys)`, `sorted(xs, key = f, reverse =
  true)` (stable), `min`, `max` (`key = f`, `default = d`), `sum`,
  `any`, `all`, `abs`, `list(it)`, `set(it)`. There is no `reversed`.
- **Sorting** a list of class instances with `sorted(xs, key = ...)`
  needs the class to be `Clone`: put `@clone` on it.

```pat
counts = {"b": 2, "a": 2, "c": 5}
ranked = sorted(counts.items(), key = lambda kv: (-kv[1], kv[0]))
for word, n in ranked:
    print(f"{word} {n}")
#> c 5
#> a 2
#> b 2
names = sorted(counts.keys(), key = lambda k: (-counts[k], k))
print(" ".join(names), max(counts.values()), sorted([3, 1, 2], reverse = true))
#> c a b 5 [3, 2, 1]
```

## Ownership: what a Python programmer trips on

`int`, `float`, `bool`, `char`, `str` (and `@copy` classes) are `Copy`:
assigning or passing them copies. Everything else (lists, dicts, sets,
tuples, class instances) has one owner.

- `ys = xs` (a list) makes `ys` a read-only **borrow** of `xs`, not a
  second name for a mutable list: mutating `xs` while `ys` is still used
  is an error. Take a copy with `ys = xs.clone()`.
- **Storing moves.** `rows.append(row)`, `d[k] = v`, `Some(v)`,
  `Pair(a, b)`, `return v`: an owned local moves in, and a later use of
  it is "use of moved value". Storing a *part* of something else
  (`out.append(rows[0])`, `return xs[0]` for a list of lists) is "would
  share it": write `.clone()`. Strings and numbers are exempt (`Copy`).
- **Mutating in place through containers works**: `d[k].append(x)`,
  `grid[i][j] = v`, `people[i].age += 1`, `accounts[name].deposit(5)`.
  Binding the element first (`var l = d[k]`, then `l.append(x)`) is an
  error: `l` is a shared borrow.
- **Arguments are evaluated before the call borrows its receiver**:
  `st.append(st[-1])` and `d.set(k, d.get(k).unwrap() + 1)` are fine.
  But an argument that reads a collection keeps reading it until the
  call: `print(st, st.pop())` is an error; pop first, then print.
- **Parameters.** `def f(xs: list[int])` borrows read-only (calling
  `xs.append` there is an error). `def f(xs: var list[int])` may mutate
  the caller's list (the argument must be a `var` binding or a place in
  one, such as `d["k"]`). `def f(x: own Item)` takes ownership (`f(move
  item)`). Return new values owned: build a local and `return` it.
- **Loops.** `for x in xs` borrows each element. `for x in move xs`
  hands each element over (then `out.append(x)` moves without a copy).
- **Methods.** `def m(self)` reads; `def m(var self)` mutates and needs
  a `var` receiver (`var acc = Account(...)`).
- `x, y = y, x` swaps two owned values; `xs[i], xs[j] = xs[j], xs[i]`
  swaps elements.

```pat
var rows: list[list[int]] = []
var row = [1, 2]
rows.append(move row)  # row is gone now
row = [3]  # a var binding may take a new value
rows.append(row.clone())  # row stays usable
rows[0].append(9)
copy = rows[1].clone()
print(rows, row, copy)
#> [[1, 2, 9], [3]] [3] [3]
```

## Option, Result and errors

| Need | pat |
|---|---|
| maybe-absent value | `Option[T]`: `Some(v)`, `None` |
| fallible operation | `Result[T, E]`: `Ok(v)`, `Err(e)` |
| take the value or panic | `.unwrap()`, `.expect("msg")` (both kinds) |
| default | `.unwrap_or(d)` (both kinds: `read_line().unwrap_or("")`) |
| test | `.is_some()`, `.is_none()`, `.is_ok()`, `.is_err()` |
| transform | `.map(f)`, `.and_then(f)`; `Result.map_err(f)` |
| branch | `match r: case Ok(v): ... case Err(e): ...` |
| propagate an `Err` | `r?`: raises the error; the function declares `throws E` |
| an `Option` in a `throws` function | `?` does not apply: `match`, or `is_none()` then `raise` |

There is no `if let`: use `match` (cases `Some(v)` / `None`).

**Two error channels.** *Declared errors* (`IoError`, `ValueError`, or
your class implementing `Error`) are raised with `raise`, listed in the
function's `throws` clause, and caught with `try`/`except`. A `raise`
or `?` whose type the function neither declares nor catches is a
compile error. *Panics* (`IndexError`, `KeyError`, overflow, division by
zero, `unwrap()` on `None`/`Err`, `assert`, `panic("msg")`) cannot be
caught by any `try`: avoid them with `get`, `parse_int`, `checked_*`,
`in`. A function that never returns (it ends in `exit(code)`, `panic` or
an endless loop) is declared `-> Never`: after a call to it no `return`
is needed, and `n = x if ok else fail("...")` has x's type.

```pat
"""Errors: a custom type, raise, try/except, the try-expression."""

class BadField:
    """A field that does not parse.

    field: its text.
    """
    field: str

    @trait(Error)
    def message(self) -> str:
        """The report.

        returns: the description.
        """
        return f"bad field '{self.field}'"

def parse_pair(text: str) -> (int, int) throws BadField, ValueError:
    """Parse `a,b`.

    text: the input.
    returns: the two numbers.
    throws BadField: a number does not parse.
    throws ValueError: not two fields.
    """
    parts = text.split(",")
    if len(parts) != 2:
        raise ValueError(f"expected 2 fields in '{text}'")
    var nums: list[int] = []
    for p in parts:
        match p.trim().parse_int():
            case Some(v):
                nums.append(v)
            case None:
                raise BadField(p)
    return (nums[0], nums[1])

def main():
    """Try three inputs."""
    for text in ["3, 4", "3;4", "x,4"]:
        try:
            a, b = parse_pair(text)
            print(a * b)
        except BadField as e:
            print("bad:", e.message())
        except ValueError as e:
            print("value:", e.message())
    print(try parse_pair("1,x")[0] except -1)
#> 12
#> value: expected 2 fields in '3;4'
#> bad: bad field 'x'
#> -1
```

- An error class is a class with `@trait(Error) def message(self) -> str`.
  `ValueError("text")` is built in; `e.message()` is its text
  (`print(e)` shows `ValueError("text")`).
- `try ... except E as e: ... else: ... finally: ...` as in Python (a
  panic runs the drops and no `finally`);
  bare `except:` catches every declared error.
- `try f() except fallback` is an expression;
  `try f() except ValueError then 0` catches one type.
- A `match` expression's arms are expressions: `raise` and `return`
  belong in a `match` *statement* or an `if`.
- A lambda's `raise` counts against its enclosing function's `throws`,
  and a raising lambda cannot leave that function: pass a named
  function instead.
- `map`, `filter`, `sorted(key=)`, `max(key=)`, and a parameter of type
  `fn(A) -> B`, take a function that raises nothing: write
  `[parse(s) for s in xs]`, which carries the error, catch it in the
  lambda (`lambda s: try parse(s) except 0`), or declare the parameter
  `fn(A) throws ValueError -> B`.

## Classes, enums, traits, generics

```pat
"""A class, an enum, a trait and a generic function."""

trait Priced:
    """Something with a price in cents."""
    def cents(self) -> int

@clone
class Item:
    """A shop item.

    name: its label.
    unit: its unit price in cents.
    qty: how many.
    """
    name: str
    unit: int
    qty: int = 1

    def add(var self, n: int):
        """Add stock.

        n: how many more.
        """
        self.qty += n

    @trait(Priced)
    def cents(self) -> int:
        """The line total.

        returns: unit price times quantity.
        """
        return self.unit * self.qty

    @trait(Display)
    def fmt(self) -> str:
        """How print and f-strings show it.

        returns: `name x qty`.
        """
        return f"{self.name} x{self.qty}"

enum Discount:
    """A price reduction.

    Percent: a percentage off.
    Flat: cents off.
    NoDiscount: none.
    """
    Percent(int)
    Flat(int)
    NoDiscount

def total[T: Priced](xs: list[T], d: Discount) -> int:
    """The total after the discount.

    xs: the priced things.
    d: the discount.
    returns: cents.
    """
    var t = 0
    for x in xs:
        t += x.cents()
    return match d:
        case Percent(p): t - t * p // 100
        case Flat(c): max(t - c, 0)
        case NoDiscount: t

def main():
    """Build a basket."""
    var pen = Item("pen", 150)
    pen.add(2)
    var basket = [pen, Item(name = "pad", unit = 400, qty = 2)]
    basket[1].qty += 1
    print(basket[0], total(basket, Percent(10)), total(basket, NoDiscount))
    for it in sorted(basket, key = lambda it: -it.cents()):
        print(f"{it.name:<4} {it.cents():>5}")
#> pen x3 1485 1650
#> pad   1200
#> pen    450
```

- A class declares typed fields; the constructor takes them by position
  or by name (`Item("pen", 150)`, `Item(name = "pad", unit = 400)`);
  fields with defaults may be omitted. There is no `__init__`, no
  inheritance, no `@classmethod`: a custom constructor is a
  `@staticmethod` without `self`, called `Item.make(...)`, or a
  module-level function `def make_item(...) -> Item` (marked
  `@constructor(Item)` when it sets `private` fields).
- `self.field` reads; assigning a field needs `var self` (or a `var`
  binding outside the class).
- A trait is implemented **inside the class body**: each method marked
  `@trait(Name)`. There is no `impl` block. A trait method declaration
  in the trait has no body.
- A trait's signature may declare `throws E`: a generic function that
  calls it through a bound catches `E` or declares it. An implementation
  raises only what its trait declares to satisfy a bound.
- `@trait(Display) def fmt(self) -> str` sets how `print` and f-strings
  show the value; without it a class prints as `Item(name = pen, ...)`.
- Generics: `def f[T: Bound](x: T)`, several bounds `T: Ord + Clone`.
  There are no trait objects: a list holds one type. For a list of
  different kinds, use an `enum` with payloads.
- Enum variants are used **bare**: `Percent(10)`, `NoDiscount`,
  `case Flat(c):`, never `Discount.Flat(c)`.
- `match` patterns: literals (`case 'A':`, `case "add":`, `case 0:`),
  variants with bindings, tuples (`case (0, y):`), `_`, guards
  (`case Some(n) if n > 3:`). There are no or-patterns (`case 'a' |
  'b'`): write separate cases or an `if`. A bare name in a case binds a
  variable (it does not compare with a constant). A `match` must cover
  every value: end with `case _: pass` when the others do nothing.
- Operators on your class: `@trait(Add) operator +(self, other: T) -> T`,
  `@trait(Eq) operator ==`, `@trait(Ord)` (all four of `< > <= >=`).

## Iterators and generators

A module-level function declared `-> Iterator[T]` that contains `yield`
is a generator. Consume it with `for`, `list(g)`, `sum(g)`, a
comprehension, or `next()` on a `var` binding (`Option[T]`, `None` at
the end). `yield` is a statement (no `yield from`, no `send`).

```pat
"""A generator."""

def evens(limit: int) -> Iterator[int]:
    """The even numbers below a limit.

    limit: the bound, excluded.
    returns: 0, 2, 4, ...
    """
    var n = 0
    while n < limit:
        yield n
        n += 2

def main():
    """Consume it three ways."""
    for e in evens(5):
        print(e)
    print(list(evens(9)), sum(evens(9)))
    var g = evens(100)
    print(g.next(), g.next())
#> 0
#> 2
#> 4
#> [0, 2, 4, 6, 8] 20
#> Some(0) Some(2)
```

A class with `def next(var self) -> Option[T]` is an iterator too:
`for x in it` calls it until `None` (the iterator must be a `var`
binding).

## Projects, tests and tools

- `pat new demo` scaffolds `demo/pat.toml`, `demo/src/main.pat` (the
  entry) and `demo/tests/` (a project of its own that imports the
  package as `from demo.main import hello`).
- In a project: `pat run` (the entry), `pat build [--release]`
  (`target/debug/<name>`), `pat test`, `pat check` (checks every file),
  `pat fmt` (formats every file in place).
- **Tests.** `pat test [files]` runs every module-level `def test_...()`
  (no parameters), each in its own process; an `assert cond, "msg"`
  that fails, a panic or an escaping error fails the test and shows what
  it printed. `@panics("out of bounds")` above a test makes that panic its
  success: one whose message contains the text. It works on a single file too: `pat test sol_test.pat`.
- `patc file.pat --check` type-checks without building;
  `patfmt -w file.pat` formats in place (`patfmt --check` lists the
  unformatted files).
- **Modules.** `import geo` loads `geo.pat` beside the entry
  (`import shapes.circle` loads `shapes/circle.pat`);
  `from geo import area` binds a name.

**Dependencies** go in `pat.toml`: a local directory, or a git
repository whose tag is its version (a minimum: the highest tag the
graph asks for is used).

```toml
[dependencies]
geo = { path = "../geo/src" }
patty = { github = "pat-language/patty", tag = "v0.3.0" }
tools = { git = "git@gitlab.example.com:team/tools.git", rev = "4f1c2ab" }
```

`pat build`, `run`, `test`, `check` and `patc` fetch what is missing
and record the exact commits in `pat.lock`: commit it with the project.
`pat fetch` resolves and fetches without building; `pat update <name>`
raises a dependency's tag to its newest release of the same major
version. `pat audit` shows, per package, the capabilities its code
uses (process, net, fs-read, fs-write, env-read, env-write, pty, gpu,
ffi, unsafe, native) with their `file:line`, offline; `pat audit --diff
old.lock` shows what an update gained, `--deny process,net` fails CI
when a dependency uses one.

## Checker messages and their fixes

| Message (abridged) | Fix |
|---|---|
| `function f has no docstring` / `the module has no docstring` | add a `"""..."""` first line to it |
| `cannot assign to immutable binding x` / `cannot call mutating method append on immutable binding` | declare it `var x = ...` |
| `cannot mutate immutable binding n (a parameter)` | `var n2 = n` in the body, or type the parameter `var T` to change the caller's value |
| `cannot call mutating method ... on a shared borrow of l` | a parameter: type it `var T`; a local bound to a part (`l = d[k]`): call `d[k].append(...)` directly |
| `n is already bound in this function` | name the new binding differently (`n2`, `item`) |
| `use of moved value x` | `.clone()` it where it was stored, or stop using it |
| `storing a part of rows in ... would share it` | store `rows[i].clone()` |
| `cannot mutably borrow xs: it is already borrowed by ys` | the borrow `ys = xs` is still used later: clone, or finish with `ys` first |
| `cannot mutably borrow st: it is already borrowed by a call` | split `print(st, st.pop())` into two statements |
| `char has no attribute or method join` | `" ".join(...)`: double quotes |
| `type mismatch: expected char, found str` | compare a `char` with `'a'`, not `"a"` (or use `str(c)`) |
| `type mismatch: expected int, found float` | the binding started as an int: `var total = 0.0` |
| ``integer `/` truncates: write `float(a) / b` `` | convert one operand: `float(a) / b` (or keep the int with `a // b`) |
| `` `?` on non-Result value of type Option `` | `match`, `.unwrap_or(d)`, or `is_none()` then `raise` |
| `raise can raise E but the function declares throws nothing` | add `throws E` to the function (and `throws E: ...` to its docstring), or wrap in `try` |
| `` `str` has no attribute or method `strip` `` (or `startswith`) | `trim`, `starts_with` |
| `missing argument: split expects 1, got 0` | `[w for w in s.split(" ") if w != ""]` |
| `type P does not satisfy the bound T: Clone` (in `sorted`) | put `@clone` on class `P` |
| `` `type` has no attribute or method `Num` `` | write the variant bare: `Num(4)` |
| `print takes no keyword argument (end=)` | build the line, then print it once |
| `the type of none is none; None is the empty Option` | `-> none` or no return type |
| `function parameters must be annotated` | `def f(x: int)` |
| `method C.m has no self parameter` | a module-level `def m(...)` |
