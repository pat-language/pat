# pat standard library — core API surface

## Prelude (auto-imported into every module)

`print`, `len`, `range`, `type`, `type_desc`, `list`, `dict`, `set`, `Option`, `Some`,
`None`, `Result`, `Ok`, `Err`, `Arc`, `Mutex`, and Python's `abs`, `min`,
`max`, `sum`, `round`, `sorted`, `any`, `all`, `enumerate`, `zip`
(below)

Prelude names never need to be imported: `list(range(3))`, `print(x)`,
`Some(1)` all work with no `import`. Importing a prelude name explicitly is
allowed but redundant (it aliases the prelude name).

- `type(x) -> type` — the runtime type descriptor of `x`, comparable with
  `==` against type names: `type(42) == int`, `type(v) == Vec2`,
  `type(Some(1)) == Option`
- `type_desc(x) -> str` — the static type of `x` as text, with every user
  class and enum it reaches spelled out, for frameworks that read a
  handler's or a model's type (patapi: JSON validation, OpenAPI). The
  first line is the type (`fn(int, User) -> list[User]`,
  `Option[str]`, `Pair[int, str]`); each further line defines one class
  or enum, once, in the order first reached: `class User: id: int,
  name: str` and `enum Shape: Circle(float), Empty`. A field with a
  default ends in ` = ` and the default as JSON when it is a literal
  (`tags: list[str] = []`, `name: str = "x"`, `best: Option[T] = null`, a
  unit enum variant as its name in quotes, `set()` and `list()` as `[]`,
  `dict()` as `{}`), ` = ?` otherwise; a field
  with constraints (spec/types.md, *Type aliases and constraints*) has
  them after its type as a JSON object: `age: int @{"ge":0}`.
  `type_desc(User)` of a (non-generic) class's or enum's name describes
  that type (a framework's `response_model`). Inside a
  generic function or a method with type parameters it gives the
  instance's type: each call gets an instance at its type arguments
  (`app.get("/u/{id}", get_user)` reads `get_user`'s type). `x` is not
  evaluated: the compiler writes the text in place of the call.
- `range(stop) -> range`, `range(start, stop) -> range`,
  `range(start, stop, step) -> range` — a lazy, immutable sequence of
  ints (Python semantics: `step > 0` counts up while `< stop`, `step < 0`
  counts down while `> stop`; `step == 0` panics with a `TypeError`,
  [a fault](types.md#what-try-catches)). `a..b` is
  `range(a, b)`. A range holds its three bounds, whatever its length:
  it iterates (`for`, comprehensions), has `len(r)`, `r[i]` (negative
  from the end), `x in r`, equality and hashing as the sequence it
  denotes (`range(0, 3, 2) == range(0, 4, 2)`), and prints as the call
  that builds it (`range(0, 3)`). A loop takes its values one at a
  time (`for x in range(10**18): break` allocates nothing), and a range
  may hold up to 2^64 - 1 values (`range(-2**63, 2**63 - 1)`): it
  iterates and indexes against that exact count, and its `len()` panics
  with `RuntimeError: integer overflow` when the count exceeds an int,
  as Python's raises. `list(r)` materializes it. A function
  that only iterates takes `Iterable[int]` and is given the range itself;
  one taking `list[int]` is given `list(range(n))`.

- Python's builtins (std.builtins, runtime/std/builtins.pat), called by
  name; a module that defines or imports a function of one of these
  names calls its own. Each form is a call (a builtin is not a value:
  `xs.map(abs)` names a function the program defines).
  - `abs(x)` — a signed number without its sign (`abs(-0.0)` is `0.0`).
  - `min(a, b, ...)`, `max(a, b, ...)` — the smallest / largest of two or
    more values of one `Ord` type, the first on a tie (an `int` and a
    `float` mix as floats: `max(1, 2.5)` is `2.5`, `max(3, 2.5)` is
    `3.0`);
    `min(xs)`, `max(xs)` — of an `Iterable[T]`'s elements (an empty one
    panics: Python's ValueError); `min(xs, default = d)` gives d for an
    empty xs; `min(xs, key = f)` and `min(a, b, key = f)` compare f(x).
  - `sum(xs)`, `sum(xs, start)` — start (T's zero by default) plus the
    elements, added left to right; of `float`s, as Python (3.12 on) adds
    them: a compensated sum (Neumaier's), which carries each addition's
    rounding error to the end, so the result is Python's to the last
    digit (`sum([0.1] * 10)` is `1.0`; a loop of `+=` gives
    `0.9999999999999999`)
  - `round(x) -> int`, `round(x, n) -> float` on a `float`: to the nearest
    integer or n decimals (n < 0: tens, hundreds), a tie to the even
    digit, decided on x's exact value as Python does (`round(2.675, 2)` is
    `2.67`: 2.675 is stored a little under). Rust's `f64::round`, a tie
    away from zero, is std.math's `round_half_away`.
  - `sorted(xs) -> list[T]`, with `key = f` and `reverse = true`: a new
    list, stable in both directions; f is called once per element.
  - `any(xs)`, `all(xs)` on an `Iterable[bool]`, stopping at the first
    element that decides.
  - `enumerate(xs)`, `enumerate(xs, start)` (or `start = n`) — the
    `(index, element)` pairs; `for i, x in enumerate(xs)` counts beside
    the loop, without building them.
  - `zip(xs, ys)`, `zip(xs, ys, zs)` — the tuples of elements at the same
    position, as many as the shortest has: a `list` of tuples.

- Conversions — `int(x)`, `float(x)`, and one per fixed-width type:
  `int8(x)` .. `uint64(x)`, `float32(x)`, `float16(x)`, `bfloat16(x)`,
  from any number (spec/types.md, *Numeric behavior*: checked; a float
  truncates toward zero into an integer type, and one whose truncation
  is outside the type, an infinity or a NaN panics: `int(1e30)`).
  Rust's `as` from a float saturates instead: `saturating_int(x:
  float) -> int` is `x as i64` (truncated toward zero, `1e30` gives
  int's largest, `-inf` its smallest, NaN 0), and `saturating_int8`,
  `saturating_int16`, `saturating_int32`, `saturating_uint8`,
  `saturating_uint16`, `saturating_uint32`, `saturating_uint64` are `as
  i8` .. `as u64` (`saturating_uint8(-3.5)` is 0, `saturating_uint8(300.0)`
  255). A `float32` argument is given as `float(x)`, which is exact.
  Checked against Rust's `as` with `round_half_away` (std.math) on
  8,000 floats in every mode (tests/rust_float_ops.rs).
  With no argument, `int()`, `float()`, `bool()` and `str()` are
  Python's empty values, the same as `T.default()`: `0`, `0.0`, `false`
  and `""`; so are `list()`, `set()` and `dict()`. The fixed-width
  conversions and `char(x)` take exactly one argument (the zero of
  `uint8` is `uint8(0)`), and `int`, `float`, `bool` and `str` at most
  one.
- Wrapping arithmetic on `int` and the integer types — `a.wrapping_add(b)`,
  `a.wrapping_sub(b)`, `a.wrapping_mul(b)`, `a.wrapping_neg()`: the low
  bits of the exact result (the operators panic on overflow).
- `K.wrapping(x) -> K` for `int` and each integer type K: the low bits of
  an integer x of any type, where the conversion `K(x)` panics if x does
  not fit (`uint8.wrapping(300)` is 44, `int8.wrapping(200)` is -56,
  `uint64.wrapping(-1)` the largest `uint64`, `int.wrapping` of it -1).
  It never panics; a float is converted first (`uint8.wrapping(int(f))`).
- `a.rem(b)` on `int` and the integer types: the remainder of the
  truncating `/`, with the dividend's sign (`(-7).rem(2)` is `-1`;
  `-7 % 2` is `1`, the floored remainder). A zero divisor panics.
- Checked arithmetic on `int` and the integer types —
  `a.checked_add(b)`, `a.checked_sub(b)`, `a.checked_mul(b)`,
  `a.checked_div(b)`, `a.checked_mod(b) -> Option[T]`: `Some(a op b)`
  where the operator gives a result, `None` where it would panic
  (overflow, a zero divisor).
- `a.count_ones() -> int` on `int` and the integer types: the bits set,
  among the type's width (`int8(-1).count_ones()` is 8).
- `a.trailing_zeros() -> int`, `a.leading_zeros() -> int` on `int` and
  the integer types: the zero bits below the lowest bit set, above the
  highest, among the type's width (`uint8(1).leading_zeros()` is 7; for
  zero, the width).
- `a.rotate_left(n: int) -> T`, `a.rotate_right(n: int) -> T` on `int`
  and the integer types: the bits of the type's width rotated by `n`
  places, those shifted out coming back in at the other end (Rust's
  names; `uint32(0x80000001).rotate_left(1)` is 3,
  `int8(-128).rotate_left(1)` is 1). The count is taken modulo the
  width, so any count is valid and a negative one turns the other way
  (`x.rotate_left(-1)` is `x.rotate_right(1)`). The compiled modes use
  the processor's rotation; a `simd` of integers has them lane by lane.
- `a.swap_bytes() -> T` on `int` and the integer types: the bytes in the
  other order (`uint16(0x1234).swap_bytes()` is `0x3412`; an `int8` and a
  `uint8` are unchanged), to read a big-endian field on a little-endian
  machine. One instruction in the compiled modes; a `simd` of integers
  has it lane by lane.
- `a.mul_high(b) -> T` on `int` and the integer types: the high half of
  the exact product at twice the type's width (signed for a signed type);
  `a.wrapping_mul(b)` is the low half, so the two give the full product
  of two 64-bit words (the square of `0xffffffffffffffff`: high
  `0xfffffffffffffffe`, low `1`). `x.mul_high(n)` of a random
  `uint64` x maps it into `[0, n)` (Lemire's method). One multiply-high
  instruction in the compiled modes.
- `x.to_bits()` on `float` and the float types: the IEEE 754 encoding,
  as the unsigned type of the same width — a `uint64` for a `float`, a
  `uint32` for a `float32`, a `uint16` for a `float16` or a `bfloat16`
  (Rust's `f64::to_bits`; `(1.0).to_bits()` is `0x3ff0000000000000`).
  `float_from_bits(u: uint64) -> float`, `float32_from_bits(u: uint32) ->
  float32`, `float16_from_bits(u: uint16) -> float16` and
  `bfloat16_from_bits(u: uint16) -> bfloat16` give the float of an
  encoding. Every encoding comes back unchanged, in every mode: a NaN
  keeps its sign and its payload, through variables, calls, fields and
  collections. Arithmetic and the conversions between float types
  follow the processor: a signaling NaN comes out of them quiet (the top
  bit of its payload set). A `float32` signaling NaN stored in a list, a
  dict or an ndarray also comes back quiet in the compiled modes, whose
  packed storage converts it (the interpreter keeps it signaling); a
  quiet NaN's payload is kept there too.
- `embed_str("path") -> str`, `embed_bytes("path") -> list[uint8]` — a
  file's contents, read when the program is compiled (when it is loaded,
  for the interpreter) and carried by the program: a logo, a page, a
  default configuration in a single executable. The path is a string
  literal, relative to the directory of the source file that calls (a
  module's own); `embed_str` takes UTF-8 text. The file is one of the
  program's own: within the nearest directory up from the calling
  source that holds a `pat.toml` (its project, or a dependency's own),
  or, without one, within the entry file's directory (the calling
  source's own directory when it lies elsewhere), links resolved. A
  missing file, a file outside that directory (`"../secret"`,
  `"/etc/passwd"`), a path that is not a literal, or `embed_str` of
  bytes that are not UTF-8 is a compile error: compiling a program
  reads none of the machine's other files (a playground builds a
  visitor's program this way). A module's own definition of the name
  keeps its meaning there.

## Conventions across the library

Read these first; every module follows them.

- **Errors.** A function declared `throws E` raises `E` itself: call it
  plainly (`var df = read_df(path)`) and declare `throws E` in the
  caller, or catch it with `try` / `except`. `?` applies to a `Result`
  (what `open`, `read_csv` and `regex` return): it unwraps `Ok` and
  raises `Err`.
- **Lookups that can miss return an `Option`**: `list.get`, `dict.get`,
  `str.parse_int`, `Regex.find`, `DataFrame.column`, a channel's `recv`.
  Take the value with `.unwrap()` or `.expect("...")` (a fault on
  `None`), `.unwrap_or(default)`, or `match`. `?` is for Results only, so
  `df.column("a")?` is a compile error: write `df.column("a").unwrap()`.
- **Ownership.** A parameter typed `own T` moves its argument in; the
  caller's variable ends there. A builder that hands out a fresh value to
  fill gives it to the caller, and a second call moves it in:
  `fig.add_axes()` / `fig.subplots(r, c)` create axes, you draw on them,
  then `fig.attach(ax)` puts each in the figure. Matplotlib's
  `add_axes` attaches at once; pat's does not, and `savefig` raises
  `ValueError` on a figure with no axes attached.
- **Where the full signatures are.** Each module's source,
  `runtime/std/<module>.pat`, has a docstring on every public function
  and class: parameters, result, errors. Names starting with `__` belong
  to the compiler and the backends.

## std.args

- `argv() -> list[str]` — the process arguments (excluding the program name)
- `getopt(args: list[str], valued: str) -> (set[str], dict[str, str], list[str]) throws ValueError`
  — split a command line as glibc's getopt does: options anywhere, short
  letters grouped (`-2s13`), a valued option's argument joined (`-s13`)
  or the next argument, `--` ends the options, `-` alone is a file,
  `--name` a long flag, `--name=v` its value when `name` is in `valued`.
  Returns the flags met (by name), the valued options' arguments (by
  name) and the other arguments, in order. A valued option left without
  an argument, or `--name=v` on a flag, raises `ValueError`.

## std.math

Functions of `float` (an integer argument is converted explicitly:
`sqrt(2.0)`, `sqrt(float(n))`):

- `sqrt`, `cbrt`, `exp`, `expm1(x)` (exp(x) - 1), `log` (natural), `log2`,
  `log10`, `log1p(x)` (log(1 + x))
- `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2(y, x)`, `sinh`,
  `cosh`, `tanh`, `hypot(x, y)`
- `erf`, `erfc(x)` (1 - erf(x), without the cancellation: `erfc(10.0)`
  is `2.088487583762545e-45`) — the error function and its complement
  (Python's `math.erf`, `math.erfc`)
- `erfinv(x)`, `erfcinv(q)` — their inverses (scipy.special's):
  `erfinv(0.5)` is `0.4769362762044699`; ±inf at ±1 (erfcinv: inf at 0,
  -inf at 2), NaN outside [-1, 1] (erfcinv: [0, 2]). `erfcinv(q)` keeps
  the tail's precision where `erfinv(1.0 - q)` cannot: `erfcinv(1e-300)`
  is `26.209469960516124`
- `ndtr(z)`, `ndtri(p)` — the standard normal's distribution function Φ
  and its quantile Φ⁻¹ (scipy.special's names): `ndtri(0.975)` is
  `1.9599639845400538`, `ndtr(-10.0)` is `7.619853024160525e-24`;
  `ndtri(0.0)` is `-inf`, `ndtri(1.0)` `inf`, NaN outside [0, 1]. `0.5 *
  erfc(-z / sqrt(2.0))` rounds twice before erfc (up to 2 z^2 ulps off in
  the lower tail); `ndtr` does not
- `normal_cdf(x, mean = 0.0, sd = 1.0)`, `normal_quantile(p, mean = 0.0,
  sd = 1.0)`, `normal_pdf(x, mean = 0.0, sd = 1.0)` — the normal
  distribution of a mean and a standard deviation (scipy.stats.norm's
  cdf, ppf, pdf): `ndtr((x - mean) / sd)`, `mean + sd * ndtri(p)` (one
  rounding, fma) and the density (within a few ulps, z^2 carried exactly
  into the exponential: not correctly rounded); NaN unless `sd > 0`
  (runtime/std/math.pat). With the default mean and sd, `normal_cdf` and
  `normal_quantile` are `ndtr` and `ndtri`, correctly rounded
- `floor`, `ceil`, `trunc` — a `float`, like C's and Rust's (`int(x)`
  converts; a float may be beyond `int`)
- `round_half_away(x) -> float` — the nearest integer, a tie away from
  zero: Rust's `f64::round` and C's `round` (`round_half_away(2.5)` is
  `3.0`, `round_half_away(-0.5)` is `-1.0`, `round_half_away(-0.4)` is
  `-0.0`; the prelude's `round` ties to even). The tie is decided on `x -
  trunc(x)`, which is exact: 0.49999999999999994 rounds to 0, where
  `floor(x + 0.5)` gives 1. With `saturating_int` it is Rust's `x.round()
  as i64` (runtime/std/math.pat)
- `fabs` — the absolute value of a float (Python's `math.fabs`)
- `fma(a, b, c)` — a * b + c rounded once (Python's `math.fma`)
- `isnan`, `isinf`, `isfinite` — `bool`
- the constants `pi`, `e`, `tau`, `inf`, `nan`

Every function returns the correctly rounded result: the exact value
rounded to the nearest float, ties to even, the same bits on every system
and in every mode (the interpreter, the JIT, compiled builds, wasm) and
where the compiler sees a constant argument; so does float `**`
(spec/types.md). `sqrt`, `floor`, `ceil`, `trunc`,
`fabs` and `fma` are exact operations; `erfinv`, `erfcinv`, `ndtr` and
`ndtri` are runtime/c/erfinv.c's (CORE-MATH has none of them; below); the
others are CORE-MATH's (runtime/vendor/core-math, MIT license), one C
function each, linked into pat and into every compiled program. The special values are IEEE 754's
(C's Annex F): `log(0.0)` is `-inf`, the log of a negative number or of
NaN is NaN, `exp(-inf)` is `0.0`, `asin(2.0)` is NaN, a result beyond the
largest float is `inf`, one below half the smallest subnormal is `0.0`.

`erfinv`, `erfcinv`, `ndtr` and `ndtri` are built on CORE-MATH's
double-double evaluations of erf, erfc and exp(-x^2) (its erfc.c,
included): a double-double approximation within a bound of the exact
value (for the inverses, Newton's step to second order from a double
near the root), returned rounded when the rounding test proves the
rounding — the approximation minus and plus the bound round to the same
float. The fast level's bounds are CORE-MATH's proven ones (erf 2^-68.9,
erfc's, the asymptotic erfc's 2^-67.1), but for exp(-x^2) beyond x^2 =
2.92, CORE-MATH's 104-bit exp_accurate, taken within 2^-74. When the
test fails (one input in 20,000 to 50,000 for the inverses, one in 700
for `ndtr`), an accurate level on CORE-MATH's accurate paths, whose
relative error is taken as 2^-100 (their design target is 2^-104;
CORE-MATH states no bound for them). Should that test fail too, the
result is the accurate approximation rounded: no input is known where it
does (none among 8 million random inputs, binary64 and binary32, all
checked against MPFR with 0 misrounded: tools/math_refs/normal.c,
tests/math_correctly_rounded.rs). So the claim is: correctly rounded
wherever a rounding test decides, which it did on every input tried; not
proven for every input (no worst-case search exists for these
functions). `erfinv(x)` for |x| < 2^-60 is sqrt(pi)/2 x (1 + pi/12 x^2)
with a triple-double constant, under the same test.

Of an `ndarray[float32]`, each element's result is correctly rounded to
float32 (CORE-MATH's binary32 function; the float result rounded again to
float32 is not, on a few of the 2^32 inputs: 5 for `log`, 9 for `log1p`).
A `@kernel`'s functions are the device's (WGSL's builtins, at float32),
not correctly rounded.

Like every stdlib name they are prelude names (`from std.math import
sqrt` is allowed and redundant); a program's own definition of the name
(a function, a variable, an `extern`) takes precedence.

## std.time

- `perf_counter() -> float` — seconds of a monotonic clock (Python's
  `time.perf_counter`): the start is unspecified, only differences mean
  something; for timing (`start = perf_counter()` ... `perf_counter() -
  start`). Not affected by changes of the system clock.
- `time_ns() -> int` — nanoseconds since 1970-01-01T00:00 UTC, the
  wall clock (Python's `time.time_ns`).
- `local_utc_offset(t: int) -> int` — the local time zone's UTC offset
  in seconds east at the POSIX time `t` (the C library's `localtime_r`;
  0 on the wasm target and `aarch64-edios`). std.datetime's local times use
  it.

## std.io

- `print(args...)` — each argument must implement `Display`; space-separated,
  newline-terminated. Python's `end=` and `sep=` are compile errors: a
  print writes one whole line (build the text first, or write it through
  a `File`). When standard output refuses what was printed (its reader has
  left, the disk is full), the program ends with status 1 and `error:
  print: Broken pipe (os error 32)` on stderr, at that print or at the
  next moment the buffer is written, the program's end included. In a
  shell's `program | head`, a compiled program is ended by the system's
  `SIGPIPE` first, silently. A program started without a standard output
  goes on. In a library (`patc --lib`), a refused print is dropped:
  standard output is the host program's
- `eprint(args...)` — like `print`, to stderr (stdout is flushed first,
  so the two streams interleave in program order). Standard error is
  unbuffered in every mode, the interpreter's included: each line is
  written when `eprint` returns, and a program killed afterwards has
  shown it
- `flush()` — what `print` wrote reaches standard output now (Python's
  `sys.stdout.flush()`). Standard output is line-buffered on a terminal
  and buffered in blocks written to a pipe or a file, in every mode: a
  program that prints a line and then waits (a server announcing it is
  ready, one answering a request on its stdin) flushes after printing.
  `eprint`, `read_line` and the program's end flush it too; a program
  killed loses the block not yet written, as in Python
- `read_line() -> Result[str, IoError]` — read one line from stdin
  (without the newline; the empty string at end of input)
- `stdin() -> File` — standard input as a [`File`](#stdfs) (Python's
  `sys.stdin`): `for line in stdin()` reads each line as it arrives,
  empty lines included, and ends at the end of input, where a loop on
  `read_line` cannot tell an empty line from the end. It reads the
  buffer `read_line` reads, so the two mix; its `close()` closes
  standard input, and dropping it does not. Several tasks may read it at
  once, by `read_line` or through a `stdin()` each: a line goes whole to
  one of them, what `lines()`, `read()` or `read_bytes(n)` takes to the
  task that called it, and each task finds the end. While one waits for a
  line, the other tasks that read standard input wait for it, and the rest
  of the program goes on. A read that fails is
  `read_line`'s `Err` (`read stdin: Input/output error (os error 5)`) and
  a panic in the loop, as [a `File`'s](#stdfs)
- `exit(code: int) -> Never` — end the program at once with that exit status,
  from any function: stdout, stderr and open files are flushed first; no
  `finally` block and no drop runs (C's `exit`, Python's `os._exit`
  after a flush). Ending normally, a program's status is `main`'s `int`
  result (a `main() -> int throws E` included; 0 for a `main` without
  one, 1 for an uncaught error or a panic), and its output is flushed as
  well

## std.collections

### `list[T]`

- `list(it)` — a list of the elements of one iterable (a list, set,
  dict's keys, string's chars, tuple, range, file's lines): `list(range(3))`
  is `[0, 1, 2]`, `list("ab")` is `['a', 'b']`, `list(xs)` a copy of
  `xs` (its elements are copied too: nothing is shared with `xs`); `list()` is empty (`var xs: list[int] = []` pins the element
  type). Several arguments are an error: a list of given values is the
  literal `[a, b, c]`.
- `append(var self, v: T)`
- `extend(var self, other: list[T])` — appends `other`'s elements in
  order; it stores them as `append` does, so `other` is owned: `move
  ys` (or a fresh list, or `ys.clone()` for copies)
- `len(self) -> int` (also the free function `len(x)` via the `Len` trait)
- `get(self, i: int) -> Option[T]` — a copy of the element
- `pop(var self) -> Option[T]` — removes the last element and returns it
- `pop(var self, i: int) -> Option[T]` — removes the element at `i`
  (negative counts from the end) and returns it; `None` when `i` is out
  of range. The elements after it move down one place
- `insert(var self, i: int, v: T)` — `v` before position `i`, as
  Python's: a negative `i` counts from the end, then `i` is clamped to
  `[0, len]` (`xs.insert(100, v)` appends, `xs.insert(-100, v)`
  prepends). The list owns `v`, as with `append`
- `reserve(var self, n: int)` — room for `n` more elements: appending
  them reallocates nothing (a capacity, not a length; `n <= 0` does
  nothing)
- `clear(var self)` — removes every element; the capacity stays
- `swap(var self, i: int, j: int)` — exchanges two elements in place
  (negative indices count from the end)
- `sort(var self)` — in place, ascending by `<`, stable (requires
  `T: Ord`: the numbers, `str`, `char`, a type implementing `Ord`). A
  list of floats sorts in a total order: the numbers ascending, `-inf`
  first and `inf` last, then every NaN; elements that compare equal
  (`0.0` and `-0.0`, two NaNs) keep their order.
- `contains(self, v: T) -> bool` (requires `T: Eq`)
- `iter(self) -> Iterator[T]`
- `map[U](self, f) -> list[U]`
- `filter(self, f) -> list[T]`
- `fold[U](self, init: U, f) -> U`
- `a[i]` read (panics with `IndexError` if out of bounds,
  [a fault](types.md#what-try-catches): `get` is the value channel); `a[i] = v` write
- `a[i:j]` slice → `list[T]` (copies of the elements), with Python's
  bounds: a negative bound counts from the end (`len(a) + i`), each
  bound is then clamped to `[0, len(a)]`, a left-out one is the start or
  the end, and the slice is empty when `i` is not before `j`
  (`[0, 1, 2, 3][-2:]` is `[2, 3]`, `[0, 1, 2][2:1]` is `[]`)
- `xs * n -> list[T]`, `n * xs` — a new list of `xs`'s elements, `n`
  times over in order (`[-1] * 3` is `[-1, -1, -1]`); empty when `n <=
  0`, as Python's. `xs *= n` binds `xs` to that list. The new list
  holds copies of the elements, as a slice does: `T` is `Clone` (a
  `Copy` element is itself, any other is cloned), so `[[0] * 3] * 2` is
  two rows of their own, where Python's rows would be one list twice. A
  repetition of a list whose element is not `Clone` is a compile error.
- `a + b` on two lists is a compile error, where Python concatenates:
  `a.extend(move b)` moves b's elements onto `a`, and `a.extend(b.clone())`
  appends copies (a `+` would copy every element of both, unseen)

### `dict[K, V]`

- `dict()` constructor (`var d: dict[str, int] = {}` when empty); `{"k": v}` literal
- `K` must be `Hash + Eq` (the checker rejects unhashable key types)
- `set(var self, k: K, v: V)`
- `get(self, k: K) -> Option[V]` — a copy of the value
- `contains(self, k: K) -> bool`
- `keys(self) -> list[K]`, `values(self) -> list[V]` (copies of the values)
- `items(self) -> list[tuple[K, V]]` (copies of the values)
- `len(self) -> int`
- `remove(var self, k: K) -> Option[V]` — takes the pair of key `k` out
  and returns its value (`None` when `k` is absent); the stored key is
  dropped, and the other pairs keep their order (a key set again goes
  last). Linear in the pairs after the removed one.
- `clear(var self)` — removes every pair, dropping them in insertion
  order (each key, then its value)
- Iteration, `keys`, `values` and `items` follow the insertion order.
- `d[k]` read (panics with `KeyError` if missing,
  [a fault](types.md#what-try-catches): `get` is the value channel); `d[k] = v` write

### `set[T]`

- `{1, 2}` literal; `set(it)` — a set of the elements of one iterable;
  `set()` is empty (`var s: set[int] = set()`). A literal and `set(it)`
  keep the first of equal elements and drop the others: `{7, 8, 7}` and
  `set([7, 8, 7])` are `{7, 8}`.
- `add(var self, v: T)`
- `contains(self, v: T) -> bool`
- `len(self) -> int`
- `remove(var self, v: T) -> bool` — takes `v` out, true when it was
  there; the other elements keep their order. Linear in the elements
  after the removed one.
- `clear(var self)` — removes every element, dropping them in order

## std.str (type `str`)

- `len(s) -> int`
- `s + t -> str`; `s == t -> bool`
- `s * n -> str`, `n * s` — `s` repeated `n` times (`"ab" * 3` is
  `"ababab"`); empty when `n <= 0`, as Python's
- `slice(self, i: int, j: int) -> str`; `s[i:j]` — the code points
  from `i` to `j`, bounds as a list slice's (`"hello"[-3:]` is `"llo"`)
- `split(self, sep: str) -> list[str]` — the texts between the
  occurrences of `sep`, empty ones kept (`" a".split(" ")` is
  `["", "a"]`). The separator is required: Python's `s.split()`, which
  splits at runs of whitespace, is a compile error here; write
  `[w for w in s.split(" ") if w != ""]`
- `join(self, parts: list[str]) -> str` — the parts in order, `self`
  between two (`", ".join(["a", "b"])` is `"a, b"`)
- `contains(self, sub: str) -> bool`, `starts_with`, `ends_with`;
  `sub in s` is `s.contains(sub)`, and `c in s` of a `char` is true when
  `s` holds the character (`ch in "0123456789"`)
- `trim(self) -> str`, `trim_start(self) -> str`, `trim_end(self) -> str`
  — without the leading and trailing blanks, the leading ones, the
  trailing ones; a blank is a space, a tab, a newline or a carriage
  return (Python's `strip()`, `lstrip()`, `rstrip()` also remove the
  other Unicode whitespace, `\f` and `\v` among them; these keep them).
  Python's names (`strip`, `lstrip`, `rstrip`, `startswith`,
  `endswith`) are compile errors whose help names pat's method
- `lower(self) -> str`, `upper(self) -> str` — the ASCII letters in the
  other case, every other character as it is. Python's `lower()` also
  maps letters beyond ASCII (`"É".lower()` is `"é"`); here `"É"` stays
  `"É"`, the same in every mode
- `isdigit(self) -> bool`, `isalpha`, `isalnum`, `isspace`, `isupper`,
  `islower` — Python's, of ASCII: true when the string is not empty and
  every character is a digit `0`-`9`, an ASCII letter, either, ASCII
  whitespace (space, `\t`, `\n`, `\r`, `\x0b`, `\x0c`, `\x1c` to
  `\x1f`); `isupper` (`islower`): at least one ASCII letter, none of
  them lower-case (upper-case). `isdecimal` and `isnumeric` are
  `isdigit`. A character beyond ASCII is in no class, as `lower()`
  leaves it: Python's methods are Unicode's (`"é".isalpha()` and
  `"٣".isdigit()` are true there, false here; `"É".isupper()` is true
  there, false here), the same in every mode
- `replace(self, old: str, new: str) -> str` — every occurrence of
  `old`, leftmost first and not overlapping, as `new` (Python's: an
  empty `old` puts `new` before each character and at the end,
  `"ab".replace("", "-")` is `"-a-b-"`)
- `parse_float(self) -> Option[float]` — the float the text spells, as
  Python's `float(s)` reads it (blanks around; `inf`, `infinity`, `nan`
  in any case), `None` where Python raises `ValueError`;
  `parse_int(self) -> Option[int]` — `[+-]digits` (blanks around),
  `None` otherwise or beyond the 64-bit range. `float(s)` and `int(s)`
  on a valid text give the same numbers and panic on any other. A float
  in a byte range, without a string: std.ptr's `p.parse_float(i, j)`
- `reversed(self) -> str` — the code points in reverse order
  (`"héllo".reversed()` is `"olléh"`)
- Bytes: a string is UTF-8, and these operations count its bytes
  without decoding characters (a scan of ASCII text such as FASTA or
  FASTQ, where a byte offset is also a code-point index):
  - `byte_len(self) -> int` — the length in bytes
  - `byte(self, i: int) -> uint8` — the byte at offset `i` (from the end
    when negative; out of bounds panics with `IndexError`, [a
    fault](types.md#what-try-catches))
  - `find(self, sub: str) -> int` — the byte offset of the first
    occurrence of `sub`, `-1` when there is none; `find("")` is 0
  - `find_from(self, sub: str, start: int) -> int` — the same, at or
    after byte offset `start` (a negative one is 0)
  - `byte_slice(self, i: int, j: int) -> str` — the bytes between two
    offsets, bounds as `slice` takes them; an offset inside a
    character's sequence panics with `IndexError`

  - `text_ptr(self) -> ptr[uint8]` — the string's bytes in place
    (`byte_len()` of them), for a loop over them at memory speed inside
    `unsafe`: read-only (a string is immutable), valid while the string
    lives

  `find` returns a byte offset, where `s[i]`, `len` and `slice` count
  code points: on text beyond ASCII, give its result to `byte_slice`
  and `byte`, not to `slice`.
- f-strings: `f"{x}"` requires `x: Display`; `f"{x:spec}"` formats by a
  spec of Python's mini-language,
  `[[fill]align][sign][#][0][width][,|_][.precision][type]`:
  `{x:.2f}`, `{n:>8,}`, `{n:#x}`, `{s:^10}`, `{r:.1%}`, `{x:.3e}`,
  `{x:g}`. Types: `s` (a string), `d b o x X c` (an int), `e E f F g G %`
  (a float, or an int converted); none: the value's own (a float with a
  precision and no type is Python's `g` keeping a `.0`). `c` writes the
  int's character (0 to 0x10FFFF, not a surrogate), aligned as a number;
  with a sign, `#` or a grouping it is a ValueError, as Python's. Numbers align
  right, the rest left; `0` pads a number after the sign, with the
  grouping when there is one (`{1234:09,}` is `0,001,234`). With an
  alignment, `0` makes zeros the fill unless a fill is written
  (`{42:<05}` is `42000`, `{42:x<05}` is `42xxx`); a string padded by `0`
  stays left (`{"ab":05}` is `ab000`). A sign written, `-` included, is a
  ValueError with a string and with `c`, as Python's. The digits are the exact
  value's, correctly rounded (`{0.125:.2f}` is `0.12`, as Python). A
  width and a precision are at most 2,147,483,647 (Python's bound on a
  precision; a larger one is `width too big` or `precision too big`).
  The spec is checked at compile time; nested specs (`{x:{w}}`) are not
  supported.
- `format(x, spec: str) -> str` — the same at run time (a spec that does
  not apply to the value panics, `ValueError: Unknown format code 'd'
  for a float`); any value formats with `s` or no type, by its display
- Rust's texts of a `float` (runtime/std/floatfmt.pat), for files a
  Rust program reads or writes: the same shortest round-trip digits as
  `str(x)`, placed as Rust places them, and NaN written `NaN`:
  - `rust_display(x) -> str` — `format!("{}", x)`: never an exponent
    (`3`, `-0`, `0.00001`, `1e300` in its 301 digits, `5e-324` as `0.`,
    323 zeros and `5`)
  - `rust_exp(x) -> str` — `format!("{:e}", x)`: always one (`1e-5`,
    `1.5e16`, `2.25713713e2`, `0e0`)
  - `rust_debug(x) -> str` — `format!("{:?}", x)`: positional with at
    least one decimal from 1e-4 to below 1e16 and for zero (`3.0`,
    `0.0001`, `-0.0`), `rust_exp`'s text outside (`1e-5`, `1e16`), where
    `str` writes `1e-05` and `1e+16`

  The infinities are `inf` and `-inf` in all three. Where a float lies
  exactly halfway between two shortest decimals, Rust writes the upper
  one and `str` (Python's `repr`) the even one (2^-25:
  `2.9802322387695313e-8`, `str` `2.9802322387695312e-08`; one float in
  about two hundred among the products of a 53-bit integer and a small
  power of two); these functions write Rust's. Checked against Rust's
  own formatting on nearly 20,000 floats in every mode
  (tests/float_text.rs, rust_float_texts_match_rust).

## std.char (type `char`)

- Literal: `'a'` (single-quoted, exactly one character)
- `c + d -> str` (concatenation); `c == d -> bool`, `c < d -> bool`
- `char(x)` constructor: `char` → `char`, `str` of length 1 → `char`,
  `int` → `char` (code point)
- `str(c)` converts a `char` to a 1-char `str`
- `s[i]` on a `str` yields a `char`
- `c in s` — whether the `str` `s` holds `c`
- `isdigit(self) -> bool`, `isalpha`, `isalnum`, `isspace`, `isupper`,
  `islower`, `isdecimal`, `isnumeric` — the `str` methods' (above) of
  the one character, ASCII's: `'7'.isdigit()`, `'É'.isupper()` is false.
  The other `str` methods are not a char's: `str(c).lower()`

## std.option — `Option[T] = Some(T) | None`

- `is_some(self) -> bool`, `is_none(self) -> bool`
- `unwrap(self) -> T` (panics on `None` with `RuntimeError: called
  unwrap() on None`, [a fault](types.md#what-try-catches)), `expect(self, msg: str)
  -> T` (panics with `RuntimeError: <msg>`)
- `unwrap_or(self, default: T) -> T`
- `take(var self) -> Option[T]` — the value moved out, `None` left in
  its place (a local, a field, a list element: `ring[i].take()`); it is
  a statement's own evaluation: in a branch of a conditional
  expression or an `and`/`or` operand it is a compile error
- `map[U](self, f) -> Option[U]`
- `and_then[U](self, f) -> Option[U]`
- `or_else(self, f) -> Option[T]`

## std.result — `Result[T, E] = Ok(T) | Err(E)`

- `is_ok(self) -> bool`, `is_err(self) -> bool`
- `unwrap(self) -> T` — on `Err(e)`, panics with `RuntimeError: called
  unwrap() on Err: <e's report>` ([a fault](types.md#what-try-catches): the error leaves the declared
  channel, no `try` catches it; `?` keeps it declared); `expect(self,
  msg) -> T` — on `Err(e)`, panics with `RuntimeError: <msg>: <e's
  report>` (the report is what an uncaught error prints, `E: message`)
- `unwrap_or(self, default: T) -> T` — the `Ok` value, else `default`
  (`read_line().unwrap_or("")`)
- `map[U](self, f) -> Result[U, E]`
- `map_err[F](self, f) -> Result[T, F]`
- `and_then[U](self, f) -> Result[U, E]`
- `?` — early-return on `Err`, converting via `From`

## Generators — `Iterator[T]`

A generator is what a call of a function declared `-> Iterator[T]` that
yields returns ([types.md, Generators](types.md#generators)). Its
methods take a `var` receiver:

- `next(var self) -> Option[T]` — run the body to its next `yield v`:
  `Some(v)`; `None` once it has ended
- `throw(var self, e) -> Option[T]` — raise the error `e` at the `yield`
  the generator waits at; the next item, `None` if the body ends there,
  or the error that leaves it (raised by `throw`). On a generator not
  started, or ended, `e` is raised at once.
- `close(var self)` — raise `GeneratorExit` at the `yield` it waits at
  (its `finally` blocks run); the other error that leaves the body is
  raised by `close`, a `yield` instead is a fault (`RuntimeError:
  generator ignored GeneratorExit`); nothing on a generator not started
  or ended
- A generator prints as `<generator>`.

## std.sync

- `Arc[T]`: `Arc(x)` constructor; `.clone()` bumps the refcount; derefs to `T`
- `Rc[T]`: same, single-threaded
- `Mutex[T]`: `Mutex(x)`; `lock(self) -> MutexGuard[T]` (blocks until
  acquired); the guard derefs to `T`, mutably
- `RwLock[T]`: `read(self) -> RwLockReadGuard[T]`,
  `write(self) -> RwLockWriteGuard[T]`
- `lock`/`read`/`write` take a shared receiver: interior mutability is the
  lock's job, so a `Mutex` shared through an `Arc` can be locked.
- Deref: an `Arc`/`Rc` or a guard sees the inner value's methods, fields,
  indexing, `len`, iteration, equality and display. A mutating method or
  assignment through a guard needs a `MutexGuard` or an
  `RwLockWriteGuard` (the guard binding must be `var`); through an
  `Arc`/`Rc` or a read guard it is a compile error (`cannot call mutating
  method ... through Arc[...]`).
- Guards of plain values: `get(self) -> T` reads a copy, `set(var self,
  v: T)` replaces the value (not on a read guard).
- A guard unlocks when dropped (scope end, `del`, the end of a `with`
  block). Display: an `Arc`/guard shows the inner value; a lock shows
  `Mutex(<value>)` / `RwLock(<value>)`.
- Poisoning: spec/ownership.md §8.
- `Channel[T]`: `Channel(capacity)` — a queue between tasks, `T: Send`
  (checked where an item is sent or received). A channel is shared by
  its handles: `.clone()` gives another handle to the same queue, and a
  task spawned on a handle shares it (the usual task borrow,
  spec/ownership.md §10). The capacity bounds the items queued;
  `Channel(0)` has no bound; a negative capacity panics (`RuntimeError:
  Channel: the capacity must be at least 0`). Every method takes a
  shared receiver.
  - `send(self, x: own T)` — queues `x`, blocking while the channel is
    full; `x` is stored, as by `append` (an owned value moves in).
    Sending on a closed channel panics (`RuntimeError: send on a closed
    channel`).
  - `recv(self) -> Option[T]` — the oldest item, blocking while the
    channel is empty and open; `None` once it is closed and drained.
  - `try_recv(self) -> Option[T]` — the oldest item, `None` when none
    is queued.
  - `close(self)` — no more sends; the receivers drain what is queued,
    then get `None`. Closing twice changes nothing.
  - `len(self) -> int` — the items queued.
  - Items leave in the order they were queued. The items still queued
    when the last handle goes are dropped with the channel.
  - A thread blocked in `send` or `recv` waits as a joining thread
    does (std.task): the queued tasks run on other threads meanwhile,
    so workers blocked on an empty channel never starve the task that
    fills it.
  - The use: workers that keep their state across the batches they
    pull, and a collector that puts the results back in order —

    ```pat
    def worker(jobs: Channel[GpuBatch], done: Channel[Hits]):
        """Align every batch pulled from `jobs`, one `Work` for all of them.

        jobs: the batches.
        done: their hits, each sent as it is done.
        """
        var w = Work()
        while true:
            match jobs.recv():
                case Some(b):
                    done.send(align(w, b))
                case None:
                    return

    def main():
        """Feed the workers, then collect."""
        var jobs: Channel[GpuBatch] = Channel(2 * N)
        var done: Channel[Hits] = Channel(0)
        var ts: list[Task[none]] = []
        for i in range(N):
            ts.append(spawn worker(jobs, done))
        for b in batches():
            jobs.send(b)
        jobs.close()
        for t in move ts:
            t.join()
        done.close()
        emit_in_order(done)
    ```
- `Atomic`: `Atomic(x)` — an `int` shared between tasks, every
  operation sequentially consistent; `.clone()` shares it. `load(self)
  -> int`; `store(self, v: int)`; `add(self, d: int) -> int`, the value
  before the addition (an addition that overflows panics as `+` does,
  the value unchanged); `compare_exchange(self, expected: int, new:
  int) -> bool`, which stores `new` and gives true when the value was
  `expected`.
- Display: `Channel(n)` with `n` the items queued; `Atomic(v)`.

## std.fs

Text read from outside the program is decoded as UTF-8 with each
ill-formed sequence replaced by U+FFFD, one for each maximal part of a
well-formed sequence (Python's `errors="replace"`), in every mode: a
`File`'s reads (`read_line`, `next`, `lines`, `read`; a process's
output and standard input among them), std.gzip and std.bgzf (`Tabix.fetch`
too), `csv_reader`, std.net, std.pty, `list_dir`'s names, `realpath`,
`getcwd`, `readlink`, and std.process's `env_var`. A string's text is therefore always
well-formed UTF-8. `read_file` alone refuses such bytes with an
`IoError`; `read_bytes`, a `File`'s too, gives them as they are, and
std.crypto's `decode_utf8_lossy` replaces them the same way.

A failed operation's `IoError` names it, the path and the system's
reason, as std.process words an errno: `read /etc/shadow: Permission
denied (os error 13)`. The operations: `open`, `read` (`read_file`,
`read_bytes`, `read_head`), `write` (`write_file`, `write_bytes`, a
`File`'s `write` and `write_bytes`, without a path), `remove`, `mkdir`,
`makedirs`, `rename a to b`, `list` (`list_dir`), `stat` (`stat`,
`file_size`, `mtime`, `file_mode`), `lstat`, `realpath`, `chmod`, `readlink`,
`remove_tree` (with the path that failed, inside the tree). The
number is the system's (WASI's own on wasm).

**A path that holds a NUL** is refused by every function of std that
takes one, in every mode, as the system would read another file's name,
the one before the NUL: `open a\0b: file name contained an unexpected NUL
byte`, the NUL written `\0`. Nothing is opened or made. `exists`,
`is_file`, `is_dir` and `is_link` are false, and `glob` finds nothing. So
are the paths of the modules that read or write a format (`gz_open`:
`cannot open a\0b: ...`), of Unix sockets, of descriptors (`open_fd`) and
of std.net's certificates.

- `File`: `open(path: str, mode: str = "r") -> Result[File, IoError]`
  — `"r"` reads, `"w"` writes (truncating), `"a"` appends; `open(path)`
  reads, as Python's; a directory is `IoError("open d: Is a directory
  (os error 21)")`
  - `read_line(var self) -> Result[str, IoError]`
  - `write(var self, s: str) -> Result[none, IoError]` — buffered: the
    text reaches the file when it is closed (or dropped, or the program
    ends), or when the program next opens, reads, tests or removes a
    file, or starts a child (std.process, std.pty) — so the program and
    its children always see its own writes. A write that fails
    (a full disk, a pipe nobody reads) is an `IoError`: `write: No space
    left on device (os error 28)`. With the buffer it may be a later
    operation that meets it: the file's next `write`, or its `close`, says
    it, once, wherever the flush was made. The interpreter writes at once:
    the error is the `write`'s own
  - `write_bytes(var self, b: list[uint8]) -> Result[none, IoError]` —
    `write`, of bytes as they are: the same buffer, in order with the
    texts, and the same errors at the same moments
  - `close(var self) -> Result[none, IoError]` — what the buffer holds is
    written and the file closed, even when it is an error (`write: ...`,
    or `close: ...` when the system fails the close itself). A second
    close is `Ok`
  - closed at the end of a [`with`](ownership.md#6-with-raii), which raises
    `close`'s error, and on drop (RAII), which cannot say one
  - `read(var self) -> Result[str, IoError]` — the rest of the file
  - `read_bytes(var self, n: int) -> Result[list[uint8], IoError]` — the
    next `n` bytes as they are, fewer at the end of the file alone, `[]`
    once there are none (Python's `read(n)` of a file open as `"rb"`): of
    a pipe or a terminal it waits until it has the `n` bytes or the end.
    An `n` of 0 or less reads one byte, as `Conn.read_bytes`, so that `[]`
    is always the end; Python's `read(0)` gives nothing and its `read(-1)`
    the rest. The list grows as the bytes come: `f.read_bytes(1 << 40)`
    is the rest of the file. It reads on from where `read_line`, `next`,
    `lines` and `read` stopped, and they from where it did: a header's
    lines, then bytes, then lines again. When it meets the end after some
    bytes, the next read, whichever it is, gives the end without asking
    the system, once: a Ctrl-D at a terminal ends the loop below, and a
    file that has grown is read on after its `[]`. A file of any size is
    copied in constant memory:

    ```
    while true:
        var b = f.read_bytes(65536)?
        if len(b) == 0:
            break
        g.write_bytes(b)?
    ```

  - a line ends at `\n` or `\r\n`, and `lines`, `next`, `read_line`
    (and `GzFile`'s) remove either, as Python's text mode does; a lone
    `\r` is a byte of the line
  - `lines(var self) -> Result[list[str], IoError]` — the remaining lines
    (without trailing newlines)
  - `next(var self) -> Option[str]` — the next line without its
    newline, `None` at the end: a `File` is an iterator, and `for line
    in f` reads one line a pass (a file of any size in constant memory)
  - a read that fails (a disk that goes away, a descriptor open for
    writing) is the `Err` of `read_line`, `lines`, `read` and
    `read_bytes`, the system's reason alone (`Input/output error (os
    error 5)`), and a panic in `for line in f` and a comprehension, which
    have no other way to say it (`RuntimeError: Input/output error (os
    error 5)`). What was read before it and not given yet, the start of a
    line included, stays for the next call, which reads again. The same holds of standard
    input, of a child's output and of the readers over a file: std.gzip,
    std.bgzf, `csv_reader`, std.table, std.zip. A read that a signal
    interrupts goes on, and a terminal whose program has gone (a pty's
    master) is at its end
  - `fileno(self) -> int` — the descriptor under the file (Python's
    `f.fileno()`), for a `poll` loop or a child's `pass_fds`; `0` for
    `stdin()`, and `fdopen(fd).fileno() == fd`. The `File` still owns
    it: closing the `File` closes it
  - `take(var self) -> File` — the open file, moved out of what holds it,
    with its place and what it had read or not written yet: `spawn
    reads(p.stdout.take())` gives a task one stream of a child, and the
    spawner keeps `p`. The `File` left behind can only be closed: another
    operation panics with `RuntimeError: the file was taken (`take`)`
  - a file goes to one task, or is shared behind a lock as an
    `Arc[Mutex[File]]` ([Concurrency](ownership.md#10-concurrency))
  - reading or writing a closed file panics with `RuntimeError: file is
    closed` ([a fault](types.md#what-try-catches): a correct program does not use a file it closed)
- `read_file(path: str) -> Result[str, IoError]` — a file's text: bytes
  that are not well-formed UTF-8 are an `IoError` (read them with
  `read_bytes`)
- `read_bytes(path: str) -> Result[list[uint8], IoError]` — a file's bytes
- `read_head(path: str, n: int) -> Result[list[uint8], IoError]` — at
  most the first `n` bytes (Python's `open(path, "rb").read(n)`): a
  look at a large file's start, to tell text from binary
- `write_file(path: str, contents: str) -> Result[none, IoError]`
- `write_bytes(path: str, data: list[uint8]) -> Result[none, IoError]` —
  a file's bytes, as they are (Python's `open(path, "wb").write(data)`)
- `exists(path: str) -> bool`
- `remove(path: str) -> Result[none, IoError]`
- `remove_tree(path: str) -> Result[none, IoError]` — a directory and
  everything in it, depth first (Python's `shutil.rmtree`). A symbolic
  link is removed itself, never followed: a link inside the tree goes
  and what it points to stays; a `path` that is a link is removed as a
  link. The first removal that fails ends it with its `IoError`
  (`remove_tree ro/sub/f: Permission denied (os error 13)`), what was
  removed before staying removed; a file that is no directory is
  `Not a directory`
- `mkdir(path: str) -> Result[none, IoError]` — a new directory; its
  parent exists and the path does not
- `makedirs(path: str) -> Result[none, IoError]` — the directory and
  the missing ones above it; a directory already there is `Ok` (`mkdir
  -p`)
- `rename(src: str, dst: str) -> Result[none, IoError]` — moves a file
  or directory, replacing a file at `dst`; atomic within one file
  system (write a temporary file, then rename it over the old one)
- `list_dir(path: str) -> Result[list[str], IoError]` — the names in a
  directory, `.` and `..` left out, sorted by bytes (Python's
  `os.listdir` order is the file system's; here it is the same
  everywhere)
- `is_dir(path: str) -> bool`, `is_file(path: str) -> bool` — a
  directory, a regular file (a symbolic link counts as its target)
- `is_link(path: str) -> bool` — a symbolic link, itself (Python's
  `os.path.islink`): a walk that skips links does not loop
- `stat(path: str) -> Result[tuple[str, int, int], IoError]` — a path's
  kind (`"file"`, `"dir"`, `"other"`), size in bytes and modification
  time in nanoseconds since the epoch, in one system call (a symbolic
  link counts as its target); `lstat(path)` — the same of a link itself
  (kind `"link"`). A walk that needs all three of each entry makes one
  call instead of five (`is_link`, `is_dir`, `is_file`, `file_size`,
  `mtime`)
- `file_size(path: str) -> Result[int, IoError]` — in bytes
- `mtime(path: str) -> Result[float, IoError]` — the last modification,
  in seconds since the epoch (nanosecond resolution where the file
  system has it)
- `realpath(path: str) -> Result[str, IoError]` — the path made
  absolute, its symbolic links and `.` and `..` resolved; an `IoError`
  when it does not exist (Python's `os.path.realpath(path, strict=True)`)
- `getcwd() -> str` — the current directory, absolute (Python's
  `os.getcwd`)
- `readlink(path: str) -> Result[str, IoError]` — a symbolic link's
  target as stored, not resolved (Python's `os.readlink`): a relative
  target stays relative, and a target that is no path stays as it is
  (`/proc/<pid>/fd/3` gives `socket:[21633]`); a path that is not a
  link is `IoError("readlink x: Invalid argument (os error 22)")`
- `glob(pattern: str, recursive: bool = false) -> list[str]` — the
  paths a pattern matches (Python's `glob.glob`), sorted by bytes (as
  `list_dir`; Python's order is the file system's). `*` matches any
  characters of a name, `?` one, `[abc]` and `[a-z]` one of a set,
  `[!abc]` one outside it; a `[` without its `]` is itself. A name
  starting with a dot is matched only by a pattern component starting
  with one. A pattern without wildcards gives itself when the path
  exists (a dangling link included); a trailing `/` keeps directories.
  With `recursive`, a `**` component matches any number of directories,
  this one included, without entering symbolic links (Python's enters
  them: a link to a parent loops). A directory that cannot be read
  gives nothing
- `file_mode(path: str) -> Result[int, IoError]` — the permission bits
  (`0o755`; Python's `os.stat(path).st_mode & 0o7777`); `chmod(path:
  str, mode: int) -> Result[none, IoError]` sets them (Python's
  `os.chmod`). An atomic save keeps a file's mode: write the temporary
  file, give it the old file's `file_mode`, rename it over the old one

## std.json — JSON text (Python's json module)

Pure pat (runtime/std/json.pat): the same results in the interpreter
and every compiled mode, Python's text both ways (checked with Python
3.13; a 5.7 MB document reads and writes back byte for byte as
Python's `json.dumps` writes it). Imported as `from std.json import
Json, json_loads, json_dumps` (or named directly, as every stdlib
name). `json_loads` reads at Python's speed or above: 270 MB/s on a
60 MB OSV-like document in `patc --release` (Apple M2 Pro), against
235 MB/s for Python 3.13's `json.loads`. It reads the text's bytes in
place, copies a string without escapes in one piece, and reads an int
of up to 18 digits as it scans it.

- `Json`, an enum: `JsonNull`, `JsonBool(bool)`, `JsonInt(int)`,
  `JsonFloat(float)`, `JsonStr(str)`, `JsonArray(list[Json])`,
  `JsonObject(dict[str, Json])` (the members in the order read or
  set). Its methods return copies: `get(key) -> Option[Json]` (an
  object's member), `at(i) -> Option[Json]` (an array's element),
  `is_null()`, `as_bool()`, `as_int()`, `as_float()` (a `JsonInt`
  widened too), `as_str()`, `as_list()`, `as_dict()` — each `None` for
  another variant
- `json_loads(text: str) -> Json throws ValueError` — one value with
  whitespace around it. A number without a fraction or an exponent is a
  `JsonInt`, any other a `JsonFloat`. An integer beyond the int range
  (64 bits) reads as the nearest `JsonFloat`, as JavaScript reads it:
  Python, whose ints have no bound, keeps it exact, so
  `json_dumps(json_loads("18446744073709551615"))` is
  `"1.8446744073709552e+19"` where Python writes the integer back; `NaN`, `Infinity`,
  `-Infinity` are read as Python reads them; of a repeated key the last
  member wins; a `\u` escape of a lone surrogate reads as U+FFFD; arrays
  and objects nest at most 512 deep (a deeper text is a `ValueError`
  with the message of Python's `RecursionError`, which comes far
  deeper in Python). The
  error is Python's message with the line, column and character
  position: `Expecting value: line 1 column 1 (char 0)`. Every text that
  is not one JSON value raises it, whatever its characters
  (`json_loads("aaé")` included)
- `json_dumps(v: Json, indent: int = -1, ensure_ascii: bool = true,
  sort_keys: bool = false, separators: (str, str) = ("", "")) -> str`
  — Python's text: `", "` and `": "` between items on one line
  (`indent = -1`, Python's `None`); with an indent of 0 or more each
  element and member on its own line, indented that many spaces a level
  (`","` then between items); `separators` sets the two texts as
  Python's (`(",", ":")` is the compact form, `{"a":[1,2]}`), `("", "")`
  keeps Python's defaults; `ensure_ascii` writes every character
  beyond ASCII (and DEL) as `\uXXXX`, a surrogate pair above U+FFFF;
  `sort_keys` orders an object's members by key. A float is written as
  `str` writes it (see [Floats](#std-json-floats))

<a id="std-json-floats"></a>A float's text is pat's `str(f)`, Python's
`repr` (`1e+20`, `0.1`, `2.0`); a non-finite one is `NaN`, `Infinity` or
`-Infinity`, as Python writes it.


Delimited text (RFC 4180): the separator is one ASCII character (`','`,
`'\t'`; a quote or a line break panics with a `RuntimeError`,
[a fault](types.md#what-try-catches)). A field that
starts with `"` runs to the closing quote, `""` inside it is a quote, and
the separator and line breaks inside it are text. Every text parses: a
quote left open runs to the end of the text, and what follows a closing
quote up to the separator is kept, so bad input yields fields, never an
error.

- `csv_split(line: str, sep: char) -> list[str]` — one record (a final
  `\n` or `\r\n` is dropped); `csv_split("", ',')` is `[""]`
- `csv_join(fields: list[str], sep: char) -> str` — quotes a field that
  holds the separator, a quote or a line break
- `read_csv(path: str, sep: char) -> Result[list[list[str]], IoError]` —
  every record of the file (a quoted field may span lines; blank lines
  are skipped; `\r\n` line ends are accepted)
- `write_csv(path: str, rows: list[list[str]], sep: char) -> Result[none,
  IoError]` — one `csv_join` line per row
- `csv_reader(path: str, sep: char) -> Result[CsvReader, IoError]` — the
  file's records one at a time, by `read_csv`'s rules, in constant
  memory but for one record (a file of any size):
  - `next(var self) -> Option[list[str]]` — the next record's fields,
    `None` at the end: `for rec in r` streams the records
  - `line: int` — the line (from 1) where the last record returned
    began (a record with a quoted line break spans several)
  - each line is scanned once, the quote state carried to the next: a
    record's time is linear in its length (a quote never closed runs to
    the end of the file, read in one pass)

## std.yaml — YAML text (YAML 1.2; PyYAML's safe_load on request)

Pure pat (runtime/std/yaml.pat): the same results in the interpreter
and every compiled mode. A document reads into std.json's `Json`, so
YAML and JSON share their accessors (`get`, `at`, `as_int`, ...).
Imported as `from std.yaml import yaml_loads, yaml_loads_all,
yaml_dumps`.

- `yaml_loads(text: str, pyyaml: bool = false) -> Json throws
  ValueError` — a stream of one document; a stream without a document
  (empty, comments only) is `JsonNull`, as PyYAML's `safe_load` gives
  `None`. A second document is a `ValueError` (`expected a single
  document in the stream, but found another document`)
- `yaml_loads_all(text: str, pyyaml: bool = false) -> list[Json] throws
  ValueError` — every document in order, PyYAML's `safe_load_all`
- `yaml_dumps(v: Json) -> str` — block YAML: a mapping's members as
  `key: value` lines, a sequence's elements as `- value` lines (under a
  key, at the key's column, as PyYAML's `safe_dump` places them), two
  spaces a level, empty collections as `{}` and `[]`. A string is plain
  when both schemas read it back as that string, otherwise
  double-quoted with YAML's escapes; a float keeps a dot (`1.0`,
  `1.0e+20`) and is `.inf`, `-.inf` or `.nan` when not finite.
  `yaml_loads` reads the text back as `v` with either schema

The syntax is YAML 1.2's, checked against the yaml-test-suite
(data-2022-01-17): every case a `Json` can hold reads as its `in.json`
(279) and every error case is refused (94). Read:

- block mappings and sequences at any depth, a sequence under a key at
  the key's column or indented, compact forms (`- a: 1`, `- - x`),
  explicit keys `? key` / `: value`; flow collections `{a: 1, b: [x,
  y]}` nested and over several lines, a flow sequence's `a: b` entry as
  a one-member mapping, a flow mapping's entry without `:` as a null
  value, a trailing comma;
- plain scalars over several lines (a line break folds to a space, an
  empty line is a `\n`); single-quoted (`''` is a quote) and
  double-quoted scalars with every escape of YAML 1.2 (`\0 \a \b \t \n
  \v \f \r \e \  \" \/ \\ \N \_ \L \P`, `\xXX`, `\uXXXX`, `\UXXXXXXXX`; a
  surrogate pair of `\u` escapes is one character, a lone surrogate
  U+FFFD) and an escaped line break joining the lines; literal `|` and
  folded `>` block scalars with chomping `-` (strip) and `+` (keep) and
  an indentation indicator `1`-`9`; the end of the text ends a block
  scalar's last line as a line break does;
- comments (`#` after a blank or at a line's start), a byte-order mark,
  `\n`, `\r\n` and `\r` line breaks (U+0085, U+2028 and U+2029 are
  text, as YAML 1.2 has them: PyYAML breaks lines there);
- documents: `---` starts one, `...` ends one and a bare document may
  follow it; `%YAML 1.x` (another major version is refused, as PyYAML
  refuses it), `%TAG` handles, other directives skipped;
- anchors `&a` and aliases `*a`: an alias is a copy of the anchored
  value (a document's anchors are its own); an alias inside the node it
  names (a recursive structure, which PyYAML builds) is refused; the
  copies a document's aliases make hold at most 10,000 nodes plus 100
  for each node of the document's own text, a `ValueError` past that (a
  "billion laughs" text of nested aliases fails at once);
- PyYAML's merge key: a plain `<<` key whose value is a mapping or a
  sequence of mappings puts their members first, then the mapping's own
  (an own member over a merged one, of two `<<` keys the later, in a
  sequence the earlier mapping over the later ones), PyYAML's order and
  values; `<<` elsewhere is the string `"<<"`;
- tags: `!!str`, `!!int`, `!!float`, `!!bool`, `!!null` construct their
  type from the text (a text the tag does not read, `!!int "x"`, is
  refused; `!!float 1` is `1.0`); `!!map`, `!!seq` (and `!!set`,
  `!!omap`, `!!pairs`) require their kind of node; `!` and every other
  tag (`!custom`, `!!binary`, `!!timestamp`, a verbatim `!<...>`) keep the
  node's content, a scalar as a string. PyYAML's `safe_load` refuses an
  unknown tag where this keeps the content. A tag's `%XX` escapes are
  UTF-8 bytes (`!!s%C3%A9q` is `tag:yaml.org,2002:séq`); escapes that
  are not UTF-8 are a `ValueError`, as PyYAML's.

Plain scalars (neither quoted nor tagged) are typed by YAML 1.2's core
schema, as serde_yaml types them (a Rust program's parameters):

| text | value |
|---|---|
| empty, `~`, `null`, `Null`, `NULL` | `JsonNull` |
| `true`, `True`, `TRUE`, `false`, `False`, `FALSE` | `JsonBool` |
| `[-+]?[0-9]+`, `0o[0-7]+`, `0x[0-9a-fA-F]+` | `JsonInt` (beyond 64 bits the nearest `JsonFloat`, as `json_loads`) |
| `[-+]?(\.[0-9]+\|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?`, `[-+]?.inf`, `.nan` (each in three spellings) | `JsonFloat` |
| anything else (`yes`, `on`, `1_000`, `0b1`, `1:30`, `2001-12-14`) | `JsonStr` |

`pyyaml = true` types them as PyYAML 6's `safe_load` (YAML 1.1), for
files written for it: `yes`/`no`/`on`/`off` in their three spellings
are bools; ints take `_`, `0b`, a leading-`0` octal (`012` is 10) and
base 60 (`1:30` is 90); a float needs its dot (`1e3` is a string,
`1.0e+3` a float, its exponent signed); a timestamp stays a string
(PyYAML gives a `datetime`, which a `Json` cannot hold); `=` is refused,
as PyYAML refuses it. The default is the core schema: a file written
for PyYAML that spells a bool `yes` reads it as the string `"yes"`
there, and `1e-5` as the float PyYAML reads as a string.

A mapping's key is held as text: a string key is itself, any other
scalar key is written as `json.dumps` writes a key (`1`, `1.5`, `true`,
`null`, `Infinity`), so `{1: a}` and `{"1": a}` are the same object. A
sequence or a mapping as a key is refused. Of a repeated key the last
value wins, as PyYAML (YAML 1.2 makes keys unique and serde_yaml
refuses the repeat). Collections nest at most 512 deep.

Whitespace follows YAML 1.2: a tab separates tokens on a line (`a:\tb`,
which PyYAML refuses); a tab where indentation is read (before a block
line's content at or left of its block's column, before a block
collection's first entry on the line of `-`, `?` or `:`) is refused. A
flow collection's lines are indented deeper than the block that holds
it (`k: [a,\nb]` is refused, which PyYAML accepts); its closing `]` or
`}` may stand at the block's column.

Errors are `ValueError`s: what was found, then the line and column
(from 1) of the place, PyYAML's wording where PyYAML refuses the same
text (`mapping values are not allowed here: line 2 column 3`, `found
undefined alias 'a': line 1 column 4`, `while scanning a quoted scalar,
found unexpected end of stream: line 1 column 6`).

Speed: a 10 MB file of 50,000 records (mappings, lists, floats, quoted
strings) reads in 0.58 s (LLVM; 0.91 s Cranelift) where PyYAML's
`CSafeLoader` takes 3.2 s and its pure-Python `SafeLoader` 15 s (Apple
M2 Pro). Checked on 443 YAML files of other projects (Ansible,
GitHub workflows, MkDocs, conda recipes, workflow templates): the core
reading equals PyYAML's parse typed by the core schema on every file
both read, and `pyyaml = true` equals `yaml.safe_load` on every file
PyYAML loads; tests/data/yaml holds the yaml-test-suite's cases and 17
of these files with their expected values (test
`yaml_matches_reference`, every mode).

## std.toml — TOML text (TOML 1.0.0)

Pure pat (runtime/std/toml.pat): the same results in the interpreter
and every compiled mode. A document reads into std.json's `Json`, so
TOML, YAML and JSON share their accessors (`get`, `at`, `as_int`, ...).
Imported as `from std.toml import toml_loads`.

- `toml_loads(text: str) -> Json throws ValueError` — a TOML 1.0.0
  document; its root table is a `JsonObject` (`{}` for an empty text or
  one of comments only)

The syntax is the whole of TOML 1.0.0, checked against toml-test
(v2.2.0): every valid document of its TOML 1.0.0 set reads as its
expected value (205), every invalid one is refused (474; 11 of them are
not UTF-8 and stop at `decode_utf8`, before a `str` exists). Read:

- keys: bare (`A-Za-z0-9_-`), quoted (basic or literal, one line) and
  dotted, whitespace around the dots (`3.14159 = 1` is the table `3`
  holding the key `14159`);
- tables `[a.b]`, the tables of its path made when absent and defined
  later at most once; arrays of tables `[[a.b]]`, a header under one
  reaching its last table; inline tables `{ a = 1, b.c = 2 }` on one
  line, without a comma after the last pair;
- arrays, their values of any types mixed, over several lines with
  comments and a trailing comma;
- basic strings with the escapes `\b \t \n \f \r \" \\`, `\uXXXX` and
  `\UXXXXXXXX` (a Unicode scalar value: a surrogate or a value beyond
  U+10FFFF is refused); literal strings; multi-line basic and literal
  strings, a line break right after the opening quotes dropped, up to
  two quotes before the closing three kept, a backslash ending a line
  dropping the whitespace and line breaks after it. A line break inside
  a multi-line string reads as `\n`, written `\n` or `\r\n`, as Python's
  `tomllib` reads it;
- integers in decimal (no leading zero, a sign allowed), `0x`, `0o` and
  `0b` (unsigned), `_` between two digits; floats with a fraction, an
  exponent or both, `inf`, `nan`, each signed or not; `true`, `false`;
- offset date-times (`1979-05-27T07:32:00Z`, `-07:00`, a fraction of a
  second), local date-times, local dates and local times, `T`, `t` or a
  space between the date and the time, `Z` or `z`; the fields checked
  (a month's days, February 29 on leap years only, hours to 23, seconds
  to 60);
- comments, `\n` and `\r\n` line breaks, a byte-order mark starting the
  text.

| TOML | value |
|---|---|
| table, inline table | `JsonObject`, its keys in the order they are first written |
| array, array of tables | `JsonArray` |
| string | `JsonStr` |
| integer | `JsonInt` |
| float | `JsonFloat` (`nan` of any sign is NaN) |
| boolean | `JsonBool` |
| date-time, date, time | `JsonStr`: its text exactly as written (`1979-05-27 07:32:00z` stays as it is), as `yaml_loads` leaves a timestamp; std.datetime's `datetime_fromisoformat`, `date_fromisoformat` and `time_fromisoformat` read them, written with a capital `T` or a space and a capital `Z` |

Refused, each a `ValueError`: a key defined twice; a table defined
twice by headers, or by a header and by dotted keys; a table a header
defined, extended by dotted keys under another header; an inline
table or an array extended by a header or a dotted key; `[[a]]` where
`a` is not an array of tables; an integer outside 64 bits; a bad
escape; a control character (U+0000 to U+001F but the tab, and U+007F)
outside a line break, a carriage return without its line feed; a
key/value pair or a header followed by anything but a comment and a
line break; tables and arrays nested deeper than 512 (as `json_loads`
and `yaml_loads`, the root table counted). The message names what was
found, then the line and column (from 1): `key 'name' defined twice:
line 2 column 1`, `an integer outside 64 bits '9223372036854775808':
line 1 column 5`.

Time is linear in the text's length. Speed: a 10 MB file of 50,000
arrays-of-tables entries (strings with escapes, floats, dates, inline
tables, multi-line strings) reads in 0.46 s (LLVM; 0.67 s Cranelift)
where Python's `tomllib` takes 1.4 s (Apple M2 Pro).
tests/data/toml/cases.pat holds valid and invalid documents of each of
toml-test's categories and the nesting limit, with their expected output
(test `toml_cases_in_every_mode`, every mode).

## std.re

POSIX extended regular expressions, compiled by the C library's
`regcomp` (`[0-9]+`, `(a|b)`, `{2,3}`, `^`, `$`, bracket classes such as
`[[:digit:]]`). The unit is a UTF-8 character (`é+` matches `éé`, `.`
matches `é`: the compile sets a UTF-8 `LC_CTYPE`); after an empty match
the search resumes one character further, so the methods never loop.

- `regex(pattern: str) -> Result[Regex, ValueError]` — the error message
  comes from the C library and differs between systems. A character
  class name, `[:name:]` inside brackets, is ASCII letters, at most 16:
  another is refused with a `ValueError` naming it, the same on every
  system, before the C library reads the pattern. A pattern holding a
  NUL byte is a `ValueError`
- A text is matched over all its bytes, a NUL among them (the C
  library's `REG_STARTEND`, on macOS and glibc): `[a-z]+` finds `abc`
  and `x` in `"abc\0x"`. A text holding a NUL is a `ValueError` panic ([a
  fault](types.md#what-try-catches)) where the C library cannot match
  past it: without `REG_STARTEND` (musl, the wasm target's wasi-libc),
  and on macOS for a pattern with a `$` anchor, which its `regexec`
  matches before any NUL
- `Regex`:
  - `matches(self, s: str) -> bool` — the pattern occurs in `s`
  - `find(self, s: str) -> Option[str]` — the first match
  - `groups(self, s: str) -> Option[list[str]]` — the first match, then
    each parenthesized group (`""` for a group outside the match)
  - `find_all(self, s: str) -> list[str]` — every match, left to right,
    none overlapping (empty matches included: `x*` on `"xa"` is `["x",
    "", ""]`)
  - `replace(self, s: str, repl: str) -> str` — every match replaced;
    in `repl`, `\0` to `\9` are the match and its groups, `\\` a
    backslash
  - `split(self, s: str) -> list[str]` — the text between the matches

## std.gzip

Compressed files through zlib (the target's `-lz`; on the wasm target,
Windows and `aarch64-edios`, zlib 1.3.1 vendored in runtime/vendor/zlib).

- `gz_open(path: str, mode: str) -> Result[GzFile, IoError]` — `"r"`
  reads gzip, BGZF (the concatenated gzip blocks of htslib: `.vcf.gz`,
  `.bam`'s container) or uncompressed text, from a file or a pipe
  (`"/dev/stdin"`); `"w"` writes gzip; `"bgzf"`
  writes BGZF: 65,280-byte blocks, each a gzip member with the `BC` extra
  field, then the standard end-of-file block (the BGZF layout of the
  SAM/BAM specification, §4.1)
- `GzFile` (closed at the end of a `with` and on drop, as [a
  `File`](#stdfs); the BGZF end marker is written then too):
  - `read_line(self) -> Result[str, IoError]` — without the newline; `""`
    at the end
  - `lines(self) -> Result[list[str], IoError]` — the remaining lines
  - `next(var self) -> Option[str]` — the next line, `None` at the end:
    `for line in g` streams the file one line a pass
  - a read that fails is an error as [a `File`'s](#stdfs), and so is a
    file that is damaged (`corrupt compressed data`) or that ends inside
    its compressed data (`truncated compressed data`): the `Err` of
    `read_line`, `lines` and `read`, a `RuntimeError` panic of `next` and
    `skip_line`. The lines before the damage are given first
  - Reading in place, for a parser that keeps a few lines of many (a
    FASTQ sampler): the line last read by `next`, `read_line` or
    `skip_line` stays in the read buffer until the next read.
    - `skip_line(var self) -> int` — the next line passed over without
      making a string: its length in bytes without the newline, -1 at
      the end
    - `line_byte(self, i: int) -> uint8` — a byte of it (from the end
      when negative; out of the line, an `IndexError` panic)
    - `line_slice(self, i: int, j: int) -> str` — its bytes `i` to `j`
      as a new string (`0 <= i <= j <=` its length, and neither offset
      inside a UTF-8 character, at a continuation byte: else an
      `IndexError` panic; an offset is never rounded)
    - `line_text(self) -> str` — all of it as a new string (`""` when
      there is none)
  - `read(self) -> Result[str, IoError]` — the rest
  - `write(self, s: str) -> Result[none, IoError]` — compressed and
    buffered: an error may come from a later `write`, or from `close`
  - `close(self) -> Result[none, IoError]` — what is left is written and
    the file closed; the error of a write that failed, unless a `write`
    said it (`write: No space left on device (os error 28)`). A second
    close is `Ok`
  - reading a file opened for writing (or the reverse), or a closed one,
    panics with a `RuntimeError` ([a fault](types.md#what-try-catches))
- `gzip(b: list[uint8], level: int = 6) -> list[uint8]` — bytes
  compressed into one gzip member, Python's `gzip.compress(b, level)`
  byte for byte (modification time 0, OS byte 255); `level` from 0
  (stored) to 9 (smallest), another panics
- `gunzip(b: list[uint8]) -> Result[list[uint8], IoError]` — gzip data
  decompressed (Python's `gzip.decompress`): each member of a
  multi-member stream in turn, as `gz_open` reads a file, zero bytes
  between and after members skipped, each member's CRC32 and length
  checked; `IoError("gunzip: not gzip data")`, `"gunzip: truncated gzip
  data"` or `"gunzip: corrupt gzip data"` otherwise

## std.bgzf

Random access into BGZF files (htslib's blocked gzip: a `.vcf.gz` or
`.bed.gz` from `bgzip`, BAM's container) and tabix region queries, in
every mode (wasm too). A virtual offset is htslib's: the byte offset of
a block in the file times 65536, plus the offset in its inflated data.
Each block's CRC is checked.

- `bgzf_open(path: str) -> Result[BgzfReader, IoError]` — a file that
  starts with a BGZF block (a plain gzip file is an `IoError`: read it
  with `gz_open`)
- `BgzfReader` (closed on drop):
  - `read_line(var self) -> Result[str, IoError]` — without the newline;
    `""` at the end
  - `next(var self) -> Option[str]` — `for line in r`; a block that
    cannot be read, or is damaged, panics with its `IoError`
  - `tell(self) -> int` — the virtual offset of the next unread byte
    (htslib's `bgzf_tell`)
  - `seek(var self, voffset: int) -> Result[none, IoError]` — to a
    virtual offset (from `tell`, or an index)
  - `seek_offset(var self, offset: int) -> Result[none, IoError]` — to
    an offset in the uncompressed data: from the nearest point of the
    `.gzi` index beside the file (`bgzip -i`), else block by block from
    the start
  - `close(var self)`
- `tabix_open(path: str) -> Result[Tabix, IoError]` — the file and its
  tabix index, `path + ".tbi"` (`tabix -p vcf`, `-p bed`, or columns
  given with `-s -b -e`). An index that ends before its counts say, or
  holds an 8-byte offset or count of 2^63 or more, is an `IoError`
  naming the byte; so is a `.gzi` index read by `seek_offset`
- `Tabix`:
  - `fetch(var self, chrom: str, beg: int, end: int) -> Result[list[str],
    IoError]` — the lines of `chrom` overlapping `[beg, end)`, counted
    from 0 with `end` excluded (pysam's `fetch`; tabix's `chr1:1-500` is
    `fetch("chr1", 0, 500)`), in file order, without their newlines. A
    VCF record spans its REF (or its INFO `END=`); a BED or other
    0-based index's end column is excluded; a SAM-preset index is read
    by the alignment's start alone. An unknown sequence gives no lines.
    A VCF line without an INFO column spans its REF.
  - `names: list[str]` — the sequence names, in the index's order
  - `reader: BgzfReader` — the data file

## std.zip

Zip archives read in place (Python's `zipfile.ZipFile` for reading), in
every mode, wasm too: the central directory is read at `zip_open`, an
entry's bytes when they are asked for, with `pread`, so an archive larger
than memory is read one entry at a time and an entry larger than memory
a chunk at a time. Stored and deflated entries (zlib's raw inflate);
ZIP64 sizes, offsets and entry counts. Each entry's size and CRC-32 are
checked when its last byte is read. Pure pat over the C runtime's
`pat_zip_*` (runtime/std/zip.pat).

- `zip_open(path: str) -> Result[ZipReader, IoError]` — `IoError("zip_open
  x: not a zip file")` for a file without an end of central directory
  (a truncated archive among them), the system's reason when it cannot
  be opened
- `ZipEntry` (Python's `ZipInfo`): `name` (a path with `/`; a
  directory's ends with `/`; UTF-8 when the entry's flag says so, code
  page 437 otherwise, as Python decodes it), `size`, `compressed_size`,
  `method` (0 stored, 8 deflated), `date_time` (year, month, day, hour,
  minute, second: the archive's local time, Python's `date_time`),
  `crc`; `is_dir(self) -> bool`
- `ZipReader` (closed on drop); reading takes `self`, so entries are read
  while the list of them is walked:
  - `entries(self) -> list[ZipEntry]` — in the archive's order
    (`infolist`); `names(self) -> list[str]` (`namelist`); `get(self,
    name) -> Option[ZipEntry]` (the last entry of that name, as
    `getinfo`)
  - `read(self, name: str) -> Result[list[uint8], IoError]` — an entry's
    bytes (`ZipFile.read`); `read_entry(self, entry)` the same by entry
  - `read_text(self, name: str) -> Result[str, IoError]` — an entry's
    bytes as UTF-8 text, made in one copy (`read(name).decode()`): the
    fast way to a JSON or text entry
  - `open(self, name: str) -> Result[ZipEntryReader, IoError]` — the
    entry as a stream (`ZipFile.open`), which opens the archive again
    and may outlive the reader; `open_entry(self, entry)` the same by
    entry
  - `close(var self)`
- `ZipEntryReader` (closed on drop): `read(var self, n: int = 65536) ->
  Result[list[uint8], IoError]` — the next bytes, at most `n`; `[]` at
  the end, once the size and CRC-32 were checked; `close(var self)`
- An entry's errors name it and the archive: `zip read x in a.zip:
  bad CRC-32`, `... no such entry`, `... compression method 12 is not
  supported (stored and deflated are)`, `... encrypted entries are not
  supported`, `... corrupt deflate data`, `... not UTF-8 text`.

Reading every entry of a 27 MB archive of 2,000 deflated JSON-lines
entries (177 MB inflated) as text takes 0.13 s in `patc --release`,
where Python's `zipfile` takes 0.18 s (Apple M2 Pro); as bytes, 0.6 s
(each byte appended to the list).

## std.array

The functions over native arrays (spec/types.md, *Native arrays*):

- `matmul(a: ndarray[T, 2], b: ndarray[T, 2]) -> ndarray[T, 2]` — the
  matrix product (the inner extents must agree, else a panic)
- `inv(a: ndarray[T, 2]) -> ndarray[T, 2]` — the inverse of a square
  matrix (Gauss-Jordan with partial pivoting; a singular matrix panics
  `RuntimeError`)
- `eigh(a: ndarray[T, 2]) -> (ndarray[T, 1], ndarray[T, 2])` — the
  eigendecomposition of a symmetric `float` or `float32` matrix
  (NumPy's `eigh`): the eigenvalues ascending, and the eigenvectors as
  the columns of the second array (`r[1][:, k]` goes with `r[0][k]`).
  The lower triangle is read. Computed in double precision by the
  system's LAPACK (`dsyevd`: Accelerate on macOS, OpenBLAS on Linux)
  where the process has one, else by Householder tridiagonalization
  and implicit QL — the same steps in every mode. A non-square or
  non-float matrix panics `RuntimeError`
- `a ** n` on a rank-2 array with an int exponent — the matrix power by
  repeated squaring; a negative exponent inverts first, so `a ** -1` is
  `inv(a)` (a non-square array panics `RuntimeError`). Other element-wise
  operators on two arrays stay element by element (`a * b` is the
  Hadamard product, as in NumPy — use `matmul(a, b)` for the product)
- a shape mismatch, an empty reduction, a write to a read-only array or
  a reshape that does not fit panics with a `RuntimeError`
  ([a fault](types.md#what-try-catches): the shapes are the program's own)
- `save_npy(path: str, a: ndarray[T, N]) -> Result[none, IoError]` —
  NumPy's `.npy` format (version 1.0, little-endian, C order; NumPy
  writes the same bytes); a `bfloat16` array has no `.npy` dtype (an
  `IoError`), nor does a shape whose text passes 8,191 bytes (`too
  many dimensions for a .npy header`)
- `load_npy(path: str) -> Result[ndarray[T, N], IoError]` — T and N
  from the expected type (`var a: ndarray[float32, 2] =
  load_npy(p)?`); a file of another dtype or rank, or in Fortran order,
  is an `IoError` naming what it holds. The header's `shape` is
  decimal extents in parentheses, separated by commas (a trailing one
  allowed), at most 32 of them; the file is checked before anything is
  allocated, and each of these is an `IoError` naming the file, the same
  in every mode: a malformed shape (`malformed shape in the header`:
  a sign, a missing comma, an extent over int64), more than 32
  extents, extents whose element count, strides or bytes overflow
  int64 (`the shape is too large`; a zero extent counts as one, as in
  NumPy's check), and fewer data bytes than the shape needs
  (`truncated data`). The header is read up to its first NUL byte; a
  `descr` other than 1 to 15 printable ASCII characters reads as `?`
- `map_npy(path: str) -> Result[ndarray[T, N], IoError]` — like
  `load_npy`, but the file is mapped read-only (`mmap`) rather than read:
  a large file costs no copy, and writing an element panics. (The
  interpreter and the wasm target read the file; the array is read-only
  all the same.)

## std.task — the thread pool (goroutine-like tasks)

- `spawn(f) -> Task[T]` — `f` must be `Send`; runs on the thread pool, in
  parallel with other tasks (no GIL). Pool size defaults to the CPU count.
  `spawn g(a, b)` evaluates the arguments at the spawn; a value it
  moves (a temporary such as `C(1)`, `move c`) is the task's: an `own`
  parameter of `g` drops it once, when the call ends (as an async def's
  does), another parameter when the task's call ends.
- `Task[T].join() -> T` — block the current task until the result is ready;
  **re-raises the task's exception if it failed** (catch with `try/except`)
- `Task[T]` implements `Future[T]` — `await task` waits for the result
  without blocking a thread; raises if the task failed
- `Task[T].detach(own self)` — end the handle without waiting: the task
  runs on, and a failure is reported through a hook (default: printed
  to stderr, below)
- Every handle is ended by `join()`, `await` or `block_on`, or by
  `detach()`, on every normal path, or handed on (moved, stored in a
  container or a field, passed, returned). The checker follows a handle
  held by a binding, an `own` parameter or a field the function itself
  assigns: one that can reach the end of its block, a `return`, a
  `break` or a `continue` unended, or that `del`, an assignment of its
  binding or field, or an expression statement (`spawn f()`) drops, is
  a compile error at the drop, naming the handle and its spawn's line
  (`(spawn f()).detach()` is how a statement starts a task and lets it
  run). A handle the checker does not follow (in a list, a dict, a
  tuple, an `Option`, a class's field, a generic `T`) that is released
  unended panics, in every mode: `RuntimeError: the task spawned at
  <file>:<line> was dropped without join() or detach()`; the task runs
  on, detached. While a raise propagates or a panic unwinds, a handle
  released unended is detached: no error, no panic.
- `par_map[T, U](xs: list[T], f) -> list[U]` — parallel map across the
  pool; requires `T: Send`, `U: Send`; re-raises the first worker error
- `set_threads(n)` — the pool's size: the threads that run queued
  tasks, set before its first task (`n` at least 1; a call once the
  pool has started panics). The interpreter checks `n` and schedules
  as below, one task running at a time.
- Runtime (compiled programs): the pool is started on the first `spawn`
  with `set_threads`'s count, else `PAT_THREADS` workers, else the CPU
  count. A thread waiting in `join`/`await`/`block_on` for a task
  runs that task when it is still queued (join-first). Otherwise, and
  in a channel's `send` or `recv` and in a read of standard input that
  another task is making, the waiting thread gives its place
  in the pool up while it waits: when tasks are queued and no
  thread of the pool is idle, a temporary worker stands in for it and
  runs queued tasks. There are never more stand-ins than waiting
  threads: once its waiter resumes, a stand-in finishes the task it
  runs and ends. So tasks that join other tasks never deadlock the
  pool, a waiting thread never carries on its stack a task that could
  wait for the waiter's next step, and the threads running tasks stay
  at the pool's size plus the threads outside it (main): a program
  that keeps a window of tasks queued and joins the oldest runs on
  `set_threads(n)` workers and its main thread, never more.
- The interpreter (the reference semantics) runs one task at a time
  and switches only where a task waits: `spawn` evaluates the call's
  arguments, queues the task and the spawner goes on; a `join`/`await`
  of an unfinished task runs that task first (join-first, as the pool)
  if it can run, a `recv` on an empty open channel, a `send` on a full
  one or a `lock`/`read`/`write` of a lock another task holds runs the
  oldest runnable task, and a task that finishes hands over to its
  joiner if it waits, else to the oldest runnable one. The oldest is
  the first spawned, `main` before every task; a task is runnable when
  it is queued, or when what it waited for happened (an item queued, a
  channel closed, room made, a lock released), and it runs once the
  current one waits or ends. A task runs until it waits: a loop that
  polls a lock or an `Atomic` without waiting keeps running, and the
  tasks it polls for never run. Each task runs on its own stack within
  the interpreter's thread: a task that waits is suspended, and it
  resumes where it waited. At `main`'s end (and at the end of each
  REPL entry) the remaining tasks run to completion in spawn order.
  The schedule depends on the program alone: a run prints the same
  bytes every time, and that order is one of those the parallel
  program may take. Every task blocked with none runnable is a
  deadlock: `main` panics, naming each wait — `RuntimeError: deadlock:
  main joins task 1 (worker); task 1 (worker) receives from an empty
  channel` (a task is named by its spawn number and its function; the
  waits are `joins`, `waits at its end for`, `receives from an empty
  channel`, `sends to a full channel`, `locks a lock a blocked task
  holds`). The compiled programs have no deadlock detection where tasks
  are threads: a deadlocked program waits forever. Where one thread runs
  them all (wasm, `--target aarch64-edios`), `main` panics:
  `deadlock: every task is waiting and nothing can wake one`.
- Detached failures: at program end (after `main` completes normally)
  every task is drained and each failed task that was never joined or
  awaited is reported on stderr, in spawn order: `detached task failed:
  <TypeName>: <message>` (declared error) or `detached task failed:
  panic: <message>` (panic). The exit code is `main`'s.
- Print statements from parallel tasks never interleave: a print
  statement holds stdout from its first value to its newline.

## std.future — cooperative futures (coroutine-like)

- `async def f(...) -> T` — returns `Future[T]` (the call runs nothing)
- `await fut` — the future's value; its declared error is raised here
- `block_on(fut) -> T` — run a future on an event loop until done (from
  synchronous code); **re-raises the future's exception if it failed**
- `gather(futures: list[Future[T]]) -> Future[list[T]]` — run the
  futures concurrently; the results in the futures' order, or the first
  error (in that order) once all are done
- `spawn_local(fut: Future[T]) -> Future[T]` — start `fut` now on the
  running event loop, beside the caller, without waiting for it
  (Python's `asyncio.create_task`): a server starts each connection so,
  and its connections then share one thread. The returned handle,
  awaited, waits for `fut` and gives its result (or raises its error);
  `detach(own self)` ends it and lets `fut` run on. The handle is ended
  as a task's is (std.task): awaited (or given to `block_on`) or
  detached on every normal path, a compile error where the checker sees
  a `spawn_local(...)` handle dropped, a panic where it does not
  (`RuntimeError: the future started by spawn_local at <file>:<line> was
  dropped without await or detach()`). `detach()` on a future that was
  not started lets it go unrun. A `fut` that fails with nobody awaiting
  it is reported on stderr when it ends (`detached future failed:
  ValueError: boom`). Outside an event loop (the interpreter's plain
  code, a program's `main`), `fut` runs to its end at once. A started
  future still running when its `block_on` returns stops there.
- `sleep(seconds: float) -> Future[none]` — suspend without blocking the
  thread
- `Event()` — a flag futures wait on (Python's `asyncio.Event`), not
  set at first: `set()` sets it and wakes every future waiting on it,
  `clear()` clears it, `is_set() -> bool`, and `wait() -> Future[none]`
  completes once it is set (at once when it is already). A woken future
  completes even if the event is cleared before it runs again. A server
  uses one for a long poll: the request that waits awaits `wait()`, the
  connection that queues a message calls `set()`, on the same event
  loop, without polling. A wait that nothing can end is the event
  loop's deadlock panic. An `Event` belongs to its thread's event
  loops: it is neither `Send` nor `Sync`, so a spawned task cannot use
  one (moved to it, through `Arc`/`Mutex`, or as a global) — a compile
  error, not a race. In every mode, the wasm target's included
- `yield_now()` — give the event loop's other ready futures a turn: the
  calling one goes to the back of the ready queue, and the next ready one
  runs at once (a direct switch, some 15 ns). A plain function may call
  it, not only an `async` one: futures are stackful, so a future driven
  by `gather` yields from any depth of its calls. With no other future
  ready, or outside an event loop (the interpreter drives each future to
  its end), it does nothing; where one thread runs every task (wasm,
  `--target aarch64-edios`), the tasks that can run have a turn first.
  The use: interleaving work that waits on
  memory — `p.prefetch(i)`, then `yield_now()`, then read `p[i]`, while
  the other futures compute.
- `spawn_blocking(<expr>)` — run blocking work on the thread pool from
  inside a future (the bridge between the two models): the expression
  is the work, like `spawn` (its errors are captured in the returned
  `Task`, re-raised at `await`/`join`)
- Scheduling is deterministic: the ready futures run in FIFO order,
  `gather` queues its futures in order, timers fire by deadline (then
  registration order). `await task` waits for a pool task without
  blocking the event loop. A panic in a future ends the program (or the
  task running the event loop) at once.

## std.net — TCP and Unix domain sockets, and TLS, over the event loop

- `listen(host: str, port: int) -> Result[Listener, IoError]` — bound and
  listening; port 0 picks a free port. A port out of 0 to 65535 is an
  IoError (`listen h:65536: Invalid argument (os error 22)`), here and
  in `connect` and `tls_connect`. A host that holds a NUL is refused by
  every function of std that takes one, before the system or a name
  server is asked, as they would read another name, the one before the
  NUL: `connect a\0b:80: host name contained an unexpected NUL byte`, the
  NUL written `\0` (`listen a\0b:80: ...`; `tls_upgrade`: `tls a\0b:
  ...`; an `http_request`'s URL: std.http)
- `Listener.accept() -> Future[Conn]`, `Listener.port() -> int`,
  `Listener.close()`
- `connect(host: str, port: int) -> Future[Conn]`
- `listen_unix(path: str) -> Result[Listener, IoError]`,
  `listen_unix(path: str, mode: int) -> Result[Listener, IoError]`,
  `connect_unix(path: str) -> Future[Conn]` — the same over a Unix
  domain socket at a path. `listen_unix` refuses a path that exists
  (`Address already in use`): remove a stale socket first. Its
  `Listener.port()` is 0. Without `mode`, the socket gets the process's
  umask, as any new file. With it (`0o600`: only its owner connects),
  the socket has those permission bits from its creation: it is bound
  in a new private directory (`0o700`) beside the path, given the mode
  there, then linked into place and the directory removed, so no other
  user can connect in between. The process's umask is left alone (a
  change of it would race with every other thread creating a file)
- `Conn.read(n: int) -> Future[str]` — up to `n` bytes (`""` at end of
  stream), at most 16 MiB a call (`read(2**62)` returns what has
  arrived); `Conn.write(s: str) -> Future[none]` — all of `s`;
  `Conn.close()`
- `Conn.read_bytes(n: int) -> Future[list[uint8]]`,
  `Conn.write_bytes(b: list[uint8]) -> Future[none]` — the same with
  bytes as they are
- `Conn.set_timeout(seconds: float)` (`var self`) limits each later
  `read`'s, `read_bytes`'s, `write`'s and `write_bytes`'s wait for the
  socket; a negative value sets no limit, the default. An operation that
  waits longer raises `IoError("read: timed out")` or `IoError("write:
  timed out")` where its future is awaited; the connection stays open.
  The time runs from the moment the future runs, a write's covers all of
  its bytes, and a call's future carries the limit set when it was made.
  With 0.0 an operation takes what the socket has now. `tls_upgrade`
  keeps the limit
- `Conn.peer_uid() -> Result[int, IoError]` — the user id of the
  process at the other end of a Unix domain socket, as the kernel saw
  it when the connection was made (`getpeereid` on macOS and the BSDs,
  `SO_PEERCRED` on Linux): a server tells which local user connected.
  On a TCP connection, `IoError("peer_uid: not a Unix domain socket")`
- `Conn.peer_addr() -> Result[(str, int), IoError]` — the other end's
  address: its host as a numeric IP address (`"127.0.0.1"`, `"::1"`)
  and its port; for a Unix domain socket, its path (`""` for a client's
  unnamed one) and 0. `Conn.local_addr()` — this end's, the same way.
- `Conn.read_bytes(n: int) -> Future[list[uint8]]` — up to `n` bytes as
  they are (`[]` at end of stream); `Conn.write_bytes(b: list[uint8]) ->
  Future[none]` — all of `b`. For data that is not UTF-8 text (`read`
  makes a `str` of whatever arrives)
- The futures raise `IoError` when awaited (messages: `connect
  host:port: Connection refused (os error 61)`); a socket is closed when
  its last holder drops it.
- Awaiting a read, a write or an accept on a socket the program closed
  panics with `RuntimeError: read: the connection is closed` (`write:`,
  `accept: the listener is closed`), [a fault](types.md#what-try-catches),
  as a closed file's read does.

### TLS

Every mode but wasm. mbedTLS 4.1 (runtime/vendor/mbedtls), linked
statically into a program that uses it, over the same non-blocking
sockets and event loop as `connect`; the interpreter calls the same C
functions, which `pat` links. `--target aarch64-edios` has a client of its
own, described at the end of this section.

- `tls_connect(host: str, port: int, ca_file: str = "") ->
  Future[TlsConn]` — a TLS 1.3 or 1.2 connection. The server's name
  goes out as SNI; its certificate chain is verified against the
  system's CAs, plus those of `ca_file` (a PEM file: a private CA, a
  server behind a VPN), and its name against `host` (a DNS name, or an
  IP address the certificate names). Verification is always on: there
  is no switch to turn it off.
  - The system's CAs: the file `SSL_CERT_FILE` names when it is set;
    else on macOS the system's trust store (the roots Apple ships,
    through the Security framework; `/etc/ssl/cert.pem` when it cannot
    be read: that file is a snapshot that lacks roots public sites use);
    else the first file that exists of `/etc/ssl/certs/ca-certificates.crt`
    (Debian, Ubuntu), `/etc/pki/tls/certs/ca-bundle.crt` (RHEL,
    AlmaLinux), `/etc/ssl/cert.pem` (FreeBSD, OpenBSD),
    `/usr/local/share/certs/ca-root-nss.crt` (FreeBSD's port),
    `/etc/ssl/ca-bundle.pem` (openSUSE). None: `IoError("tls
    host:port: no CA bundle found: set SSL_CERT_FILE to one")`. A
    certificate added to a keychain by hand is not read: name its file
    in `ca_file`. The CAs are read once per process for each
    (bundle, `ca_file`) pair.
  - A failed verification is an IoError naming why: `tls
    example.org:443: certificate verify failed: The certificate Common
    Name (CN) does not match with the expected CN` (a wrong name, which
    mbedTLS words so for the subject alternative names too), `...: The
    certificate is not correctly signed by the trusted CA` (an unknown
    CA), `...: The certificate validity has expired`. A connection
    refused is std.net's (`connect host:port: Connection refused (os
    error 61)`).
- `tls_upgrade(conn: own Conn, host: str, ca_file: str = "") ->
  Future[TlsConn]` — STARTTLS: the connection switched to TLS on its
  own socket (SMTP on port 587, IMAP, POP3), its handshake and
  verification `tls_connect`'s. The clear-text exchange before it (the
  greeting, `STARTTLS`, the server's go-ahead) is the caller's, over
  the `Conn`; the `Conn` is the `TlsConn`'s from the call on.
  The `Conn`'s `set_timeout` limits the handshake's wait too (`tls
  smtp.example.org: handshake timed out`) and stays the `TlsConn`'s.
- `TlsConn` — `read(n) -> Future[str]`, `read_bytes(n) ->
  Future[list[uint8]]`, `write(s) -> Future[none]`, `write_bytes(b) ->
  Future[none]`, `peer_addr()`, `local_addr()`, `close()`: as `Conn`'s.
  The end of the stream is `""`
  (`[]`) whether or not the peer sent TLS's close_notify (many servers
  do not: a protocol above knows where its data ends, as HTTP's
  Content-Length does). `close()` sends close_notify as far as the
  socket takes it without waiting, then closes; dropping the last
  holder closes too. `set_timeout(seconds: float)` limits each later
  read's and write's wait for the socket (`IoError("read: timed out")`,
  `"write: timed out"`); none by default.
- `tls_listen(host: str, port: int, cert_file: str, key_file: str) ->
  Result[TlsListener, IoError]` — a listening socket whose connections
  speak TLS with one certificate (PEM chain, the server's first, and its
  PEM private key; a key that is not the certificate's is an IoError).
  Clients are not asked for a certificate. `TlsListener.accept() ->
  Future[TlsConn]` completes with the connection made; its handshake
  runs with its first read or write, within that operation's timeout
  (`set_timeout`), in the future that uses it. A server hands each
  connection to its own future (`spawn_local`): a client that stays
  silent holds only that one, and one that fails the handshake raises
  its IoError there (`tls accept: handshake timed out`). `port() ->
  int`, `close()`. For tests and small services; a
  public service sits behind a server made for it (nginx).

Each name of this section is also importable from std.net (`from
std.net import tls_connect`).

#### TLS on aarch64-edios

**Experimental.** On this target alone, `tls_connect`, `tls_upgrade` and
std.http's `https://` go through a TLS 1.3 client written in pat
(runtime/std/tls13.pat and the nine tls13_*.pat), and `tls_listen` is a
compile error. **No cryptographer has reviewed it.** The calls and their
limits of time are those above; the differences are these.

- **The authorities** are those of `/etc/ssl/cert.pem`, read once for the
  program, plus those of `ca_file`, read at each connection that gives one.
  Without `/etc/ssl/cert.pem`, a connection that gives no `ca_file` is an
  IoError that names the file. The target has no environment variables, so no
  `SSL_CERT_FILE`.
- **`ca_file` holds authorities.** A server's own self-signed certificate that
  is not marked as an authority (`basicConstraints = CA:TRUE`) is left out,
  where mbedTLS accepts it: make a small authority, and have it sign the
  server's certificate. A file with no authority that can be used is an
  IoError.
- **A refused certificate** says why in the client's words: `tls
  example.org:443: certificate refused: the certificate is for another name`,
  `...: the certificate is from an unknown authority`, `...: a certificate is
  past its date`.
- **A stream cut before close_notify** is an IoError (`read: the connection was
  cut`), once what had come is read: it could be somebody else's end. A
  protocol that knows where its data ends stops reading there, as std.http
  does with a `Content-Length`.
- **The host** is a DNS name or an IPv4 address.

What it does not do:

- **TLS 1.3 alone**: a server that stops at TLS 1.2 is refused (`the server
  refused: it has no TLS 1.3 (70)`).
- **The key exchange is X25519 alone.** A server without it is refused, and so
  is one that asks for another by a HelloRetryRequest. P-256's, which RFC 8446
  (9.1) asks of every implementation, is missing.
- The ciphers are ChaCha20-Poly1305 and AES-128-GCM, with SHA-256. Servers'
  keys are RSA (2048 bits at least), ECDSA on P-256 and P-384, and Ed25519.
- No resumption, no client certificate (a server that asks for one gets an
  empty list), no ALPN.
- **Whether a certificate was withdrawn is not looked at**, nor the list of
  public suffixes: a certificate for `*.co.uk` is accepted.

What was checked:

| What | Against |
| --- | --- |
| ChaCha20-Poly1305, AES-128-GCM, X25519 | the vectors of RFC 8439, RFC 7748 and GCM's specification, Wycheproof, Python's `cryptography` for every length to 300 bytes |
| RSA, ECDSA, Ed25519 keys, SHA-384 | Wycheproof, NIST, `shasum`, Python's integers |
| the key schedule | RFC 5869, and the keys of RFC 8448's handshake |
| certificates | `openssl verify` on 106 chains, 9766 cases of x509-limbo, each byte of a chain changed |
| the client | 7 sessions recorded with OpenSSL and mbedTLS, whole, cut and damaged; a server that breaks the rules in some 70 ways; servers of Python's `ssl`, on the host |

tests/data/tls13 has a part of these. 49 faults put one at a time in the
client are each noticed by them.

- **Constant time**, for the two ciphers and X25519 alone: built for the
  target and run in an emulator, they took the same instructions and the same
  addresses for 7 sets of secrets, with texts of 1500 bytes at most, a wrong
  tag included. That says nothing of real durations: a multiplication is
  taken to last the same whatever its numbers. Not looked at: other
  processors, the key schedule (std.crypto's SHA-256 and HMAC). Checking a
  certificate takes a time that depends on its numbers, which are public.
- **Secrets stay in memory**: ChaCha20's key and last block on the stack; the
  client's secret, the shared secret, the traffic secrets, the keys and the
  nonces in lists that are freed without being erased.

### On Windows

- `listen`'s port belongs to its program alone: a second `listen` at it,
  from any program, is `IoError("listen h:p: ... (os error 10048)")`. A
  `connect` to this machine at a port without a listener is refused at once,
  as on the other systems (Windows alone asks again for two seconds).
- Unix domain sockets are Windows's own (Windows 10 version 1803 and later):
  `listen_unix(path)` and `connect_unix(path)` as above, a path of at most
  107 bytes. `connect_unix` says the same of a path without a file and of a
  file that nobody listens at, `connection refused` (os error 10061). A
  socket's file has no permission bits and its peer no user id:
  `listen_unix` with a `mode` and `peer_uid()` are an `IoError` (`The
  request is not supported. (os error 50)`), and nothing listens then. Put
  the socket in a directory that only its user can open: the user's own
  (`%LOCALAPPDATA%`, `%TEMP%`) is one.
- The system's CAs are Windows's trusted roots, and those that the user or
  the administrator added. Windows has on the disk those that were asked
  for once, and fetches another of those Microsoft trusts from Windows
  Update the first time a server needs it, within the handshake:
  a computer that cannot reach Windows Update refuses such a server (`The
  certificate is not correctly signed by the trusted CA`) until its root is
  there, or in `ca_file`. What Windows is asked is which root a certificate
  chain ends at; mbedTLS verifies the chain, the dates and the name, with
  the same messages. `SSL_CERT_FILE` takes the place of Windows's roots, as
  elsewhere.

## std.http — HTTP client

Every mode but wasm: an HTTP/1.1 client written in pat
(runtime/std/http.pat) over std.net's connections, TLS for `https://`
(experimental on `aarch64-edios`: "TLS on aarch64-edios" above), plain TCP
for `http://`. One request per connection (`Connection:
close`).

- `http_request(method: str, url: str, headers: dict[str, str] = {},
  body: str = "", body_bytes: list[uint8] = [], timeout: float = 30.0,
  max_redirects: int = 5, ca_file: str = "", to_file: str = "") ->
  Future[HttpResponse]` —
  a request and its response, of any status (a 404 is a response, not
  an error).
  - `method`: GET, POST, PUT, DELETE, HEAD, PATCH or any other token.
  - `url`: `http://host[:port]/path?query` or `https://...`, the scheme in
    lower case; an IPv6 address in brackets. A fragment is not sent.
    Credentials in the URL (`user:pass@`) are an IoError: send an
    `Authorization` header (`"Basic " + b64encode(...)`, `"Bearer " +
    token`). A URL that holds a space or a control character (bytes 0 to
    31, and 127) is an IoError before anything is sent, as such a character
    would end the request line and start one of its own: `http: a space or
    a control character in the URL: http://h/a\r\nX: y`. Write a space
    `%20`. Other characters are sent as they are, in UTF-8.
  - `headers`: fields to send; each replaces the default of its name
    (case ignored): `Host`, `User-Agent: pat`, `Accept: */*`,
    `Content-Length` (sent when there is a body, or for POST, PUT and
    PATCH), `Connection: close`. A name that is not a token, or a value
    holding a line break, a NUL or another control character than a tab, is
    an IoError. So is what would leave the body's end in doubt, before
    anything is sent: a name given twice, in any case (`http: the header
    host is given twice`), a `Transfer-Encoding`, and a `Content-Length`
    other than the length in bytes of the body sent, in decimal digits
    (`http: the header Content-Length is not the body's length, 24`). With
    no body, or an empty one, that length is `0`, for every method.
  - The body is `body`'s UTF-8 bytes followed by `body_bytes`: give one
    of them. A JSON body: `body = json_dumps(v)`, `headers =
    {"Content-Type": "application/json"}`.
  - `timeout`: the longest wait, in seconds, at any one point —
    connecting to each address, the TLS handshake, each read, each
    write (negative: no limit). It is not a limit on the whole
    exchange: a large body arriving steadily is not cut off.
    `IoError("read: timed out")`, `"tls host:port: handshake timed
    out"`, `"connect host:port: Operation timed out (os error 60)"`.
    Resolving the host name (`getaddrinfo`) blocks the thread and has
    the system's own limits.
  - Redirects: a 301, 302, 303, 307 or 308 with a `Location` is followed,
    at most `max_redirects` times (more: `IoError("http: more than 5
    redirects")`; 0: the redirect is the response). A 303, and a 301 or 302
    answering a POST, is followed by a GET without the body (and without
    its `Content-Type` and `Content-Length`); a 307 or 308 repeats the
    request. The `Location` is absolute, its scheme in any case, or
    relative to the URL that sent it, without that URL's fragment; a space
    in its path or its query is followed as `%20`, and a space in its host
    or a control character anywhere is the IoError of a URL that holds one.
    At another place than the first URL's, and from then on,
    `Authorization`, `Cookie`, `Proxy-Authorization` and `Host` are not
    sent (the new URL's own `Host` is). A place is a scheme, a host and a
    port, a default port written or not; a host that goes from http to
    https, on ports 80 and 443, is the same place. Every other header is
    sent everywhere, one that holds a secret, such as `X-Api-Key`,
    included: a program that sends one gives `max_redirects = 0`, reads the
    response's `Location` and decides itself.
  - The response's body is framed by `Transfer-Encoding: chunked`, else
    `Content-Length`, else the end of the connection; none for HEAD,
    1xx, 204 and 304. A connection that ends inside a framed body is an
    IoError (`http: the connection closed in the response's body`).
    Interim 1xx responses (but 101) are passed over.
  - `to_file`: a path the body of the response returned is written to
    as it arrives, whatever the status (the file created, or emptied
    first; left as far as it got when the exchange fails), and `body`
    stays empty: a download takes a buffer's memory, not the body's (1
    GB from a local server: 6 MB peak in a release build, against 2 GB
    read into `body` and written). `""`: the body is read into `body`.
  - `ca_file`: as `tls_connect`'s.
  - Compressed bodies: no `Accept-Encoding` is sent, so a server sends
    the body as it is; a body that is gzip (a `.gz` file, or
    `Content-Encoding: gzip` because the caller asked for it) comes as
    those bytes: write it to a file with `write_bytes` and read it with
    std.gzip's `gz_open`.
- `HttpResponse` — `status: int`, `reason: str`, `headers: dict[str,
  str]` (names in lower case; a field sent more than once has its values
  joined by `", "`), `body: list[uint8]`, `url: str` (the URL that
  answered, after the redirects); `text() -> str` (the body as UTF-8,
  each ill-formed sequence replaced by U+FFFD), `header(name: str) ->
  Option[str]` (case ignored), `ok() -> bool` (a 2xx status).
- `http_get(url: str) -> Future[str]` — a GET of an `http://` or
  `https://` URL with `http_request`'s defaults (redirects followed,
  30 s timeout): the body of a 2xx response as text; otherwise an
  `IoError` (`HTTP 404`). Another scheme: `IoError("http_get: the URL
  must start with http:// or https://")`. Also importable from std.net.
- Not there yet: keep-alive and connection reuse, HTTP/2, proxies,
  cookies, client certificates, decompression, streaming a body as it
  arrives.

## std.process — child processes and the environment

Every mode but wasm (the interpreter runs the same pat module over the
runtime's C functions).

- `start_process(argv: list[str], cwd: str = "", env: dict[str, str] =
  {}, pass_fds: list[int] = [], pipes: bool = true, stdin: File, stdout:
  File, stderr: File) -> Result[Process, IoError]` (the three files may be
  left out) — start a program (found on this process's PATH when its name has no slash)
  with its stdin, stdout and stderr on pipes, in `cwd` ("": this
  directory), with this process's environment and the variables of
  `env` set over it; a program that does not start is
  `IoError("start x: No such file or directory (os error 2)")`. The
  child gets the descriptors of `pass_fds` open under the same numbers
  (Python's `pass_fds`) and no other besides its stdin, stdout and
  stderr, whatever this process holds open (Python's `close_fds`;
  `POSIX_SPAWN_CLOEXEC_DEFAULT` on macOS, every other descriptor marked
  close-on-exec first on Linux). A descriptor of `pass_fds` that is not
  open is `IoError("start x: Bad file descriptor (os error 9)")`; one
  under 3, a standard stream, is an `IoError` too. An argument or a
  variable's value reaches the child whole, whatever its bytes; a NUL,
  which C's strings cannot hold, in one of them or in `cwd` is
  `IoError("start_process: argument 2 holds a NUL")`, and a variable's
  name is not empty and has no `=`.

  With **`pipes = false`** the child has this process's own stdin, stdout
  and stderr, as a command typed in a shell (Python's `Popen` by default):

  ```
  print("before")
  var p = start_process(["ls", "-l"], pipes = false)?
  print("status", p.wait())
  ```

  What this process printed is written before the child starts, so the
  order on the terminal or in the file is the program's. The child reads
  the input that this process has not read: `stdin()` and `read_line` read
  ahead, up to 64 KiB of what is there. A Ctrl-C typed on the terminal
  goes to both. `cwd`, `env`, `pass_fds`, `wait`, `wait_timeout`, `poll`,
  `kill` and `interrupt` are as with pipes. The `Process` holds no stream:
  `send`, and an operation on its `stdin`, `stdout` or `stderr` other than
  `close`, panics (`RuntimeError: the process has no pipes (it was started
  with pipes = false)`). `run_process` reads its child's output and always
  has pipes.

  With **`stdin`, `stdout` or `stderr`**, an open `File`, the child reads or
  writes that file; a stream that is not named is what `pipes` says:

  ```
  var log = open("build.log", "w")?
  log.write("the build:\n")?
  var p = start_process(["make"], stdout = log, stderr = log)?
  p.wait()
  log.write("the tests:\n")?
  start_process(["make", "test"], stdout = log, stderr = log)?.wait()
  ```

  - The file stays this process's, and so does closing it. This process and
    the child share its position: what this process wrote before the start is
    before what the child writes, and what it writes after the child's end
    comes after. The same file as `stdout` and `stderr` holds both in the
    order they were written (`2>&1`). What this process wrote and cannot
    send is an error of that file, given by its next write or its close.
  - The child reads `stdin` from where this process stopped reading it, to
    the byte, whatever was read ahead; this process then reads on from where
    the child stopped. A pipe, a socket or a terminal cannot go back: what
    was read ahead of it, up to 64 KiB, stays with this process.
    `stdin = stdin()` gives this process's own input, the other streams on
    pipes.
  - Another child's stream is a file: `start_process(["sort"], stdin =
    first.stdout)` is `first | sort`.
  - The `Process` has no stream there: `send`, and an operation on it other
    than `close`, panics (`RuntimeError: the process has no pipe here
    (start_process was given a file)`).
  - A file that the child cannot have is an `IoError` before anything
    starts: `start_process: stdin is a closed file`, `start_process: stdout
    is not open for writing`, `start_process: stdin is not open for
    reading`, `start_process: stdin is a process's stream that has no pipe`.
    After a program that does not start, this process goes on with its files
    as if it had not tried.
  - A `GzFile` is another type, which the checker refuses: a child reads the
    bytes that are in the file. Give it `open(path)`, or the text on a pipe
- `Process`: `stdin`, `stdout`, `stderr` (`File`s), `pid`
  - `send(self, text: str) -> Result[none, IoError]` — write to its stdin
    and flush (a plain `stdin.write` stays in the buffer): a line sent,
    then `stdout.read_line()`, is one exchange. To a child that ended, it
    is an `IoError` (`write: Broken pipe (os error 32)`)
  - `kill(self)` — SIGKILL
  - `interrupt(self)` — SIGINT (`pat kernel` stops the cell it runs)
  - `wait(self) -> int` — its stdin closed, then its exit status (128 +
    the signal that ended it); a second `wait` returns it again
  - `wait_timeout(self, timeout: float) -> Option[int]` — the same,
    waiting at most `timeout` seconds (Python's `Popen.wait(timeout)`):
    `None` when it still runs then. It is not killed: `kill`, then
    `wait`
  - `poll(self) -> Option[int]` — its exit status once it ended, None
    while it runs, without waiting (Python's `Popen.poll`); a child that
    writes more than a pipe holds (64 KiB) waits until its output is
    read, so read it in a spawned task meanwhile: `spawn
    reads(p.stdout.take())` gives the task that stream, and `p` the rest
- `run_process(argv: list[str], input: str = "", cwd: str = "", env:
  dict[str, str] = {}, pass_fds: list[int] = [], timeout: float = 0.0)
  -> Result[ProcessOutput, IoError]` — run to the end: `input` on its
  stdin, its stdout and stderr read as they come (`status`, `out`,
  `err`; a child writing much to one never waits on the other, and the
  input it leaves unread is dropped, as Python's `subprocess.run`);
  `pass_fds` as `start_process`'s. With a `timeout` (seconds; 0, the
  default, is no limit) the child leads a process group of its own; when
  the time runs out the group is killed (SIGKILL), so what the child
  started ends with it, the child is reaped, its pipes are closed, and
  the result is `IoError("run x: timed out after 2.5 s")`. A child in
  its own group does not get the terminal's Ctrl-C
- Descriptors, to hand a child a secret that the programs it starts in
  turn do not get (a single-use ticket): the parent makes a pipe,
  passes its read end, closes its own copy and writes to the write end;
  the child reads from the number it was told.
  - `pipe() -> Result[(int, int), IoError]` — the read end and the write
    end of a new pipe (Python's `os.pipe`), both close-on-exec: a child
    gets one only through `pass_fds`
  - `fdopen(fd: int, mode: str = "r") -> Result[File, IoError]` — a
    `File` over an open descriptor, `"r"` to read, `"w"` to write
    (Python's `os.fdopen`): a pipe's end, or a descriptor the parent
    passed. The `File` owns it: closing the `File` closes it. A
    descriptor that is not open is `IoError("fdopen 5: Bad file
    descriptor (os error 9)")`; another mode panics
  - `close_fd(fd: int) -> Result[none, IoError]` — close a descriptor
    (Python's `os.close`): the parent's copy of the end it passed
- Raw descriptors, for a loop that waits on several pipes and sockets at
  once without tasks (an event loop of its own, a relay between two
  streams). A started child's pipes are among them: `p.stdout.fileno()`,
  `p.stdin.fileno()` (the `File`s still own them; read the descriptor
  only, not the `File` too). Every descriptor made here is
  close-on-exec.
  - `poll_fds(read: list[int], write: list[int], timeout: float = -1.0)
    -> Result[(list[int], list[int]), IoError]` — wait until some
    descriptors of `read` can be read or some of `write` written
    (Python's `select.select`, over `poll`: any descriptor number), at
    most `timeout` seconds (0: a look; negative: no limit). The ready
    ones of each list, in their order; both empty at the timeout or when
    a signal ended the wait. An error, a hangup of the other end, or a
    descriptor that is not open counts as ready: the read or write then
    reports it. A negative descriptor is left out; two empty lists make
    a sleep
  - `read_fd(fd: int, n: int) -> Result[Option[str], IoError]` — at
    most `n` bytes (16 MiB a call), as text with ill-formed UTF-8
    replaced (Python's `os.read`): `Some("")` at the end of the stream,
    `None` when a non-blocking descriptor has nothing yet (EAGAIN) or a
    signal arrived (EINTR)
  - `read_fd_bytes(fd: int, n: int) -> Result[Option[list[uint8]],
    IoError]` — the same, the bytes as they are (`Some([])` at the end)
  - `write_fd(fd: int, s: str, start: int = 0) -> Result[Option[int],
    IoError]` — write the text's bytes from byte `start`, as many as the
    descriptor takes now (Python's `os.write`): `Some(count)`, the next
    call going on from `start + count`; `None` when a non-blocking
    descriptor is full or a signal arrived. A `start` outside the text
    panics
  - `write_fd_bytes(fd: int, b: list[uint8], start: int = 0) ->
    Result[Option[int], IoError]` — the same for bytes
  - `set_blocking(fd: int, blocking: bool) -> Result[none, IoError]` —
    Python's `os.set_blocking`
  - `socketpair() -> Result[(int, int), IoError]` — two connected Unix
    domain stream sockets, blocking (Python's `socket.socketpair`)
  - `listen_unix_fd(path: str) -> Result[int, IoError]` — a Unix domain
    stream socket bound at `path` and listening, non-blocking (std.net's
    `listen_unix` is the `Listener` for async code). An existing path is
    `IoError("listen_unix_fd p: Address already in use (os error
    48)")` (98 on Linux): remove a stale one first
  - `connect_unix_fd(path: str) -> Result[int, IoError]` — a blocking
    socket connected to `path`; nothing listening there is an `IoError`
    (no such file, or connection refused)
  - `accept_fd(fd: int) -> Result[Option[int], IoError]` — the next
    connection of a listening socket, blocking; `None` when none waits
    on a non-blocking listener, or one was aborted before it was taken
  - `open_fd(path: str, mode: str = "r", perm: int = 0o600, follow: bool
    = true) -> Result[int, IoError]` — a file as a descriptor (Python's
    `os.open`), for `read_at` and `write_at`: `"r"` reads, `"r+"` reads
    and writes an existing file (never truncated), `"x"` creates a new
    file with the permission bits `perm` (less the umask) and writes it;
    an existing path there, a link included, is an `IoError`. `follow =
    false` refuses a symbolic link as the last component (`IoError`,
    ELOOP). Another mode panics
  - `read_at(fd: int, offset: int, n: int) -> Result[list[uint8],
    IoError]` — at most `n` bytes at `offset` (Python's `os.pread`; `[]`
    at the end of the file); the descriptor's position is left alone
  - `write_at(fd: int, b: list[uint8], offset: int) -> Result[none,
    IoError]` — all of `b` at `offset` (Python's `os.pwrite`, repeated
    until all is written)
  - A write to a pipe or socket whose reader is gone is
    `IoError(".. Broken pipe (os error 32)")`: `write_fd` ignores
    SIGPIPE from its first call, and the sockets made here raise none
    where the system lets a socket say so (macOS, the BSDs)
- `exe_path() -> Result[str, IoError]` — the running executable's
  absolute path, links resolved: the program's own after `pat build`,
  the `pat` executable under `pat run` (`argv()` holds the arguments
  alone)
- `getpid() -> int` — this process's id (Python's `os.getpid`)
- `setsid() -> Result[int, IoError]` — start a new session (Python's
  `os.setsid`) that this process leads, in a new process group, with no
  controlling terminal: the terminal or ssh connection that started it
  no longer sends it SIGHUP. The session's id (this process's); a
  process that already leads a process group gets `IoError("setsid:
  Operation not permitted (os error 1)")`
- `signal_process(pid: int, sig: int) -> Result[none, IoError]` — send a
  signal by process id (Python's `os.kill`; 0 or a negative pid is a
  process group, as `kill`); no such process is `IoError("signal_process
  123: No such process (os error 3)")`
- `process_exists(pid: int) -> bool` — whether a process exists
  (`kill(pid, 0)`): running, or ended and not yet collected by its
  parent; another user's counts. False for a pid of 0 or below
- `interrupt_process(pid: int)` — SIGINT to a process by its id (a
  thread that does not own the `Process` interrupts it)
- `getuid() -> int` — this process's real user id (Python's
  `os.getuid`); compare it with `Conn.peer_uid()` (std.net)
- `env_var(name: str) -> Option[str]` — an environment variable; `None`
  when it is not set, and for a name that holds a NUL (no variable has
  one)
- `set_env(name: str, value: str)`, `unset_env(name: str)` — set or remove an environment variable of
  this process: `env_var` reads it, and the children started from then
  on inherit it (`start_process`'s `env` sets one for a single child).
  An empty name, a name holding `=`, or a NUL panics
  ([a fault](types.md#what-try-catches)). Change
  the environment before starting threads that read it: the C library
  does not guard it against a concurrent change.
- A program that starts a process ignores SIGPIPE: a write to a child
  that ended is an `IoError`. The child has the signal's default (Python's
  `restore_signals`): in `yes | head -1`, `yes` ends without a word.

### On Windows

The functions are the same; the system's own rules show in these places.

- **The program.** A name without `/`, `\` or a drive is looked for in
  `PATH`'s directories and nowhere else: a file of the current directory,
  which Windows's own search starts with, is `.\name`. A name without an
  extension is tried with `.com`, `.exe`, `.bat` and `.cmd`, in this order.
  What `cmd.exe` does itself (`dir`, `echo`) is no program:
  `["cmd", "/c", "dir"]`.
- **The arguments.** A Windows program gets one text and takes it apart. It
  is written by the rules of the C runtime, which C, C++, Rust, Python and
  pat programs follow: each argument reaches them as it was given. A program
  with rules of its own (`cmd.exe`, `msiexec`) reads the text its own way.
- **Batch files.** `cmd.exe` reads the arguments of a `.bat` or `.cmd` file
  before the file does. They are quoted so that `&`, `|`, `<`, `>`, `^`, `!`
  and parentheses are plain characters there. Nothing makes a `"`, a `%` or
  the end of a line safe: an argument that holds one is refused before
  anything starts, `IoError("start x.bat: One or more arguments are not
  correct. (os error 160)")`. So no argument runs a command, where the file
  has it as `%1`, `%*` or `"%~1"`. A file that takes the quotes off and puts
  the bare argument in a command (`echo %~1`) runs what is after a `&` in it:
  write `"%~1"` there. An argument that ends with `\` has it twice in the
  file, as the program that the file hands it to expects.
- **Ending a process.** Windows has no signals. `kill()`, `interrupt()`,
  `interrupt_process` and `signal_process` with HUP (1), INT (2), QUIT (3),
  ABRT (6), KILL (9) or TERM (15) end the process at once, which it cannot
  delay or see; its status is 128 + the number, as elsewhere (137 for
  `kill()`, 130 for `interrupt()`). `signal_process` with 0 asks whether the
  process exists; another number, and a negative pid (a group), are an
  `IoError` (os error 50). What the child started goes on, as elsewhere;
  `run_process` with a `timeout` ends both, by a job object that holds the
  child and all it starts from its first instruction (a Ctrl-C of the console
  reaches them).
- **The exit status** has 32 bits: a program that Windows stopped for a
  fault has its code (`3221225477`, 0xC0000005, for an access violation).
- **What a child inherits** is its three streams and `pass_fds`, by a list
  given at its start, also when several tasks start children at once. The
  descriptors of `pass_fds` have the same numbers in a child whose C runtime
  takes them (pat programs, and C programs by `_open`'s numbers); a socket,
  whose number is above 2**30, in a pat program.
- **Raw descriptors.** `poll_fds` waits on sockets, pipes and a console. A
  file is always ready. `set_blocking` is for pipes and sockets; on a file
  it changes nothing. `perm` of `open_fd` has no meaning. `open_fd` opens no
  directory.
- `setsid()` is an `IoError` (os error 50): a program that outlives the
  console is started without one. `getuid()` panics, as a user has no number.
- An error has Windows's text: a missing program is `The system cannot find
  the file specified. (os error 2)`, a write to a child that ended `The pipe
  is being closed. (os error 232)`. A Unix domain socket takes one more write
  after the other end closed; the next one is an error (os error 10054).
- `env_var`, `set_env` and `env` take a variable's name in any case.

## std.pty — a program on a pseudo-terminal

Compiled modes (`pat run`, `patc`), macOS and Linux; the interpreter
reports the names as unknown. What a terminal emulator does with a
shell: the program leads its own session, the pty is its controlling
terminal and its stdin, stdout and stderr, so it gets SIGWINCH on a
resize and SIGINT when ^C is typed.

- `start_pty(argv: list[str], cols: int = 80, rows: int = 24, cwd: str =
  "", env: dict[str, str] = {}) -> Result[Pty, IoError]` — start a
  program (found on PATH when its name has no slash) on a new pty of
  `cols` x `rows`, in `cwd` ("": this directory), with this process's
  environment and `env` set over it (`TERM` among them: the program
  reads it to know what the terminal understands); the signals at their
  defaults. A program that does not start is `IoError("start x: No such
  file or directory (os error 2)")`; the arguments and variables are held
  to `start_process`'s rules
- `Pty`: `pid`
  - `read(n: int) -> Future[str]` — up to `n` bytes of what the program
    wrote (`""` at the end: the program closed the terminal, it ended);
    a read may end inside a UTF-8 character. `read_bytes(n: int) ->
    Future[list[uint8]]` — the same as they are (`[]` at the end)
  - `write(s: str) -> Future[none]`, `write_bytes(b: list[uint8]) ->
    Future[none]` — all of it, as typed on the terminal (`"\x03"` is
    ^C: SIGINT to the program's foreground group)
  - `resize(cols: int, rows: int) -> Result[none, IoError]` — the
    terminal's size; the program gets SIGWINCH
  - `wait(self) -> int` — its exit status (128 + the signal that ended
    it), blocking the thread: read its output to the end first (a
    program whose output fills the terminal waits for it to be read;
    after `hangup()`, what it still writes is dropped meanwhile);
    `poll(self) -> Option[int]` — the same without waiting, None while
    it runs; `kill()` (SIGKILL), `interrupt()` (SIGINT), `hangup()`
    (SIGHUP to it and its process group, what closing the terminal
    sends, the pty left open; from then on a read returns what is left,
    then the end, even while a process of another group, a shell's
    job, holds the terminal; a write that would wait fails)
  - The methods but `close` take a shared pty: an `Arc[Pty]` serves a
    task that reads and the loop that writes and resizes; its exit
    status, once known, is the same for every holder
  - `close()` — close the terminal (the program gets SIGHUP); a read or
    write after it panics with `RuntimeError: read: the pty is closed`,
    [a fault](types.md#what-try-catches). A pty is closed when its last
    holder drops it.
- Reads and writes go through the event loop as a socket's do: an
  operation that would block suspends the running coroutine.

## std.python — embedding Python

- `py_run(code: str) -> Result[none, ValueError]` — run statements
  in Python's `__main__`; state persists across calls.
- `py_eval(expr: str) -> Result[str, ValueError]` — evaluate an
  expression in `__main__` and return `str()` of its value.
- `py_set_array(name: str, a: ndarray[T, N]) -> Result[none,
  ValueError]` — copy `a` (a view too) into a new NumPy array of T's
  dtype and bind it to `name` in `__main__`. Needs numpy in the embedded
  Python; a `bfloat16` array has no NumPy dtype (an `Err`).
- `py_eval_array(expr: str) -> Result[ndarray[T, N], ValueError]` —
  evaluate an expression whose value exposes a C-contiguous buffer of T's
  elements and rank N (a NumPy array, `array.array`, a `memoryview`);
  T and N come from the expected type (`var a: ndarray[float, 2] =
  py_eval_array("m")?`). The array is read-only (`.clone()` makes a
  writable copy) and stays valid after Python drops its own names for
  the value. Compiled programs borrow the buffer without copying, the
  interpreter copies it, so a later in-place change made by Python is
  seen by a compiled program only. Another dtype, rank or layout is an
  `Err` naming the fix (`np.ascontiguousarray(x, dtype=np.float64)`).
- A Python exception comes back as the `Err`: a `ValueError` whose
  message is the exception's text (`division by zero`); nothing is
  printed by Python.
- libpython is loaded at run time, on the first call: from
  `PAT_LIBPYTHON` if set, else from the locations the `python3` on the
  PATH reports (`sysconfig`). No build-time dependency on Python. Python
  3.12 or later. The same in the interpreter and in compiled programs.

## std.ptr

- `ptr[T]` — raw, non-owning; `null() -> ptr[T]`; `is_null(self) -> bool`;
  `==` compares addresses; displays as `<ptr>` / `<null>`; `Copy`
- `own ptr[T]` — owning; freed on drop (the C allocator); passing it to
  an `own ptr` parameter of a C function hands it over (no double free)
- With `PAT_DEBUG_PTR=1` in the environment, every `p[i]` / `p[i] = v`
  in a compiled program first checks for a null pointer and panics
  (`RuntimeError: access through a null pointer`, as the interpreter
  always does) instead of faulting; the check is off by default.
- `ptr[T]` is a sequence of `T` values in memory, each at `T`'s width:
  1, 2 or 4 bytes for the fixed-width types of that size, N lanes packed
  for a `simd[T, N]` (N times T's width), C's size for a `@c_layout`
  class (below), 8 for every other type (a box type's element is its
  reference). Inside `unsafe`:
  - `alloc(n: int) -> ptr[T]` — room for `n` values, zeroed, from the C
    allocator (`T` is the expected type's: `var p: ptr[int] = alloc(8)`,
    `self.p = alloc(8)`, or its uses', or the one the call names,
    `alloc[uint8](n)`, as `ptr_at[T](a)`, `null[T]()` and
    `static_alloc[T](n)` do; where nothing gives it, a compile error);
    `alloc(0)` is room for one. A size whose bytes overflow, or no
    memory, panics `RuntimeError: out of memory`, and so do the containers
    that grow.
    `static_alloc` below is its counterpart for memory of the program's
  - `p[i]` — the value at index `i`; for a box type, a new reference to
    it (of a `@copy` class, stored or bound it is a copy). `p[i] = v`
    stores `v` (a box type's reference moves in; the value the slot held
    is not released: the program manages what it stores);
    `p.take(i) -> T` moves the value out (a box type's reference is the
    caller's: the slot no longer counts as holding it)
  - `p.read_volatile(i: int) -> T`, `p.write_volatile(i: int, v: T)` —
    the value at index `i` read or written by an access of memory that is
    part of what the program does: a device's register, a word another
    agent changes. Each is made exactly once where it is written, as one
    access of T's width, whether or not its value is used, known or the
    same as before: a loop that waits on a word reads it at each turn.
    Volatile accesses keep their order among themselves and with the
    calls of `extern "C"` functions; the other accesses (`p[i]`, a
    variable's) may be moved past them. The order is the one of the
    processor's instructions: a barrier (`dmb`, `mfence`) is a C
    function's, and a volatile access is no atomic operation between
    threads (std.sync has those).
    `T` is `int`, `float`, `float32`, an integer of a fixed width or a
    `ptr`; any other is a compile error (a `bool` or a `char` takes 8
    bytes here: the integer of the word's width takes its place). The
    address is a multiple of T's width, on every target; any other is
    undefined behaviour, a `RuntimeError` in the interpreter
  - `p.resize(n: int) -> ptr[T]` — the values moved to room for `n`
    values, at least one (C `realloc`; the room past the old values is
    not zeroed); a size whose bytes overflow, or no memory, panics
    `RuntimeError: out of memory`. `p` is no longer valid, but for an
    `own ptr`: it follows the values to the new room and keeps owning
    them (the drop frees the new room, once)
  - `p.free()` — gives the memory back (the values in it are not
    released). An `own ptr`'s free ends its ownership: `p` is null
    after it and the drop frees nothing more. The free of a null
    pointer does nothing
  - `p.offset(n: int) -> ptr[T]` — the address of the value at index `n`
  - `p.prefetch(i: int)` — a hint that the value at index `i` will be
    read soon: compiled programs ask the processor to load its cache line
    (release builds; the interpreter and development builds do nothing).
    It reads nothing itself, so any index is allowed
  - `p.to_str(n: int) -> str` on a `ptr[uint8]` — a new string of the
    first `n` bytes, copied; they are UTF-8 (the interpreter checks;
    otherwise undefined behaviour)
  - `p.to_bytes(n: int) -> list[uint8]` on a `ptr[uint8]` — a new list
    of the first `n` bytes, copied at once (`[]` when `n <= 0`)
  - `p.parse_float(i: int, j: int) -> Option[float]` on a `ptr[uint8]` —
    the float the bytes `i` to `j` spell, all of them, with no string
    made (a field of a table read in place): `[+-]`, digits with at most
    one `.` and at least one digit, then an optional exponent `e` or `E`,
    `[+-]`, digits; or `[+-]` `inf`, `infinity` or `nan` in any case
    (the quiet NaN, of either sign). The value is `float(s)`'s, correctly
    rounded. `None` for any other range: the empty one (`j <= i`), a
    blank anywhere, `NA`, `1_000`, `0x10` — where `str.parse_float`
    takes Python's `float()` grammar, blanks around included
  - `p.addr() -> int` — the address; `ptr_at(a: int) -> ptr[T]` — the
    pointer at an address (`T` the expected type's). The address may be a
    `uint64`, the ones above 2^63 included; `uint64.wrapping(p.addr())` is
    a pointer's
  - `p.meta(i) -> T`, `p.data(i) -> T`, `p.set_data(i, x)` — `p[i]` and
    `p[i] = x` with a memory class, a promise the compilers act on: a
    `meta` read (a word of a runtime structure, such as an array's
    header) never reads memory a `data` access (an array's element)
    touches (the compiled code's reads and writes of a class's fields
    are `data` accesses). LLVM then keeps such words in registers
    across element and field writes (runtime/std/array.pat's indexing,
    runtime/core/list.pat's). Breaking the promise is undefined
    behaviour
- `static_alloc(n: int, align = N) -> ptr[T]` — memory that is part of the
  program: room for `n` values, zeroed, its address a multiple of `align`,
  there from the start to the end of the program.

  ```pat
  from std.ptr import static_alloc

  PAGE = 1 << 12
  TABLE: ptr[uint64] = static_alloc(512, align = PAGE)
  var next: ptr[uint8] = static_alloc(PAGE * 4)
  ```

  - It is the whole value of a binding at the module's top level, with or
    without `var`; `T` is the binding's type's. Anywhere else is a compile
    error (`alloc` makes memory while the program runs). Each one is a
    region of its own, in every module
  - `n` and `align` are constant expressions (spec/style.md, "Globals"):
    literals, module constants bound above, arithmetic on them. `n` is at
    least 1, and the region at most 1 GB
  - `align` is a power of two up to 2 MB, at least the natural alignment of
    `T`, which it is by default: `T`'s width, a simd's lane's, a
    `@c_layout` class's own
  - `T` is a type of which zeros are a value, held in place: `int`,
    `float`, `bool`, `char`, `float32`, an integer of a fixed width, a
    `ptr` (null), a `simd`, a `@c_layout` class. A type held by reference
    (a `str`, a list, another class) is a compile error
  - the declaration needs no `unsafe`; the accesses do, as any pointer's
  - the memory takes no room in an executable's file, and is never given
    back: `free` and `resize` of it are undefined behaviour, a
    `RuntimeError` in the interpreter
  - without an operating system its address is the link's
    (spec/tooling.md)
- `ptr_of(TABLE) -> ptr[T]`, inside `unsafe` — the address of a module's
  constant table, where the program has it: nothing is copied, and every
  call gives the same address.

  ```pat
  from std.ptr import ptr_of

  FONT: list[uint8] = [0x18, 0x3C, 0x66, 0x7E]
  HELLO = "hello\n"

  def main():
      """Print a byte of each table."""
      unsafe:
          print(ptr_of(FONT)[1], ptr_of(HELLO)[0])
  ```

  - `TABLE` is the name of a binding without `var`, made once by a
    statement of a module's top level itself, to a constant value: a list of
    constant expressions (spec/style.md, "Globals") or one repeated
    (`[0] * 64`), a string literal, `list("…")`, `encode_utf8("…")`,
    `embed_str("path")` or `embed_bytes("path")`, of any size, or another
    name of such a string. Any other argument is a compile error that says
    why
  - `T` is the list's element type: `int`, `float`, `bool`, `char`,
    `float32` or an integer of a fixed width, each at its width in memory
    (above). A string gives a `ptr[uint8]` to its UTF-8 bytes,
    `TABLE.byte_len()` of them
  - the address is a multiple of 8. An empty table has one too, not null,
    with nothing to read there
  - the table is there from the start to the end of the program, ahead of
    its own statement too. A write to it, `free` and `resize` are undefined
    behaviour
- `@c_layout class C` — a C structure in memory: its fields at the places
  the C compiler of the target gives them, each at a multiple of its own
  alignment, the size a multiple of the largest one. A `ptr[C]` reaches it,
  and its fields are read and written in place.

  ```pat
  from std.ptr import static_alloc

  @c_layout
  class Frame:
      """What an exception saves.

      x: the registers.
      esr: why.
      far: the address at fault.
      """
      x: array[uint64, 31]
      esr: uint64
      far: uint64

  FRAMES: ptr[Frame] = static_alloc(4)

  def skip(f: ptr[Frame]):
      """Answer 0.

      f: a frame.
      """
      unsafe:
          if f[0].esr != uint64(0):
              f[0].x[0] = 0
              f[0].x[1] += 1
              FRAMES[1] = f[0]
  ```

  - A field is an `int`, a `float`, a `float32`, an integer of a fixed
    width, a `ptr[T]`, another `@c_layout` class (in place, as C nests
    one), or an `array[T, N]` of these: `N` values one after the other,
    `N` a constant expression (`array[array[int32, 3], 2]` is C's
    `int32_t m[2][3]`). `array` is a type for these fields alone. Any
    other field is a compile error; C's `_Bool` and `char` are a `uint8`
  - a pointer is 8 bytes in every mode, as a `ptr[ptr[T]]`'s element. On
    wasm32, where C's is 4, a structure with a pointer differs from C's:
    there, a C pointer in a structure is a `uint32` field
  - `@c_layout(packed = true)` puts each field right after the one before,
    as GCC's `packed` (a class nested in it keeps its own layout);
    `@c_layout(align = N)` raises the alignment, and the size to a multiple
    of it, as `aligned(N)`: a power of two, a constant expression, up to
    2 MB, and at least the fields' own. Both may be given
  - the class has fields only: no methods, no type parameters, no default
    values, no other decorator. It is at most 1 GB
  - `p[i].f`, `p[i].f = v`, `p[i].f += v`, `p[i].a[k]`, `p[i].inner.f`:
    each is an access of the one field, at its width, with no call. A
    literal `k` outside the array is a compile error; any other index is
    unchecked, as `p[i]`'s. In a packed class, a field that may be off its
    natural alignment is read and written at any address: by bytes on a
    processor that asks for alignment (spec/tooling.md)
  - `q[j] = p[i]` copies the structure's bytes, and `q[j].f = p[i].f` a
    nested one's or an array's, of the same type; the two may overlap.
    That is the one use of a whole one: it is memory and no value, so a
    variable, a parameter, a list or a function's result holds a `ptr[C]`,
    and `C(…)` is a compile error (`alloc(1)` and `static_alloc(1)` give
    zeroed ones)
  - `p.offset(n)`, `p.resize(n)`, `alloc(n)` and `static_alloc(n)` count in
    structures. An `extern "C"` function takes and gives a `ptr[C]` as a
    `struct C *`
- `size_of(C) -> int`, `offset_of(C, "field") -> int` — the size of a
  `@c_layout` class, and where a field of it starts, in bytes
  (`"inner.f"` for one of a nested class). They are constant expressions: an
  argument of `static_alloc`, an array's length, a module constant.
  The pointer to a field is `ptr_at` at its address, for a volatile access
  or a C function:

  ```pat
  from std.ptr import offset_of, ptr_at

  @c_layout
  class Uart:
      """A device's registers.

      data: a byte to send.
      status: what the last one did.
      """
      data: uint32
      status: uint32

  def status(p: ptr[Uart]) -> uint32:
      """Read the register, once.

      p: the device.
      returns: its status.
      """
      unsafe:
          var r: ptr[uint32] = ptr_at(p.addr() + offset_of(Uart, "status"))
          return r.read_volatile(0)
  ```
- no bounds are checked: an index outside what was allocated, a freed
  pointer, or a box element read before it is stored is undefined
  behaviour, as in C. The interpreter panics with a `RuntimeError`
  where it can tell: an access through a null pointer, address
  arithmetic that overflows, and an access after a `free`: it keeps
  one address for every copy of a pointer value, so a free nulls them
  all (and a resize moves them all). A box element read before it is
  stored is `none` there, and `text_ptr()` keeps its string alive

## std.dataframe — columnar data frames (phase 1: eager, delimited text, in memory)

A `DataFrame` is named columns of equal length (R's `data.frame` shape,
Arrow's columnar layout); each `Column` is a kind tag ("int", "float",
"str", "bool") plus the cells in the matching list. A column has no
null: a missing field is NaN in a float column and `""` in a str column.
Compiled with a program that names any of these; works in the
interpreter too (see docs/design/dataframe.md for the benchmark and the
phased plan).

Expressions are `DfExpr` trees: `column("name")`, arithmetic operators
(`+ - * / % & |`, both sides `DfExpr`; `~e` is the negation of a bool
expression), comparisons as methods (`.eq .ne .lt .le .gt .ge`, taking a
`DfExpr`), literals via `lit_i` / `lit_f` / `lit_s` / `lit_b`,
aggregations as methods named with `.alias("...")`. The operators `==`,
`!=`, `<`, `<=`, `>`, `>=`, `and`, `or` and `not` on a `DfExpr` are
compile errors naming the method or the operator to write (as for any
class whose own `eq`, `lt`, ... methods build a value of the class).

- **Missing cells**: `.is_na()` is a bool expression, true for a NaN of a
  float column and for `""` in a str column; `.fillna(e)` takes `e`'s
  cell (a literal's or an expression's) where the cell is missing. An int
  and a bool column have no missing cell: `is_na` is false there and
  `fillna` leaves the column as it is. A str column does not tell an
  empty text from a missing one
- **Aggregations**: `.sum()`, `.mean()`, `.count()`, `.min()`, `.max()`,
  `.median()`, `.sd()`, `.variance()` (`var` is a keyword), over a group
  or the whole frame. `median`, `sd` and `variance` take a numeric column
  and give a float; `sd` and `variance` are the sample's (divided by
  n - 1: R's `sd` and `var`, pandas' `std` and `var`). A NaN cell is
  missing, as in pandas: the aggregations skip it. The sum of no value is
  0, its mean, min, max and median NaN; `count` counts the others; the
  `sd` and `variance` of fewer than two values are NaN. `describe` leaves
  NaN out

- `read_df(path: str, only: list[str] = [], sep: str = ",", na_values:
  list[str] = default_na_values(), header: bool = true) -> DataFrame
  throws IoError, ValueError` — a delimited file read as pandas'
  `read_csv(path, sep=sep)` reads it (pandas 3.1, its C engine at its
  defaults), each case below equal to pandas' frame: the same columns,
  names, types and cells (a float's bits included), but where it says
  otherwise. `only` reads those columns, in that order (pandas'
  `read_csv(path, usecols=only)[only]`). `read_table(path, only,
  na_values, header)` is `read_df` with `sep="\t"` (pandas'
  `read_table`)
  - **Separator**: one ASCII character other than `"`, `\n` and `\r`:
    `,`, `\t`, `;`, `|`, a space (each space separates: two in a row
    make an empty field, as pandas' `sep=" "`); another `sep` raises
    `ValueError`
  - **Records**: a record ends at an unquoted `\n`, `\r\n` or lone
    `\r`; an empty line and a line of spaces and tabs (other than the
    separator) are skipped; a UTF-8 byte-order mark at the start of the
    file is dropped; the last record may lack its line break
  - **Quotes** (RFC 4180, pandas' `QUOTE_MINIMAL` with `doublequote`): a
    field that starts with `"` runs to the next `"` not followed by
    another; `""` inside it is one `"`; separators and line breaks inside
    it are text; what follows the closing quote up to the separator is
    appended (`"ab"cd` is `abcd`); a `"` inside an unquoted field is text
    (`ab"c`). A quote left open at the end of the file raises
    `ValueError` (pandas' ParserError). A quoted field is typed as an
    unquoted one (`"3"` is the int 3, `""` is missing)
  - **Header**: with `header=true` the first record names the columns;
    an empty name is `Unnamed: i` (i the field's place from 0), a
    repeated one `a.1`, `a.2` (a suffix a later name of the header holds
    is passed over: `a,a,a.1` gives `a`, `a.2`, `a.1`). With
    `header=false` (pandas' `header=None`) the columns are `"0"`, `"1"`,
    ... (pandas' ints 0, 1, ...) and the first record is data. The
    header's field count is the column count. A record with fewer fields
    has the others missing; a record with more raises `ValueError`
    naming the record (pandas raises the same, except when every record
    of a header-plus-one file has one more field: pandas then makes the
    first an index, which a DataFrame does not have)
  - **Missing fields**: a field equal, byte for byte, to one of
    `na_values` is missing. `default_na_values()` is pandas' list:
    `""`, `#N/A`, `#N/A N/A`, `#NA`, `-1.#IND`, `-1.#QNAN`, `-NaN`,
    `-nan`, `1.#IND`, `1.#QNAN`, `<NA>`, `N/A`, `NA`, `NULL`, `NaN`,
    `None`, `n/a`, `nan`, `null`. `na_values=[]` is pandas'
    `keep_default_na=False`; another list is pandas'
    `na_values=list, keep_default_na=False`; to add words to pandas'
    list, extend `default_na_values()`
  - **Types**, from the fields that are not missing, over the whole
    column: every one an int (an optional sign and digits within int64's
    range, spaces and tabs around allowed: ` 7 `, `+12`, `00012`) makes
    an int column, a float column when a field is missing (NaN there);
    ints and floats make a float column; every one `true` or `false` in
    any case (no blank around) makes a bool column, a str column of the
    fields' texts when a field is missing (pandas: an object column of
    True, False and NaN); a column whose fields are all missing is a
    float column of NaN (a str column when the file has no record); any
    other field makes the column str, its cells the fields' texts, `""`
    where missing (pandas: NaN in an object column). An int beyond int64
    makes its column str (pandas: uint64 up to 2^64 - 1, an object
    column beyond)
  - **Floats**: an optional sign, then digits with at most one `.` and at
    least one digit (`5.`, `.5`), then an optional exponent (`e` or `E`,
    an optional sign, digits); or `inf` or `infinity` in any case, signed;
    spaces and tabs around allowed. The value is `float(s)`'s, correctly
    rounded (`1e400` is inf, `1e-400` 0.0, `4.9e-324` the least subnormal,
    `-0` in a float column -0.0); pandas' default (`float_precision=None`)
    gave the same bits on every field of the reference files. `nan` in
    any case, signed, outside `na_values` is a float with its sign
    (`-NAN` is 0xfff8000000000000; pandas makes such a column str)
  - **Reading** (compiled modes): the file is read into memory in 8 MB
    blocks by tasks (pread), cut into chunks of about 1/48 of the file
    (64 KB at least) that start at a record (past a `\n`; in a file
    holding a `"`, found by following the records from the start, so a
    quoted line break never splits a chunk), and each chunk is parsed by
    a task. A chunk keeps a numeric or bool column's values as it reads
    them, so a numeric table is tokenized once and its text freed before
    the frame's columns are built; a str column is tokenized again. The
    frame equals a single pass's on any thread count, wasm (one thread)
    included. The interpreter parses the text in one pass, in pat
  - `IoError`: the file cannot be read, or a str cell or a header name
    is not UTF-8. `ValueError`: as above, and a name of `only` that is
    not a column
- `write_df(df: DataFrame, path: str) -> none throws IoError` — a
  header row, then the rows, tab-separated when the path ends in `.tsv`
  or `.tab` and comma-separated otherwise; a NaN cell is an empty field
  (pandas' `to_csv`), which read_df reads back as NaN
- `DataFrame.height: int`, `.names: list[str]`, `.schema() ->
  list[str]`, `.column(name) -> Option[Column]` (`None` for a missing
  name: `df.column("x").unwrap()`, or `match`), `.columns() ->
  list[Column]` (every column, in the order of `names`): both give the
  frame's rows, `height` cells each
- `DataFrame.cols: list[Column]` is the storage: the columns as they were
  read or computed, which the frames that `filter`, `sort`, `head` and
  `join` return share with their source. Those frames keep a list of the
  rows they select beside it, so `df.cols[i]` holds the source's rows, in
  the source's order: read a frame's cells with `column` or `columns`
- `DataFrame(names, cols, height)` builds a frame. Its shape is checked
  when it is used: one name per column, a known `kind`, and `height`
  cells in each column. A verb raises a `ValueError` naming the column at
  fault; what declares no `ValueError` (`column`, `columns`, `schema`,
  `head`, `drop_columns`, `print`, `write_df`, `write_parquet`) panics
  with the same text
- `Column.kind: str`, `.len()`, `.cell(i) -> str`, `.floats() ->
  list[float] throws ValueError` (int or float cells), `.texts() ->
  list[str]`, `.take(idx)`, `.slice(lo, hi)`
- verbs (all return a new frame): `.filter(e)`, `.select(exprs)`,
  `.with_column(name, e)`, `.agg(keys, exprs)` (group_by + summarise in
  one), `.sort(by, descending = false)`, `.sort_values(by, descending =
  [])`, `.head(n)`, `.join(other, on, how = "inner")`,
  `.drop_columns(names)` (not `drop`: that name is a destructor)
  - **sort** is pandas' `sort_values(kind="stable")`: NaN last in both
    directions, rows of equal keys in their order, descending too; `-0.0`
    equals `0.0`, `false` comes before `true`, a str is ordered by its
    UTF-8 bytes and `""` is an ordinary value, the least. `sort(...)`
    followed by `head(n)` gives the first n rows of the sort without
    sorting the others
  - **sort_values**`(by: list[str], descending: list[bool] = [])` sorts by
    the first key, the rows equal on it by the second, and so on. `descending`
    holds an entry per key; one entry applies to all of them, and `[]`
    sorts them ascending; another length is a `ValueError`
  - **join** takes one key column present in both frames; its rows are
    those of pandas 3's `merge(on=on, how=how)`, in its order:

    | `how` | rows | order |
    |---|---|---|
    | `"inner"` | the matching pairs | the left frame's, a row's matches in the right frame's order |
    | `"left"` | and the left rows without a match | the same |
    | `"right"` | the pairs and the right rows without a match | the right frame's, a row's matches in the left frame's order |
    | `"outer"` | all of these | by key, ascending, NaN keys last |

    Another `how` is a `ValueError`. The columns are the left frame's, then
    the right frame's without its key; a right column whose name the left
    frame has is named `<name>_r`. The key comes from the side that has it.
    The cells a row has no match for are missing: NaN in a float column, an
    int column with such a cell becoming float; `""` in a str column, a
    bool column with such a cell becoming a str one (`true`, `false`,
    `""`). A NaN key matches a NaN key. An int and a float key compare as
    floats, and the joined key is float for `"right"` and `"outer"` (the
    left frame's type otherwise); keys of other different types are a
    `ValueError`
- `print(df)` shows the first 10 rows as a table

Arithmetic: int op int is int (`/` is float division), mixed numeric is
float, str `+` concatenates, comparisons yield bool. Errors are declared:
a missing column or a type mismatch raises `ValueError`, a bad CSV file
is `IoError`.

## std.table — a table's lines read in byte ranges

The layer under a parallel reader of a large delimited file (a table of
594,866 gene rows by 568 samples, of 20,000 features by 2,000 samples):
its lines read in byte ranges by tasks, each line's place kept, chosen
lines read again, a line's fields read as floats where they lie. Pure
pat over the runtime's stdio and `pread`, in every mode (on wasm the
tasks run one after the other).

- `line_reader(path: str, start: int = 0, end: int = -1) -> LineReader
  throws IoError` — the lines that start in `[start, end)` (`end` -1:
  the file's end), read with pread in blocks of 8 MB and split at `\n`
  with memchr. A line starts at offset 0 or past a `\n`; the first line
  given is the first to start at or after `start`, the last the one that
  starts last before `end`, read whole (past `end`). Readers of ranges
  that meet give every line of the file once, in order: a table is read
  in parallel by handing `byte_ranges` to tasks, a reader each. An empty
  line is a line; a last line without its `\n` is a line
  - `next_line(var self) -> bool throws IoError` — moves to the next line:
    `while r.next_line(): ...`
  - `buf: ptr[uint8]`, `a: int`, `e: int` — the line is `buf[a:e]`, its
    `\n` and the `\r`s before it left out (valid until the next call)
  - `start() -> int` — the line's file offset; `len() -> int` — `e - a`;
    `after() -> int` — the offset past its line break (the next line's
    start; the file's size after a last line without one); `text() ->
    str` — the line copied
  - `close(var self)` — closes the file (dropping the reader does too)
- `byte_ranges(start: int, end: int, k: int) -> list[(int, int)]` —
  `[start, end)` cut into `k` ranges of about the same size that meet
- `byte_reader(path: str) -> ByteReader throws IoError` — a file read
  at offsets: `read_at(var self, at: int, n: int) -> int throws IoError`
  reads `n` bytes at offset `at` into `buf[0:n]` (pread; the bytes read,
  fewer past the end), `read_text(at, n) -> str` the same as a string,
  `close()`
- `index_lines(path: str, start: int = 0, tasks: int = 8) -> LineIndex
  throws IoError` — the offset and length of each line that starts at or
  after `start` (0, or past a header's line break), the file cut into
  `tasks` ranges read by tasks: the same as one pass. `LineIndex.off`,
  `.len: list[int]`, `.count()`, `.lines(js: list[int]) -> list[str]
  throws IoError` (the lines `js` read again, one pread each)
- `scan_floats(buf: ptr[uint8], a: int, e: int, sep: uint8, out:
  ptr[float], n: int, missing: float) -> int` — a line's fields, dense:
  `buf[a:e]` split at `sep`, field `i` (from 0) written to `out[i]` for
  `i < n`, as `ptr.parse_float` reads it, `missing` for a field that does
  not parse whole (empty, `NA`, a blank around); returns the line's field
  count (those past `n` counted). Eight empty fields in a row are passed
  over as one 8-byte word
- `scan_values(buf: ptr[uint8], a: int, e: int, sep: uint8, idx:
  ptr[int], vals: ptr[float], cap: int) -> int` — a line's values,
  sparse: each field that parses whole to a value other than 0 (`-0`,
  `0.0` are 0), its field number in `idx` and its value in `vals`, in
  field order, the first `cap` written; returns their count (those past
  `cap` counted)

A table reader of features in rows (a feature-selection program's) is a
`LineReader` loop over each task's range, a first-line reader for the
sample names, and a `ByteReader` for the selected features' lines: on
the genes table (99,999 lines by 245 samples, 36 MB) it reads as fast
as its own pread and memchr code did, with 1 and 8 threads.

## std.parquet — parquet files for std.dataframe

Compiled programs and `pat run` (runtime/parquet-shim, a Rust library
over arrow-rs, built with pat by build.rs: patc links its archive and the
system libraries it needs — CoreFoundation and libiconv on macOS, libdl,
librt and libpthread on Linux — and `pat run` loads its shared library).
The interpreter raises `IoError`; the wasm target refuses the program.

- `read_parquet(path: str) -> DataFrame throws IoError, ValueError` —
  int64/int32 to int, float64/float32 to float, utf8/binary to str, bool
  to bool; a null or another Arrow type raises `ValueError`. A file
  that does not agree with itself raises `IoError` naming the mismatch:
  data holding more or fewer rows than its metadata declares, a record
  batch whose columns are not the schema's or are shorter than the
  batch, a string whose offsets fall outside its column's data. Each
  batch is checked before it is imported: nothing is stored past the
  rows the metadata declares
- `write_parquet(df: DataFrame, path: str) throws IoError` — the
  columns at the view's rows, snappy, row groups of 1M rows

## std.plot — scientific figures, SVG, PNG and PDF

Pure pat: the same files from the interpreter and every compiled mode.
The gallery (`docs/plot/index.md`, generated by `docs/plot/gallery.pat`)
shows every plot with its code; the design is `docs/design/plot.md`.

```pat
from std.plot import Figure

var fig = Figure(900, 600)  # pixels
var ax = fig.add_axes()  # the caller's axes
ax.scatter(xs, ys, color_by = groups, label = "group")
ax.set_title("Expression")
ax.set_xlabel("length")
ax.set_scale(x = "log")
fig.attach(ax)  # moved into the figure: attach after drawing
fig.savefig("out.svg")  # or .png, .pdf (raises IoError, ValueError)

var grid = fig.subplots(2, 2)  # a fresh grid of axes, row-major
grid[0][0].hist(vals)
# ... draw on each cell, then move every cell in, in reading order:
for row in move grid:
    for a in move row:
        fig.attach(a)

var panels = fig.facet(species, cols = 3)  # one panel per distinct label
for var ax in move panels:
    ax.scatter([xs[i] for i in ax.rows], [ys[i] for i in ax.rows])
    fig.attach(ax)
fig.axes[0].set_xlabel("length")  # one for the whole grid
```

- `Figure(width, height)`: `.add_axes() -> Axes`, `.subplots(rows,
  cols) -> list[list[Axes]]`, `.facet(labels, cols = 0, scales =
  "fixed") -> list[Axes]`, `.attach(a: own Axes)`, `.set_theme("bw" |
  "grey" | "minimal" | "classic")`, `.set_palette("hue" | "okabe" |
  "tab10")`, fields `base` (font size, 14.0) and `scale` (PNG pixels per
  figure pixel, 2.0), `.savefig(path) throws IoError, ValueError`,
  `.svg() -> str throws ValueError` (the SVG text `savefig` writes).
  `savefig` raises `ValueError` when no axes is attached, or more than
  the grid has cells. A grid's cells are drawn in place
  (`grid[0][0].bar(...)`) and attached by the loop above, `for row in
  move grid: for a in move row: fig.attach(a)`, which moves each cell
  out of the grid moved whole (an element is not moved out by index,
  `move grid[i][j]`).
- `facet(labels, cols, scales)` (ggplot2's `facet_wrap`) returns one
  axes per distinct label, in first-seen order. Its `rows` are the
  indices of the observations that have the label: draw them, then
  attach the panel. The label is the strip above the panel. `cols = 0`
  takes 1 row up to 3 panels, 2 up to 6, 3 up to 12, then about a
  square.
  - Ranges and categories are shared, and only the outer panels label
    their ticks. `scales = "free"`, `"free_x"` or `"free_y"` gives each
    panel its own range on both axes, x or y, with its labels.
  - Groups have one color and one legend entry over all the panels, and
    a colorbar one range. An explicit `colors` list is for the groups
    of all the panels together.
  - The title, the subtitle, the axis labels and the legend's position
    are the figure's: the first panel that sets one gives it
    (`fig.axes[0].set_title(...)` after attaching). So are a shared
    axis's limits and ticks, and the x tick angle; a shared axis is
    logarithmic when one panel's is.
  - A strip title wider than its panel ends in `…`. `km` is drawn
    without its risk table. Heatmaps whose rows or columns differ, or
    are clustered in another order, are labeled panel by panel.
- The formats: `savefig` takes `.svg`, `.png` or `.pdf`, one drawing
  written three ways. A PDF is one page of vector operators (paths,
  dashes, clipping, opacity), 96 figure pixels per inch, its streams
  deflated; it holds neither a date nor a random identifier, so the same
  figure gives the same bytes.
- Text: the SVG holds it as written (the viewer's Helvetica or Arial
  draws it); the PNG draws it with the embedded Arimo outlines (metric-
  compatible), which cover ASCII, Latin-1 (French, German, Spanish,
  Portuguese, Nordic letters, « » ¿ ¡ °), Œ œ Ÿ, ‘ ’ “ ” „ ‹ › … € ‰ • ′ ″,
  the thin and narrow no-break spaces, the minus sign, × ± ≤ ≥ · – —,
  the Greek letters αβγδΔκλμσχ and the superscript digits; any other
  character draws as `?` in the PNG. The PDF embeds the same outlines as
  a TrueType font holding the figure's characters, with their Unicode
  values: it looks like the PNG, and its text is selected, copied and
  searched as it was written, the characters drawn as `?` included. A
  control character is U+FFFD in the SVG and in the PDF's text.
- Values that are NaN or infinite: a line breaks at such a point, a
  mark is left out, a heatmap's cell is grey, `hist` skips it, and the
  automatic ranges ignore it.
- Colors are packed `0xRRGGBB` ints; a layer left without `color` takes
  the palette's next. `colormap(name) -> list[int]` gives a colormap's
  256 colors (`"viridis"`, `"magma"`, `"inferno"`, `"plasma"`, `"rdbu"`,
  `"gray"`).
- `Axes` layers, each a method appending a `Layer` to `ax.layers` (the
  docstrings give every keyword):
  - lines and points: `line`, `scatter` (`color_by` and `shape_by`
    groups, `marker`; above 20k ungrouped points it bins), `errorbar`, `ribbon`, `regplot` (least squares with
    its band), `hexbin`, `axhline`, `axvline`
  - distributions: `hist`, `density`, `ridges`, `box`, `violin`,
    `compare(a, b)` (a significance bracket between two categories)
  - categories: `bar` (`groups`, `position = "dodge" | "stack" | "fill"`, `err`),
    `waterfall`, `dotplot`
  - matrices: `heat` (optional row / column clustering), `corr`
  - omics: `ma_plot`, `volcano`, `manhattan`, `qq`, `pcoa` (with
    `pcoa_from_dist(dm, k)`), `tree` (a `PhyloTree`), `upset`, `venn`,
    `alluvial`
  - clinical: `km` (Kaplan-Meier with risk table and log-rank p;
    `risk_label` titles the table, "Number at risk", and `pval_label`
    precedes the p-value, "Log-rank"),
    `forest`, `swimmer`, `roc`, `radar`
  - annotations: `text(x, y, s, color, size, ha, va, bold, angle)`,
    `annotate(s, xy, xytext, ...)` (a text and an arrow from it to
    `xy`), `segment(x0, y0, x1, y1, color, width, dashed)`, `arrow(x0,
    y0, x1, y1, color, width)`, `axhspan(y0, y1, color, alpha)`,
    `axvspan(x0, x1, color, alpha)` (a shaded band)
- `scatter`'s point shapes: `marker` is `"circle"` (the default),
  `"triangle"`, `"square"`, `"diamond"`, `"triangle_down"`, `"plus"`,
  `"cross"`, `"open_circle"`, `"open_triangle"`, `"open_square"`,
  `"open_diamond"` or `"open_triangle_down"`. At a given `size` the
  filled ones have the area of the circle of that radius, and an open one
  has its filled one's outline.
  - `shape_by` gives a group label per point: the sorted groups take the
    markers in the order above, or those of `markers`. With `shape_by`
    the same list as `color_by`, one legend shows both; otherwise the
    shapes have their own, titled `shape_label` (or `label`, without
    `color_by`).
  - Without `color_by` or `shape_by`, more than 20,000 points are drawn
    as binned cells, whatever the marker; with either, every point is
    drawn.
  - An unknown marker, a `shape_by` that is not one label per point, or
    more than 12 groups without `markers`, raises `ValueError` at `svg`
    or `savefig`.
- Annotations are layers, drawn in call order at data coordinates; on a
  categorical axis the categories are at 0, 1, 2..., and on a heatmap
  column j and row i (from the top) at (j, i).
  - `ha` (`"left"`, `"center"`, `"right"`) and `va` (`"bottom"`, the
    baseline, `"middle"`, `"top"`) name the part of the text at the
    point; the default is its center, as ggplot2's `geom_text`. `size`
    is in pixels (0: the tick labels' size) and `angle` in degrees,
    counterclockwise.
  - The automatic ranges include them. With explicit limits, a text
    whose point is outside, or an `annotate` whose `xy` is, draws
    nothing; a segment, an arrow and a band are cut at the panel's edge
    (an arrow whose end is cut has no head).
  - On a log axis, a text, segment or arrow with a coordinate at or below
    0 draws nothing. A band's end at or below 0 on a log axis, or an
    infinite one on any, is the panel's edge.
- `Axes` settings: `set_title`, `set_subtitle`, `set_xlabel`,
  `set_ylabel`, `set_scale(x, y)` (`"linear"` or `"log"`), `set_xlim`,
  `set_ylim`, `show_legend(position)` (`"right"`, `"none"`, or inside:
  `"topright"`, `"topleft"`, `"bottomright"`, `"bottomleft"`),
  `set_xticks(at, labels)`, `set_yticks(at, labels)`,
  `set_xtick_angle(degrees)`.
- `set_xticks(at: list[float], labels: list[str] = [])` places the ticks
  and their grid lines, in data units, on linear and log axes alike;
  without labels the positions are written as numbers. An empty `at`
  draws no ticks. A position outside the limits, or at or below 0 on a
  log axis, is not drawn. Labels that are not one per position raise
  `ValueError` at `svg` or `savefig`.
- `set_xtick_angle(degrees)` turns the x tick labels, from 90 (read
  upward) through 0 (level) to -90 (read downward), and the margins grow
  to fit; another value raises `ValueError` at `svg` or `savefig`.
  Without it, category names that do not fit side by side are drawn at
  45 degrees.

## std.stats — statistics, compositional transforms, distances

Each function computes what its reference computes (R 4.6 first, then
vegan / GUniFrac / scipy), checked on 276 recorded cases
(tests/stats_expected.txt from tools/stats_refs.R; examples/stats.pat).
Values come in as lists; a data frame's column hands its cells over
with `floats()` / `texts()`, and `std.dataframe` runs whole analyses
(below). Design: docs/design/stats.md.

- Descriptive: `mean`, `variance` and `sd` (n - 1), `median`,
  `quantile(xs, p, kind = 7)` (R's types 1-9), `iqr`, `mad` (x 1.4826),
  `rank` (ties averaged), `cor(a, b, method)` (`"pearson"`,
  `"spearman"`, `"kendall"` tau-b).
- Distributions, R's names and tails (`lower = false` for the upper
  tail, computed directly): `dnorm pnorm qnorm pt qt pchisq qchisq pf qf
  pbeta qbeta pgamma dbinom pbinom dpois ppois dhyper phyper`. `pnorm`
  and `qnorm` are approximations (pnorm through the incomplete gamma
  function, qnorm Acklam's refined by a Halley step), kept as they are
  for the results programs recorded with them; std.math's `ndtr` and
  `ndtri` (`normal_cdf`, `normal_quantile`) are the correctly rounded
  ones. On 200,000 inputs (half uniform, half log-uniform down to
  subnormals), `qnorm` differs from `ndtri` on 60%, by up to 9,020 ulps
  for normal p (more for subnormal p, where `pnorm`'s own result is
  subnormal), `pnorm` from `ndtr` on 82%, by up to 1,428 ulps.
- Tests return a `TestResult` (`statistic`, `p`, `df`, `df2`,
  `estimate`, `lo`, `hi`, `method`, `alternative`); `alternative` is
  `"two-sided"`, `"less"` or `"greater"`:
  `t_test` (Welch by default, Student, one-sample, paired),
  `wilcoxon_test` (rank-sum or signed-rank; exact below 50 values with
  ties as R 4.6, Hodges-Lehmann estimate and interval),
  `kruskal_test`, `anova_oneway` (F, or Welch), `fisher_test` (2 x 2
  with the conditional MLE odds ratio and interval; r x c by
  enumeration), `chisq_test` (Yates on 2 x 2), `chisq_gof`,
  `binom_test` (Clopper-Pearson), `cor_test`, `ks_test` (exact below
  m n = 10000, ties included), `permanova` (adonis2, one factor;
  seeded permutations, complete enumeration below 5040).
- `p_adjust(ps, method)`: `"BH"`, `"BY"`, `"bonferroni"`, `"holm"`,
  `"hochberg"`.
- Compositional: `closure`, `clr(row, pseudocount = 0.5)`, `alr(row,
  ref_part)`, `ilr` (pivot coordinates), `rarefy(counts, depth, seed)`.
- Distances: `distance(a, b, metric)` and `dist_matrix(rows, metric)`
  for `"euclidean" "manhattan" "chebyshev" "minkowski" "cosine"
  "bray_curtis" "jaccard" "ruzicka" "canberra" "hellinger" "chord"
  "jensen_shannon" "aitchison"`; `unifrac(a, b, tree, tips, weighted,
  normalized)` on a `PhyloTree` from `newick(text)`.
- Diversity: `observed`, `shannon`, `simpson`, `inv_simpson`, `chao1`,
  `pielou`.
- Ordination and clustering: `pcoa(dist, k) -> PCoA` (coords, var_pct,
  eigenvalues), `hclust(dist, method) -> Hclust` (`"average"`,
  `"complete"`, `"single"`, `"ward.D2"`), `cutree(h, k)`.
- Smoothing: `kde(xs, at, bw)`, `bw_nrd0`, `bw_nrd`.

In `std.dataframe` (frames in, frames out): `Column.floats()`,
`Column.texts()`; `df.describe(cols, by)`, `df.compare(value, group,
method, ref_group, adjust)`, `df.test_features(features, group, method,
adjust)` (the differential abundance table, sorted by p),
`df.fisher(a, b)`, `df.chisq(a, b)`, `df.cor(cols, method, adjust)`,
`df.p_adjust(col, method, into)`, `df.transform(cols, how)` (`"clr"`,
`"closure"`, `"hellinger"`), `df.dist(cols, metric)`, `df.alpha(cols,
index)`.

## std.datetime — dates, times and durations (Python's datetime)

Python's `datetime` module with Python's semantics and text, in pure
pat (runtime/std/datetime.pat: the same text in every mode), checked
line for line on 180 cases against Python
(tests/datetime_expected.txt from tools/datetime_refs.py;
examples/datetime.pat). Imported as `from std.datetime import
DateTime, TimeDelta, ...` (or named directly, as every stdlib name).

- Classes, constructed by their fields (by position or by name; the
  trailing ones default as Python's constructors do). The constructor
  stores the fields as given; `make_timedelta`, `make_date`,
  `make_time` and `make_datetime` check the ranges with Python's
  `ValueError` messages (`day 29 must be in range 1..28 for month 2 in
  year 2023`), and every operation returns checked, normalized values:
  - `TimeDelta(days, seconds, microseconds)`, normalized as Python's
    (`0 <= seconds < 86400`, `0 <= microseconds < 1000000`, the sign on
    the days, `|days| <= 999999999`); `make_timedelta(days, seconds,
    microseconds, milliseconds, minutes, hours, weeks)` (integers, in
    Python's order), `timedelta_from_seconds(x: float)` (to the
    microsecond, a tie to even).
  - `Date(year, month, day)` — the proleptic Gregorian calendar, years
    1 to 9999.
  - `Time(hour = 0, minute = 0, second = 0, microsecond = 0, offset =
    None)`.
  - `DateTime(year, month, day, hour = 0, minute = 0, second = 0,
    microsecond = 0, offset = None)`.
- A zone is a fixed UTC offset in seconds east, `offset: Option[int]`,
  strictly between -86400 and 86400: `None` is naive (Python's
  `tzinfo=None`), `Some(0)` is UTC (Python's `timezone.utc`),
  `Some(-18000)` is `timezone(timedelta(hours=-5))`. `utcoffset()`
  gives it as an `Option[TimeDelta]`, `is_aware()` tells.
- Text: `isoformat()` and `str(x)` are Python's —
  `2018-12-22T14:00:00+00:00` (`T` between date and time; `str` puts a
  space), microseconds as `.ffffff` only when not zero, an offset as
  `+01:00` (`+01:00:30` with seconds); `isoformat(sep, timespec)` on a
  `DateTime`, `isoformat(timespec)` on a `Time` (`"auto"`, `"hours"`,
  `"minutes"`, `"seconds"`, `"milliseconds"`, `"microseconds"`). A
  `TimeDelta` prints as Python's `str(timedelta)` (`1 day, 2:03:04`,
  `-1 day, 23:59:59` for minus one second, `0:00:00.000500`); `repr()`
  gives `datetime.timedelta(days=-1, seconds=86399)`.
- Parsing: `date_fromisoformat`, `time_fromisoformat`,
  `datetime_fromisoformat` read what Python 3.11+'s `fromisoformat`
  reads (`YYYY-MM-DD`, `YYYYMMDD`, ISO week dates `2021-W01-1`;
  `HH[:MM[:SS[.f...]]]` with `,` or `.` and up to six digits kept, the
  basic forms without colons, `Z` or `±HH[:MM[:SS]]`; any one character
  between date and time; `24:00` is the next day's midnight) and raise
  Python's `ValueError` messages (`Invalid isoformat string:
  '2023-01'`, or the field's range message).
- Arithmetic, as Python: `TimeDelta` `+ - unary- * int`, `abs()`,
  `total_seconds()`, `total_microseconds()`; `Date + TimeDelta` (its
  whole days), `Date - Date -> TimeDelta`; `DateTime + TimeDelta` (the
  offset kept), `DateTime - DateTime -> TimeDelta` (two aware values in
  UTC). A class has one `-`: the difference of two values. A duration
  is subtracted with `minus(delta)` or by adding its negation
  (`dt + (-delta)`), Python's `dt - delta`. A result outside years
  1..9999 or beyond 999999999 days panics (Python's OverflowError).
- Comparisons: `==` and the four orderings on all four classes (`Eq`,
  `Ord`); aware values compare as instants in UTC (`16:00+02:00 ==
  14:00+00:00`). A naive and an aware value are never `==`, and ordering
  or subtracting them panics (Python's TypeError), as in Python.
- Calendar: `toordinal()`, `date_fromordinal(n)`, `weekday()` (Monday
  0), `isoweekday()` (Monday 1), `isocalendar() -> (int, int, int)`,
  `date_fromisocalendar(year, week, day)`; `replace(year = ..., ...)`
  (a field given as -1, the default, is kept) and `with_offset(offset)`
  (Python's `replace(tzinfo=...)`); `DateTime.date()`, `.time()`
  (naive), `.timetz()`, `datetime_combine(d, t)`,
  `astimezone(offset)`.
- Clock and timestamps: `timestamp() -> float` (POSIX seconds; a naive
  value is local time), `datetime_fromtimestamp(ts, offset = None)`
  (rounded to the microsecond, a tie to even; `None` gives naive local
  time), `datetime_now(offset = None)`, `date_today()`. Local time is the
  C library's (`local_utc_offset`, std.time); the wasm target and
  `aarch64-edios` have no time zones and run in UTC.
- Not in it: named time zones (`zoneinfo`) and daylight-saving folds
  (`fold`), `strftime` / `strptime`, offsets with fractions of a second
  (parsing one raises `ValueError`), `date / time / datetime` minimum
  and maximum constants, hashing (a value as a dict key or in a set
  compares structurally).

## std.crypto — hashes, MACs, signatures, password hashing, base64, randomness

Bytes are `list[uint8]`, Python's `bytes`; a `str` carries UTF-8 text
(the interpreter keeps strings as Rust strings, and `ptr.to_str` there
panics on bytes that are not UTF-8). Text goes to bytes with `encode_utf8(s)` (Python's
`s.encode()`) and back with `decode_utf8(b)` (Python's `b.decode()`;
`ValueError` on bytes that are not UTF-8) or `decode_utf8_lossy(b)`
(Python's `b.decode(errors="replace")`: each ill-formed sequence becomes
U+FFFD, one for each maximal part of a well-formed sequence, as std.fs
reads text). Each function gives the
bytes its Python reference gives, checked on the cases of
examples/crypto.pat (tests/crypto_expected.txt from
tools/crypto_refs.py: Python 3.15, argon2-cffi 25, cryptography 51,
RFC 9106's tags).
Pure pat, the hot loops over `ptr` memory: the same bytes in the
interpreter and every compiled mode, wasm included.

- Hashes: `sha256(data) -> list[uint8]` (32 bytes), `sha256_hex(data)
  -> str`; `sha512(data) -> list[uint8]` (64 bytes), `sha512_hex(data)
  -> str` (FIPS 180-4); `blake2b(data, digest_size = 64, key = [])` (RFC
  7693; 1 to 64 bytes of digest, a key of up to 64 bytes makes it a
  MAC).
- `hmac_sha256(key, msg) -> list[uint8]` (RFC 2104; JWT's HS256).
- `compare_digest(a, b) -> bool` — equal bytes, in a time that depends
  on the lengths only (`hmac.compare_digest`); compare MACs and tags
  with it.
- Ed25519 signatures (RFC 8032, pure Ed25519: no context, no
  prehash). A secret key is its 32-byte seed, or the 64-byte form that
  libsodium and NaCl use (the seed, then the public key); a public key
  is 32 bytes, a signature 64.
  - `ed25519_keypair() -> (list[uint8], list[uint8])` — a new key: the
    64-byte secret key and the public key, from 32 bytes of
    `random_bytes` (cryptography's `Ed25519PrivateKey.generate`)
  - `ed25519_keypair_from_seed(seed) -> (list[uint8], list[uint8])` — the
    same pair for a 32-byte seed; another length is a `ValueError`
  - `ed25519_public_key(seed) -> list[uint8]` — the public key of a seed
    (or of a 64-byte secret key, from its seed)
  - `ed25519_sign(secret, msg) -> list[uint8]` — the signature,
    deterministic (cryptography's `Ed25519PrivateKey.sign`). A 64-byte
    key's public half must be its seed's public key: signing with a
    wrong one would give away the key, so it is a `ValueError`
  - `ed25519_verify(public, msg, sig) -> bool` — the equation without
    the cofactor, `[S]B = R + [k]A`, compared as encodings (libsodium's
    and cryptography's). False for an S of L or more (a malleable
    signature), a public key or an R that is not a point or whose y is
    not under p, and keys or signatures of the wrong length. Small-order
    and mixed-order public keys are not refused (RFC 8032 does not
    refuse them; Wycheproof calls them acceptable)
  - `ValueError` for a seed or secret key that is not 32 or 64 bytes.
  Signing and deriving the public key run in constant time with respect
  to the key and the nonce: no branch and no memory index depends on
  them (the base point's multiple reads its window table by masks, the
  reductions mod L are arithmetic alone); verification works on public
  data only. Checked on RFC 8032's vectors (section 7.1) in every mode
  and on Wycheproof's 210 Ed25519 cases (tests/data/ed25519/); compiled
  with `--release` (Apple M2 Pro), a signature takes 0.14 ms, a
  verification 0.09 ms.
- ECDSA verification over NIST P-256 with SHA-256 (FIPS 186-5, SEC1;
  ES256, the signatures of WebAuthn passkeys, JOSE and COSE). Verifying
  only: no signing, no key generation. A public key is a SEC1 point,
  uncompressed (65 bytes: `0x04`, x, y) or compressed (33 bytes: `0x02`
  or `0x03` by the parity of y, then x).
  - `p256_verify(public, msg, sig) -> bool` — `sig` is r then s, 32
    big-endian bytes each (IEEE P1363: JOSE's and COSE's form); the
    message is hashed here with SHA-256 (cryptography's
    `EllipticCurvePublicKey.verify` with `ECDSA(SHA256())`). False for
    an r or an s out of [1, n - 1], a key that is not a point of the
    curve (a coordinate of p or more, a point off the curve, an x with
    no y, the point at infinity) or not 65 or 33 bytes, and a signature
    that is not 64 bytes
  - `p256_verify_der(public, msg, der_sig) -> bool` — the same with the
    signature in ASN.1 DER, a SEQUENCE of the INTEGERs r and s
    (WebAuthn's, X.509's and TLS's form), read strictly: false for a
    long or indefinite length, a negative or non-minimal integer, an
    integer over 33 bytes, bytes after the SEQUENCE
  - `p256_public_key_from_xy(x, y) -> list[uint8]` — the 65-byte
    uncompressed key of a point given by its 32-byte coordinates (a
    COSE key's -2 and -3, a JWK's `x` and `y` once decoded), checked to
    be on the curve; a `ValueError` for another length or a point off
    the curve.
  Verification works on public data only and branches on it. Numbers
  mod p and mod n are 4 limbs of 64 bits in Montgomery form; points are
  Jacobian, summed by Shamir's trick over 4-bit windows; x(R) mod n = r
  is checked as X = r Z^2 (and (r + n) Z^2), with no inverse mod p.
  Checked in every mode on RFC 6979's vectors (A.2.5) and NIST CAVP's
  SigVer cases for P-256 with SHA-256, and compiled (wasm included) on
  Wycheproof's 484 DER and 262 r || s cases (tests/data/p256/; they have
  no `acceptable` case); compiled with `--release` (Apple M2 Pro), a
  verification takes 0.2 ms.
- Argon2 (RFC 9106, version 0x13; the lanes are computed one after the
  other, the tag is the RFC's):
  - `argon2(kind, password, salt, time_cost = 3, memory_kib = 65536,
    parallelism = 4, hash_len = 32, secret = [], data = []) ->
    list[uint8]` — the raw tag (`hash_secret_raw`); `kind` is
    `"argon2id"`, `"argon2i"` or `"argon2d"`; `ValueError` for a salt
    under 8 bytes, a hash under 4, under 8 KiB of memory per lane
  - `argon2id_hash(password: str, salt = [], ...) -> str` — the PHC
    string `$argon2id$v=19$m=65536,t=3,p=4$<salt>$<tag>` (salt and tag
    in base64 without padding), pwdlib's and argon2-cffi's format; an
    empty salt is 16 bytes of `random_bytes`
  - `argon2_verify(password: str, phc: str) -> bool` — true when the
    password gives the hash's tag (any of the three variants, version
    19), compared in constant time; false otherwise, a malformed
    string included. pwdlib's default hash (64 MiB, t = 3, p = 4)
    verifies in 0.1 s compiled with `--release` (Apple M2 Pro)
- Base64 (RFC 4648), encoders to `str`, decoders to `list[uint8]`
  (`ValueError` on a bad text):
  - `b64encode` / `b64decode` — Python's: the decoder skips bytes
    outside the alphabet and `=` inside the data, and requires the
    padding of a last partial quantum (`"YQ"` is an error, `"YQ=="`
    is `a`)
  - `urlsafe_b64encode` / `urlsafe_b64decode` — `-` and `_` (the
    decoder reads `+` and `/` as well); the padding is optional, as
    Python 3.15's
  - `b64encode_nopad`, `urlsafe_b64encode_nopad` (JWT's base64url, the
    PHC format's base64) and `b64decode_nopad`,
    `urlsafe_b64decode_nopad` — with or without the padding (PyJWT's
    `base64url_decode`)
- `hexlify(data) -> str` (lowercase), `unhexlify(s) -> list[uint8]`
  (either case; `ValueError` for an odd length or a non-digit).
- `random_bytes(n) -> list[uint8]` — from the operating system (C's
  `getentropy`; WASI's random source on wasm, the platform module's `random`
  on `aarch64-edios`): salts, keys, tokens.

## std.random — seedable generators, Rust's rand draws

A generator is an `Rng`. Its draws are those of Rust's rand 0.8.5 with
rand_chacha 0.3.1, rand_core 0.6.4 and rand_pcg 0.3.1, bit for bit: a
pat program seeded as a Rust program is gets the same values, and
reads the same words for each, so every later draw matches too. Every
mode gives the same bits (interpreter, JIT, Cranelift, LLVM, wasm),
checked against rand by tests/data/random/expected.txt (made by the
Rust program beside it; examples/random.pat prints the same lines).

```pat
from std.random import chacha8

var r = chacha8(42)  # ChaCha8Rng::seed_from_u64(42)
print(r.randrange(0, 10))  # rng.gen_range(0..10) on i64
var xs = [1, 2, 3, 4, 5]
r.shuffle(xs)  # xs.shuffle(&mut rng)
var task_rng = r.clone()  # the same position, its own state
task_rng.set_stream(7)  # another of the key's 2^64 streams
```

Generators:

- `chacha8(seed: uint64)`, `chacha12(seed)`, `chacha20(seed)` —
  rand_chacha's `ChaCha8Rng`, `ChaCha12Rng` (rand 0.8's `StdRng`),
  `ChaCha20Rng` by `seed_from_u64`: the 32-byte key is eight PCG32
  outputs of the seed (rand_core's expansion).
- `chacha_from_key(key: list[uint8], rounds = 20)` — `from_seed(key)`:
  a 32-byte key; with std.crypto's `random_bytes(32)` it is rand's
  `from_entropy`. `ValueError` for another length or rounds other
  than 8, 12, 20.
- `pcg32(seed: uint64)` — rand_pcg's `Pcg32::seed_from_u64`;
  `pcg32_new(state, stream)` — `Pcg32::new`.
- `os_seed() -> uint64` — eight bytes from the operating system
  (std.crypto's `random_bytes`): `chacha8(os_seed())` for a stream no
  run repeats.

`Rng`'s methods (each docstring names what it equals in rand):

- `next_u32() -> uint32`, `next_u64() -> uint64` — the stream's next
  word, the next two (the first the low half); `randbytes(n) ->
  list[uint8]` — `fill_bytes`: the words' bytes little-endian, a last
  partial word read whole.
- `random() -> float` — `gen::<f64>()`: `(next_u64 >> 11) * 2^-53`, in
  [0, 1); `random_f32() -> float32` — `gen::<f32>()`.
- `uniform(a, b) -> float` — `gen_range(a..b)` on f64
  (`UniformFloat::sample_single`): in [a, b); a draw that rounds to b
  is drawn again.
- `randrange(a, b, bits = 64) -> int` — `gen_range(a..b)`;
  `randint(a, b, bits = 64) -> int` — `gen_range(a..=b)` (b included,
  as Python's `randint`). rand's algorithm: `range = b - a + 1`, `zone =
  (range << leading_zeros(range)) - 1`; a word `v` is taken when the
  low half of `v * range` is at most `zone`, and gives `a +` its high
  half. `bits` is the width of Rust's type: 64 for `i64`, `u64`,
  `usize`, `isize` (a `next_u64` per try, spans up to 2^64), 32 for
  `u32`, `i32` (a `next_u32`; a and b within one of their ranges).
  `ValueError` for an empty range.
- `gen_bool(p) -> bool` — `Bernoulli::new(p)`: `next_u64 < p * 2^64`;
  p = 1 is true with no draw. `gen_ratio(n, d) -> bool` —
  `Bernoulli::from_ratio` (n = d: true, no draw).
- `choose(xs) -> Option[T]` — `slice.choose`: a copy of the element at
  `gen_range(0..len)` (on u32 below 2^32 elements); None for an empty
  list, with no draw. `choice(xs) -> T` — the same element, an empty
  list a panic (`IndexError`, Python's `choice`).
- `shuffle(xs: var list[T])` — `slice.shuffle`: Fisher–Yates from the
  end, i swapped with `gen_range(0..=i)`.
- `sample(n, k) -> list[int]` — `seq::index::sample(rng, n, k)`: k
  distinct ints of [0, n) in rand's order, by Floyd's algorithm, the
  in-place partial shuffle or rejection, chosen by rand's f32 rule.
  `choose_multiple(xs, k) -> list[T]` — `slice.choose_multiple`: the
  elements at `sample(len, min(k, len))`.
- ChaCha only: `word_pos() -> int` and `set_word_pos(pos)` —
  `get_word_pos` / `set_word_pos` (the words since block 0);
  `get_stream() -> uint64` and `set_stream(s)` — one of the key's 2^64
  streams, from the same word position on.
- `clone()` — an independent generator at the same position. An `Rng`
  is `Send`: a task's own stream is a clone moved into it.

`uniform_int(low, high, inclusive = false, bits = 64) -> UniformInt` —
`Uniform::new(low, high)` (`new_inclusive` when inclusive): its
`sample(r: var Rng) -> int` rejects with rand's exact zone (`MAX - (MAX
- range + 1) % range`), so its values differ from `randrange`'s, as
Rust's `Uniform` differs from `gen_range`.

ChaCha's eight blocks of a refill are computed at once, one per lane of
`simd[uint32, 8]` vectors: with `--release`, a ChaCha8 word takes 1.7
ns, a ChaCha20 word 2.7 ns, a Pcg32 word 2.5 ns (Apple M2 Pro; Rust's
rand there: 2.8, 6.4 and 1.0 ns).

## std.hash — SipHash and FNV-1a, Rust's hashers

A `Hasher` gives the 64-bit hash Rust's `Hasher` of the same algorithm
gives for the same writes: SipHash-1-3 (Rust's `DefaultHasher`, the
hasher of its `HashMap`, is SipHash-1-3 with keys 0 and 0), SipHash-2-4
(the SipHash paper's, std's deprecated `SipHasher`) and FNV-1a 64 (the
fnv crate's `FnvHasher`). A hash depends on the bytes written only, not
on how they were split between writes. Every mode gives the same bits,
checked against Rust by tests/data/hash/expected.txt (made by the Rust
program beside it, std, siphasher 1.0.3 and fnv 1.0.7;
examples/hash.pat prints the same lines).

```pat
from std.hash import siphash13, siphasher13

var h = siphasher13()  # DefaultHasher::new()
h.write_usize(2)  # a map's length, as Rust hashes it first
h.write_str("ab")  # "ab".hash(&mut h): the bytes, then 0xff
h.write_i8(-1)
print(h.finish())  # h.finish()
print(siphash13([1, 2, 3], 7, 9))  # keys 7 and 9
```

Hashers:

- `siphasher13(k0: uint64 = 0, k1: uint64 = 0)` —
  `SipHasher13::new_with_keys(k0, k1)`; the key's two halves are its
  bytes 0 to 7 and 8 to 15, little-endian. With keys 0 and 0,
  `DefaultHasher::new()`.
- `siphasher24(k0 = 0, k1 = 0)` — `SipHasher24::new_with_keys(k0, k1)`.
- `fnv1a64_hasher()` — `FnvHasher::default()`: offset basis
  0xcbf29ce484222325, prime 0x100000001b3.

`Hasher`'s methods, each Rust's `Hasher` method of the same name, as
on a 64-bit target:

- `write(data: list[uint8])` — the bytes.
- `write_u8(v)`, `write_u16(v)`, `write_u32(v)`, `write_u64(v)` on
  `uint8` .. `uint64`, `write_i8(v)`, `write_i16(v)`, `write_i32(v)` on
  `int8` .. `int32`, `write_i64(v: int)` (also Rust's `write_isize`),
  `write_usize(v: int)` — the integer's bytes, little-endian, two's
  complement for the signed ones. Rust's `Hash` of a value is these
  writes: a `bool` is `write_u8`, a `char` `write_u32` of its code
  point, a slice, a `Vec` or a map its length by `write_usize` then its
  elements, an enum its discriminant by `write_isize` then its fields
  (a model hash: the features' `BTreeMap<usize, i8>` and
  `None`, `write_usize(len)`, then `write_usize(index)` and
  `write_i8(coef)` a feature, then `write_i64(0)`).
- `write_str(s)` — `str`'s `Hash`: the UTF-8 bytes, then the byte 0xff.
- `finish() -> uint64` — the hash of the bytes written so far; the
  hasher is unchanged (Rust's `finish(&self)`) and takes more writes.
- `clone()` — an independent hasher at the same point.

One-shot: `siphash13(data, k0 = 0, k1 = 0) -> uint64`, `siphash24(data,
k0 = 0, k1 = 0) -> uint64`, `fnv1a64(data) -> uint64` — the hash of
`write(data)`.

## std.gpu — GPU compute through wgpu (Phase 10)

Portable GPU access over the `wgpu` Rust crate (Vulkan, Metal, DX12; no
CUDA), through the shim in runtime/gpu-shim — a library exposing the
`pat_gpu_*` C interface, built on demand and cached in target/: a
static archive patc links into a compiled program, a shared library
`pat run` and `pat test` load into the process for the JIT. Unlike wgpu-native's C API it enables wgpu's experimental
features, so cooperative matrices (tensor cores) work where the adapter
has them (Apple GPUs from the M1: 8 x 8 float32 and float16; NVIDIA,
RDNA3+ through Vulkan: 16 x 16). The shim is the unsafe core; the
Pat shell (runtime/std/gpu.pat) is safe: ownership and the error
channel are enforced there. Compiled with a program that names any of
these, compiled or run by the JIT. The wasm target does not support
std.gpu. The interpreter (`--interp`, `pat test --interp`) has no GPU:
it loads and checks a program that names std.gpu and runs it up to the
first std.gpu function that needs the compiled runtime. That function
fails there: one that declares `throws GpuError` (`gpu()` first of all)
raises `GpuError("the interpreter has no std.gpu: `gpu` runs compiled
(`pat run`, `pat test`, `patc`)")`, which the program may catch as it
catches a missing device; any other panics with the same message. The
functions written in plain pat (`f32_bits`, `f32_from_bits`) run, and a
module's `@kernel`s give their WGSL and parameter words
(`<name>__wgsl()`, `<name>__params(...)`) as in the compiled modes.

- `gpu() -> Device throws GpuError` — the default device (the
  high-performance adapter). `Device.info() -> str` is the adapter's
  description; the device is released on drop.
- `gpu_buffer[T](dev: Device, n: int) -> GpuBuffer[T] throws GpuError` —
  a buffer of `n` elements of `T` (a fixed-width numeric; `float64` is
  absent from WGSL and not allowed). Annotate the binding so T is
  concrete at the call — the element width is computed from T there:
  `var b: GpuBuffer[float32] = gpu_buffer(dev, n)`. Freed on drop. A
  buffer is storage, a copy's source and destination, and a dispatch's
  workgroup counts (wgpu's `INDIRECT` usage): any buffer serves
  `b.run_indirect`.
- `GpuBuffer[T].write(xs: list[T]) throws GpuError` — write the list's
  elements (its length must be the buffer's); `.read() -> list[T]
  throws GpuError` reads them back (through a temporary readback
  buffer: a storage buffer is never mapped). `.len() -> int`.
- `kernel(dev: Device, wgsl: str, entry: str) -> Kernel throws GpuError` —
  compile a WGSL compute shader and the pipeline for its `@compute`
  entry point; a WGSL error is a `GpuError` carrying the diagnostic.
- `dispatch[T](k: Kernel, bufs: var list[GpuBuffer[T]], x: int, y: int,
  z: int, params: list[uint32] = []) throws GpuError` — run the kernel
  over the buffers (bound 0..n-1 as storage) with (x, y, z) workgroups
  and wait for it; `params`, when given, are the parameter words, bound
  after the buffers as `b.run` binds them (`dispatch(k, bufs, x, 1, 1,
  k__params(n, lr))`). The buffers are a `var` borrow: no CPU read of a
  buffer while a kernel may write it.
- `dev.batch() -> GpuBatch throws GpuError` — a command batch: dispatches
  and copies recorded, then submitted together with one wait (where
  `dispatch` submits and waits for each kernel):
  - `b.run(k, args: list[GpuArg], params: list[uint32], x, y, z)` —
    record a dispatch: the buffers bound 0..n-1 as storage, then the
    parameter words as one more storage buffer of `u32` at binding n
    when there are any: a pat kernel's scalars (`k__params(...)`), or
    the words a hand-written WGSL kernel reads (shapes, flags,
    `f32_bits(x)` floats). Buffers of
    different element types go in one dispatch: `buf.arg()` is a
    buffer's `GpuArg`.
  - `b.run_indirect(k, args: list[GpuArg], params: list[uint32], counts:
    GpuArg, offset: int)` — record a dispatch whose workgroup counts are
    three `uint32` words (x, y, z) of `counts` from byte `offset` on (a
    multiple of 4), read when the dispatch runs: a kernel recorded before
    it, in the batch or in one committed earlier, writes them (the number
    of children a compaction kept, rounded up to workgroups). The
    bindings are `run`'s; a count of 0 runs no workgroup. Counts outside
    the buffer or a misaligned offset raise `GpuError` at the call.
  - `b.copy(src, src_off, dst, dst_off, nbytes)` — record a copy
    (offsets and size in bytes, multiples of 4).
  - `b.submit()` — run what was recorded and wait; the batch records
    anew. A batch's buffers must outlive its submit; read them after it.
  - `b.commit()` — run what was recorded without waiting; the batch
    records anew. The GPU runs batches in order, so a later batch sees an
    earlier one's results; a buffer read or a `submit` waits for every
    committed batch. A command's error surfaces at the next submit or
    read.
- `GpuBuffer[T].write_array(a: ndarray[T, 1])` /
  `.read_array() -> ndarray[T, 1]` — one copy from or into the array's
  memory; `.write_at(offset, xs)` writes a list from element `offset`.
- `GpuBuffer[T].read_range(offset, n) -> list[T]` — the n elements from
  element `offset` on, by one copy of those elements only (the shim's
  `pat_gpu_buffer_read` takes a byte offset and size, and copies the
  4-byte words that hold them); a range outside the buffer raises
  `GpuError`, and `n` = 0 gives `[]`. `.read_range_into(p: ptr[T],
  offset, n)` copies them to `p`, and `.write_range_from(p: ptr[T],
  offset, n)` writes n elements from `p` into the buffer from element
  `offset` on: both inside `unsafe`, as `read_into` (nothing checks that
  `p` holds n elements). A write starts and ends on 4-byte words (a
  2-byte T: an even offset and an even count; another is a `GpuError`).
- `GpuBuffer[T].read_into(p: ptr[T])` / `.write_from(p: ptr[T])` — one
  copy of the buffer's `len()` elements into or from memory the program
  owns (std.ptr: each at T's width, so a `ptr[uint64]` seen through
  `ptr_at` as a `ptr[float]` takes float64 bits read back as words).
  Inside `unsafe`: nothing checks that `p` has room for them. A null `p`
  raises `GpuError`.
- `f32_bits(x: float) -> uint32` — x's float32 bits, a parameter word
  (WGSL: `bitcast<f32>(p[i])`); in a kernel it takes a `float32` or a
  kernel's `float` and is WGSL's `bitcast<u32>`. `f32_from_bits(u:
  uint32) -> float32` is its inverse (in a kernel, `bitcast<f32>`).
- Device features: the shim requests, when the adapter has them,
  cooperative matrices, `SHADER_F16` (`float16`), `SUBGROUP` and
  `SUBGROUP_BARRIER` (a kernel's subgroup functions) and `SHADER_INT64`
  (a kernel's `uint64`); a feature the adapter lacks is not requested. A
  kernel that needs one the device lacks is refused at `kernel(...)`
  with naga's message naming the capability (`Capabilities(SUBGROUP)`,
  `SHADER_INT64`), a `GpuError`. Measured: an Apple M2 Pro (Metal) and an
  NVIDIA RTX 3060 (Vulkan) have both. With `PAT_GPU_WITHHOLD` set to
  feature names (`SUBGROUP,SHADER_INT64`, wgpu's spelling) the shim
  requests none of them, as on a device without them.
- Sorting on the device: `gpu_sorter(dev: Device) -> GpuSorter throws
  GpuError` compiles the sort's kernels (written in pat, in
  runtime/std/gpu.pat); the sorter keeps scratch buffers, grown to the
  largest sort it records, and must outlive the batches it records into.
  - `s.sort_u32(b: var GpuBatch, keys: GpuBuffer[uint32], values:
    GpuBuffer[uint32], segment: int = 0, bits: int = 32)` records a
    stable sort of the pairs `(keys[i], values[i])` by key, in place:
    with `segment` = n > 0 each run of n consecutive pairs is sorted on
    its own (n divides the length), with 0 the whole buffer is one.
    `s.sort_u64(b, keys: GpuBuffer[uint64], values, segment, bits: int =
    64)` is the same with uint64 keys. The values keep their key's place
    among equal keys (stable), and a value is any uint32 (an index, a
    label). The order reads the keys' low `bits` bits (`key & (2^bits -
    1)`), and the keys move whole: keys known to span fewer bits sort in
    fewer radix passes, one each 8 bits. Values of another length, a
    segment that does not divide the keys' count, or `bits` outside 1 to
    32 (`sort_u32`) or 1 to 64 (`sort_u64`) raise `GpuError` at the call;
    the sort runs at the batch's `submit` or `commit`.
  - Segments of at most 1024 keys are sorted in one dispatch, whole
    segments by a workgroup, by a bitonic network on (key, place) in
    workgroup memory, comparing the keys' low `bits` bits. Longer ones
    take an LSD radix sort of 8-bit digits, ceil(bits / 8) passes (4 for
    whole uint32 keys, 8 for uint64; the last pass's digit masked to the
    bits left; an odd count of passes ends in the sorter's scratch
    buffers, copied back by the batch), by tiles of 2048 keys that
    never straddle two segments: each tile sorts its keys' digits stably
    in workgroup memory (four splits of 2 bits) and counts them, one
    exclusive scan over the counts (laid out segment, digit, tile) gives
    each tile's digit its place in the whole buffer, and a scatter moves
    keys and values there. It uses no atomic and no subgroup. Keys are
    read as 32-bit words, except by the scatter of uint64 keys, which
    moves each by one 8-byte access (two 4-byte ones take 1.15 to 1.3
    times as long): `sort_u64` needs the device's SHADER_INT64 and raises
    `GpuError` without it; `sort_u32` does not.
  - float64 keys: `f64_sort_key(bits: uint64) -> uint64` maps a float's
    bit pattern (`x.to_bits()`) to a key whose unsigned order is the
    float's: a negative float's bits all flipped, a positive one's sign
    bit set. `f64_from_sort_key(key) -> uint64` is its inverse. Their
    order places -0.0 just before +0.0, the NaNs with the sign bit set
    (`-nan`) before -inf, and the other NaNs after +inf. In a kernel,
    `kernel_f64_sort_key(bits)` and `kernel_f64_from_sort_key(key)` are
    the same functions, and `s.f64_keys(b, words: GpuBuffer[uint64],
    inverse: bool = false)` records either over a buffer in place.
  - examples/gpu/sort_cases.pat checks both key types against the CPU's
    stable sort (keys with many duplicates, whole buffers of 1 to
    2^20 + 3 keys, segments of 1 to 100,000; keys spread over every bit
    sorted on their low 1, 8, 12, 16, 24, 32, 40 and 63 bits, through
    the small kernel and 1 to 5 radix passes), float64 keys with the
    special values, the kernel functions and the errors;
    examples/gpu/sort_bench.pat times the sort against pat's CPU sorts.
    Measured with uint64 keys and uint32 values: 10,000 segments of
    20,000 pairs in 819 ms on the M2 Pro (244 M keys/s) and 397 ms on
    the RTX 3060 (504 M keys/s), against 1,397 ms and 2,706 ms for pat's
    key/value sort on 8 threads; one buffer of 2^24 pairs in 59 ms and
    34 ms. On the keys' low 16 bits (2 passes), uint64 keys: 10,000 ×
    20,000 in 208 ms (M2 Pro) and 100 ms (RTX 3060), 2^24 in 16.9 ms and
    9.1 ms; uint32 keys, all 32 bits then 16: 371 then 187 ms and 149
    then 75 ms for 10,000 × 20,000, 27.3 then 15.2 ms and 13.0 then 6.7
    ms for 2^24 (examples/gpu/sort_bench.pat `segments segment gpu`).
- `GpuError` is a builtin declared error (like `IoError`): no adapter or
  device, a WGSL error, a failed dispatch — all `throws GpuError`,
  catchable with `try`/`except`.

### Kernels in pat (level 2)

- `@kernel def name(a: GpuBuffer[T], ..., out: var GpuBuffer[T], ..., n:
  int, ..., id: simd[int, 4])` — a compute kernel written in pat, an
  entry point. The checker restricts it: parameters are `GpuBuffer[T]`
  (`var GpuBuffer[T]` for one the kernel writes), `AtomicBuffer[T]`,
  `Workgroup[T, N]`, the invocation ids `simd[int, 4]` (or
  `simd[uint32, 4]`) and scalars; the result is `none`; no `throws`, no
  type parameters, no allocation (a fixed-size array `[x] * N` is a local, below), no closures, no `unsafe`. A
  `GpuBuffer` is indexed (`buf[i]`) only inside a `@kernel` body.
- A buffer the kernel writes is declared `var`, as a CPU function's
  parameter written through is (spec/types.md, borrow qualifiers):
  `out: var GpuBuffer[float32]`. The kernel writes a buffer by an
  element's assignment (`out[i] = x`, a tuple's target among them), an
  augmented one (`out[i] += x`) and `coop_store(out, ...)`, in any
  branch or loop; a kernel indexes its buffers by their names (a local
  bound to a buffer is a compile error), and a call passing a buffer to
  a kernel function's `var GpuBuffer` parameter writes it (below), so
  these are its writes. Each one, to a `GpuBuffer` declared
  without `var`, is a compile error at the write naming the buffer, with
  the fix as help (declare it `out: var GpuBuffer[float32]`); `pat
  check` and the language server report it there. `var` is a rule of
  the checker and changes nothing in the compiled kernel: the WGSL binds
  a buffer the body writes `var<storage, read_write>` and any other
  `var<storage, read>` (the driver may then cache its reads), so a `var`
  buffer the body never writes (accepted, as a CPU function's `var`
  parameter is) is bound `read`. An
  `AtomicBuffer` takes no `var`: its methods write it and it is always
  bound `read_write`, as std.sync's `Atomic` changes through a shared
  borrow; a `Workgroup` array takes none either: it is the workgroup's
  own memory, which the body writes as it writes a local. `var` on
  either is a compile error naming the declaration to write. A scalar
  parameter's `var` is the kernel's own (below).
- One buffer may go to several parameters of one dispatch (`b.run(k,
  [x.arg(), x.arg()], ...)`) as WebGPU allows: when the kernel writes
  through none of them, or through all of them. A buffer given both to a
  parameter the kernel writes and to one it only reads is a usage
  conflict WebGPU refuses: a `GpuError` (wgpu's message) of `dispatch`,
  or of the batch's `b.run`.
- A scalar parameter is an `int` (int32 in the kernel), `float` (float32
  in the kernel), `bool`, `int32`, `uint32` or `float32`, written by that
  name, anywhere in the signature, or a `uint64`; another type
  (`float16`, `int8`) is a compile error. The buffers (`GpuBuffer` and
  `AtomicBuffer`) keep the bindings 0..n-1 in their order among the
  buffers; the scalars are one 32-bit word each (a `uint64` two, its low
  word first) of one more storage buffer of `u32` at binding n, in their
  order among the scalars, read once as the kernel starts. A scalar parameter is a
  local of the kernel: the body reads it anywhere, and assigns it when
  it is declared `n: var int` (the kernel's own: no caller sees it) or
  copied into a local of another name (`var n2 = n`); a parameter without `var` is
  immutable, as a CPU function's is. A hand-made `p: GpuBuffer[uint32]` of
  words is a buffer like the others.
- `<name>__params(<the scalar parameters, with their names, types and
  defaults, in their order>) -> list[uint32]` — the words of a kernel's
  scalars, for `b.run` and `dispatch`: every kernel has it (with no
  scalar it takes no argument and returns `[]`), imported with the
  kernel's module as `<name>__wgsl` is. An `int` or an `int32` gives its
  two's-complement word, and an `int` outside int32's range is a panic
  naming the kernel and the parameter; a `float` gives the bits of its
  float32 rounding (`f32_bits`'s), a `float32` its bits; a `bool` 1 or
  0; a `uint32` itself; a `uint64` two words, its low 32 bits then its
  high ones. `b.run(k, args, k_sgd__params(n, lr, true), x,
  1, 1)` runs `@kernel def k_sgd(w: var GpuBuffer[float32], n: int, lr:
  float32, first: bool, id: simd[int, 4])`.
- A kernel function is a `@kernel def` with a result: `@kernel def
  sigmoid(x: float32) -> float32`. Its parameters and its result are
  `int`, `float`, `bool`, `int32`, `uint32`, `uint64`, `float32`,
  `float16` or a `simd[T, 4]` of those numbers but `uint64`; these
  parameters are values (a `var`, `own` or `ref` one is a compile
  error), their defaults literals. It also takes its caller's memory:
  a `GpuBuffer[T]` it reads, a `var GpuBuffer[T]` it writes, an
  `AtomicBuffer[T]`, a `Workgroup[T, N]`, under an entry point's rules
  for each (the element types, `var` on a GpuBuffer only, no default).
  The caller passes its own, by name: an entry point's parameter, or a
  kernel function's that is its caller's memory in turn; a `GpuBuffer`
  without `var` given to a `var` parameter is a compile error (a
  mutable borrow through a shared one), as is a write to a
  `GpuBuffer` the function declares without `var`. It has no id and no
  workgroup size. Its body follows an entry point's rules, with `return value`
  on every path: a body whose end is reached without a `return` is a
  compile error. A `@kernel` body calls it, an entry point's or another
  kernel function's, with positional and keyword arguments; anywhere
  else its name is a compile error (a kernel function runs on the GPU
  only). It reads its parameters, its locals and module-level constants,
  in a scope of its own (its callers' buffers are no names of it, its
  memory parameters are). It
  is not compiled for the CPU and has no companion. Each kernel's WGSL
  holds once every kernel function it reaches, whatever module defines
  it, as `pat_fn_<its name>__` (WGSL's own names and a module's
  qualified ones meet none of them). WGSL has no recursion: a kernel
  function that reaches itself, directly or through others, is a
  compile error naming the cycle, at the call that closes it.
- WGSL has no buffer parameter: a pointer to storage as a function's
  parameter needs the language feature `unrestricted_pointer_parameters`,
  which naga 29 parses and does not implement. A kernel function that
  takes memory is therefore written, in each kernel's WGSL, once for
  each list of bindings it is called with, as `pat_fn_<its
  name>__on<k>__`: its memory parameters are no WGSL parameters, its
  body reads and writes the bindings themselves (a local named as one of
  them is renamed). A kernel's binding that such a call may write
  (passed to a `var` GpuBuffer) is bound `read_write`, and a loop bound
  reading it is read once, as the CPU reads it. The bindings and the
  parameter words are the entry point's alone. examples/gpu/kernel_cases.pat
  runs buffers read in both orders, one buffer given to two parameters,
  a buffer passed on to another kernel function, a buffer written, a
  Workgroup array written then summed, an AtomicBuffer's `add`, and
  a read of a sort key from uint64 keys or packed uint32 ones;
  the WGSL of each goes through naga's SPIR-V writer and `spirv-val
  --target-env vulkan1.3`.
- A kernel's buffer holds the words the kernel reads: T of its
  `GpuBuffer[T]` is `int32`, `uint32`, `float32` (4 bytes), `float16`
  (2 bytes, WGSL `f16`) or `uint64` (8 bytes, WGSL `u64`).
  `GpuBuffer[int]` is a compile error there, although `int` is `i32`
  inside the kernel: the host holds 8-byte ints, which the kernel would
  read at the wrong place; its integer buffers are `GpuBuffer[int32]`,
  `GpuBuffer[uint32]` or `GpuBuffer[uint64]`. The narrower integers
  (`int8`, `int16`, `uint8`, `uint16`), `bool` and `char` are compile
  errors naming the type to use, as a buffer's element, a `Workgroup`'s,
  or the type of any value in the body (a kernel computes in 32-bit
  words). A `Workgroup[T, N]` holds `int32`, `uint32`, `float32`,
  `float16`, `int` (`i32`), `bool` or `uint64` (WGSL `u64`, the device's
  `SHADER_INT64`).
- Ids, workgroup memory, barriers, the workgroup size: a
  `simd[int, 4]` parameter named `local_id` is the invocation's place in
  its workgroup (WGSL `local_invocation_id`), one named `group_id` the
  workgroup's (`workgroup_id`), any other name the global invocation id
  (at most one of each). A `Workgroup[T, N]` parameter is N elements of
  T shared by a workgroup's invocations (`var<workgroup>`, not a buffer
  binding), indexed and written in the body; it starts at zero (the
  emitted kernel opens with every invocation clearing a strided share,
  then a barrier: the pipelines are created without wgpu's zeroing,
  which one invocation does alone); `workgroup_barrier()` is
  `workgroupBarrier()`. `@kernel(WorkgroupSize[X, Y, Z])` sets the workgroup size
  (default 64 x 1 x 1). In a kernel `int(x)` and `float(x)` are `i32` and
  `f32` conversions. examples/gpu/tiled_matmul.pat is a tiled matrix
  product in pat.
- The kernel is lowered from its MIR to WGSL (src/mir_wgsl.rs);
  `<name>__wgsl() -> str` returns the source, so
  `kernel(dev, add__wgsl(), "add")` compiles it. The kernel's `FuncDef`
  is not compiled for the CPU.
- Semantics pinned for kernels: pat `int` is `i32` and `float` is `f32`
  in a kernel (WGSL has no f64; its one 64-bit integer a kernel computes
  in is `uint64`, WGSL's `u64`, and pat names no signed 64-bit integer
  other than `int`, so a kernel has none); integer arithmetic wraps (like
  simd lanes — the one place pat's arithmetic does not panic). A
  division where the CPU stops gives the value WGSL defines: an integer
  `/` or `//` by zero gives the dividend and `%` by zero gives 0;
  int32's least value `/` or `//` -1 gives itself (its `%` -1 is 0, the
  CPU's value too). A float division by zero gives the IEEE infinity or
  NaN, the CPU's value (on Metal and on an RTX 3060 through Vulkan;
  WGSL lets an implementation assume finite floats, so
  examples/gpu/kernel_cases.pat checks it on each device). `len(buf)` in
  a kernel is WGSL's
  `arrayLength` (a `Workgroup`'s and a simd's length is their type's).
  `while` loops, `break` and `continue` work; a ternary is WGSL's
  `select`, which computes both branches (a kernel function called in a
  branch runs whichever branch the test picks: one that does not end
  for the branch not taken does not end there); `simd(...)` builds a `vec4` and `v.sum()` is
  `dot(v, vec4(1))`; fixed-width conversions (`float32(x)`) are WGSL
  conversions, the CPU's value wherever the CPU has one. Where the CPU
  stops they give: between `int` or `int32` and `uint32`, the same 32
  bits (`uint32(-7)` is 4294967289, `int32(uint32(3000000000))` is
  -1294967296); from a float to an integer, the value truncated toward
  zero and held within the type's range, at its float32 nearest inside
  it (`int32(5e9)` is 2147483520, `uint32(-2.5)` is 0). A kernel's
  `GpuBuffer` may be `float16` (WGSL `f16`, emitted with `enable f16;`).
- Every other construct of a kernel body gives on the device the value
  the same pat gives on the CPU, or is a compile error at its line and
  column:
  - `for i in range(n)`, `range(lo, hi)` and `range(lo, hi, step)` give
    i the CPU's values: the bounds and the step are read once, before
    the first pass; a negative step counts down; i takes the range's
    next value at each pass, whatever the body assigned it
    (`for var i`); a step that is zero at run time runs no pass (the
    CPU's `range` stops the program there; a literal zero step is a
    compile error).
  - `a // b` is the floored quotient of integers (`-7 // 2` is -4) and
    `a % b` the floored remainder (the divisor's sign: `-7 % 2` is 1),
    at every int32 and uint32 value. On floats a kernel writes
    `floor(a / b)` and `a - b * floor(a / b)`, and `//` and `%` of floats
    are compile errors: the CPU's `//` differs from `floor(a / b)` where
    `a / b` rounds to an integer (`1.0 // 0.1` is 9.0, `floor(1.0 / 0.1)`
    10.0), and the CPU's `%` starts from the exact remainder where WGSL's
    float `%` is `x - y * trunc(x / y)` (`1e10 % 0.1` is 0.0884 on the
    CPU, 55.79 by WGSL's `%` on Metal).
  - An integer's `x ** k` (`int`, `int32`, `uint32`) takes a literal k
    from 0 to 16: k − 1 multiplications, the CPU's value for every base,
    a negative one included. Another exponent is a compile error: one
    read at run time may be negative, where the CPU stops.
  - A float's `x ** y` (`float32`, `float16`, `float`) takes every
    exponent, in three forms:
    - A literal integer exponent, written `3` or `3.0`, of either sign:
      repeated squaring. From the exponent's lowest bit, the power is the
      product of the squares `x`, `x * x`, `(x * x) * (x * x)`, … whose
      bit is set, multiplied in the order of the bits (`x ** 5` is
      `x * ((x * x) * (x * x))`); a negative exponent gives `1 / ` that
      power; 0 gives 1 and 1 gives x.
    - An integer exponent read at run time (`x ** n`, n an `int`: a
      `float` base, as pat converts `int` to `float` there): the same
      squarings in a loop: for the same exponent the literal form and
      the loop make the same products in the same order.
    - Any other exponent (a literal that is not an integer, a float read
      at run time): WGSL's `pow`, with the CPU's answers where the
      devices give others: 1 for a zero exponent and for a base of 1;
      for a zero base of either sign, 0 for a positive exponent and an
      infinity for a negative one, of the base's sign when the exponent
      is an odd integer (`(-0.0) ** 3.0` is -0.0, `(-0.0) ** -1.0` is
      -inf); for a negative base, NaN unless the exponent is an integer,
      else the power of the magnitude, negative for an odd exponent
      (`(-2.0) ** 2.0` is 4.0). A float16 power goes through float32.
  - The squarings are the CPU's same multiplications written in pat, bit
    for bit (measured on Metal and Vulkan), and differ from the CPU's
    `**`, which rounds once, in the last place: `x ** 3` on about a
    quarter of the float32 inputs, `x ** 5` on 40%, `x ** 16` on two
    thirds. Two differences remain on Metal, which wgpu compiles with
    fast math: a negative exponent's reciprocal is the device's division
    (one unit in the last place on 19% of the inputs on the M2; WGSL
    allows 2.5), and a long literal product, measured from `x ** 255`,
    may differ from the same squarings by up to 3 units in the last
    place in a kernel that holds several of them (about half the inputs
    on the M2 at 255 and 300; exact to 100, and exact in the loop at
    every exponent measured).
  - `pow` has the device's accuracy: 0 to 14 units in the last place on
    small cases on the M2 (`3.0 ** 10.0` is 59048.945, 59049.0 on the
    CPU), 45 on the M2 and 96 on an RTX 3060 for `1.1 ** 100.0`; a result
    below float32's normal range is 0.0 (`1e-20 ** 2.0`, 1e-40 on the
    CPU).
  - A kernel reads its parameters, its locals and module-level
    constants: a binding without `var` the module never assigns, of
    type `int`, `float`, `int32`, `uint32`, `float32`, `float16` or
    `bool`, its value built from literals, other constants (of its
    module or an imported one), arithmetic and conversions. The WGSL
    holds the value the CPU computes when the module starts, at the type
    the kernel reads (`int` as `i32`, `float` as `f32`; a value outside
    the type is a compile error). A local of the kernel with the name
    of a constant of its module is the kernel's own (a warning names
    the constant, spec/modules.md). std.math's `pi`, `e` and `tau` are their float32 values;
    `inf` and `nan` are compile errors (a kernel's floats are finite).
  - A kernel binds each name once, as a CPU function does
    (spec/ownership.md §2): a new value takes another name.
  - Literals: an `int` literal in int32's range (`int32(-2147483648)` and
    `uint32(3000000000)` included), a float literal in float32's range,
    rounded as the CPU rounds it to float32.
  - A `simd[T, 4]` with a scalar of its lane type, on either side: the
    scalar is in every lane, as on the CPU, for `+ - * /` and, on integer
    lanes, `& | ^ << >>` (the WGSL splats it, `vec4<u32>(s)`: WGSL mixes
    a vector and a scalar in arithmetic only). A shift's count is a
    scalar, the same in every lane, or a vector, lane by lane: a literal
    one from 0 to 31, one read at run time taken mod 32 in each lane
    (`(r << uint32(7)) | (r >> uint32(25))` rotates each lane; a ChaCha
    block on four rows of `simd[uint32, 4]`). `a == b` of two vectors is
    true when every lane is equal (WGSL's `all`), `a != b` when one lane
    differs (`any`). examples/gpu/kernel_cases.pat compares them with the
    CPU's on uint32 and int32 lanes.
  - Fixed-size arrays: `var s = [x] * N`, N an integer literal or a
    module-level constant, is a local array of `len([x]) * N` elements
    (1 to 65536) of x's type: a scalar of the kernel (`uint64` and
    `float16` included) or a `simd[T, 4]` (WGSL's function-scope `var s:
    array<u32, 16>`). Several items repeat in order (`[a, b] * 4` holds
    a, b, a, b, ...); each item is read once, before the array is filled.
    The body reads and writes it by element (`s[i]`, `s[i] = v`, `s[i] +=
    v`), `len(s)` is its length, and `s = [y] * N` of the same length and
    type fills it again; a count read at run time is a compile error, and
    so is the array used as a value (`var t = s`, an argument, a
    `return`): a kernel's arrays are its own locals, and a copy would
    break the CPU's list sharing. A literal index outside it is a compile
    error; one read at run time outside it is not checked (wgpu's bounds
    policy keeps the access inside the array, where the CPU stops). A
    kernel function holds arrays as an entry point does. A `for i in
    range(a, b)` with literal bounds, 1 to 16 passes, whose body indexes
    an array declared before it and has no `break` or `continue` of its
    own is unrolled: a block a pass, `i` a `let` of its value, so every
    index of the array the body computes from `i` is a constant and the
    device keeps the array in registers (with a dynamic index it stays in
    memory: std.gpu's sort ranks 1.25 times faster unrolled on the M2
    Pro). The values are the loop's.
  - A shift's count is any integer type (WGSL's `u32`); a literal count
    is from 0 to 31, and a count read at run time is taken mod 32, where
    the CPU stops (WGSL's rule, written out in the kernel: `x << 33` is
    `x << 1` on Metal and on an RTX 3060). `not n` of a number is
    `n == 0`; `and` and `or`
    take bools. `in` and `not in` are compile errors (a kernel holds no
    collection to search).
- Functions in a kernel: std.math's (`exp`, `log`, `sqrt`, `tanh`,
  `floor`, `fma`, ...) on any float type, `float32` and `float16`
  included (the result of the arguments' type), `abs`, `min` and `max`
  of two values, `f32_from_bits(u)` (WGSL's `bitcast<f32>`: a float
  parameter word) and `f32_bits(x)` (WGSL's `bitcast<u32>`, of a
  `float32` or a kernel's `float`); each is WGSL's builtin of the name
  (`log` the device's, at float32: not the CPU's correctly rounded one).
  A kernel also calls the program's kernel functions, an
  `AtomicBuffer`'s methods and the subgroup functions. A `GpuBuffer` the
  kernel never writes is bound read-only (`var<storage, read>`).
- Atomics: a parameter `cnt: AtomicBuffer[T]`, T `uint32` or `int32`, is
  a storage buffer of atomic words (WGSL `array<atomic<T>>`), bound
  read-write. The host binds a buffer as it binds a `GpuBuffer`
  (`buf.arg()`, or one of `dispatch`'s buffers): the kernel object holds
  no element type, so the element type of the host's buffer is the
  atomic's, a `GpuBuffer[uint32]` or a `GpuBuffer[int32]` (a buffer of
  another 4-byte type is read as T's bits). Its methods take the
  element's index (an `int`) first and are named as std.sync's `Atomic`
  names its own; each is WGSL's atomic builtin on that element:
  `load(i) -> T`; `store(i, v)`; `add(i, v) -> T`, `sub(i, v) -> T`,
  `max(i, v) -> T`, `min(i, v) -> T`, `bit_and(i, v) -> T`,
  `bit_or(i, v) -> T`, `bit_xor(i, v) -> T` and `exchange(i, v) -> T`,
  each giving the element's value before; `compare_exchange(i,
  expected, new) -> bool`, true when it stored `new`; `len(cnt)` and
  `cnt.len()`. On the CPU each method is a panic. The book's counter is
  `@kernel def count(x: GpuBuffer[float32], cnt: AtomicBuffer[uint32],
  limit: float32, id: simd[int, 4])` with the body `if i < len(x) and
  x[i] > limit: cnt.add(0, uint32(1))`; examples/gpu/kernel_cases.pat
  runs it on 0.0 to 255.0 above 10.0 (245) and runs each method.
  - Two differences from std.sync's `Atomic`: `compare_exchange` is
    WGSL's weak form, which may give false although the element was
    `expected` (nothing is stored then), where std.sync's is exact; a
    kernel loops until it gives true:

    ```pat
    var done = false
    while not done:
        var old = s.load(0)
        done = s.compare_exchange(0, old, f32_bits(f32_from_bits(old) + x[i]))
    ```

    `add` and `sub` wrap as the kernel's `+` and `-` do (`add` of 1 to
    int32's greatest value gives its least), where std.sync's `add`
    panics on overflow.
  - An `AtomicBuffer` is read and written by its methods: `cnt[i]`,
    `cnt[i] = v` and `cnt[i] += v` are compile errors naming `load`,
    `store` and `add`. An `AtomicBuffer` of another T is a compile
    error, of `uint64` too (atomics on 64-bit words: Metal has only
    their max and min), and so are atomics in workgroup memory (a
    `Workgroup`'s `add`, a `Workgroup[AtomicBuffer[T], N]`).
  - A method's operands that are not literals or names are bound to a
    `let` before the statement whose value the method is. A method in a
    branch of a conditional expression (WGSL's `select` computes both
    branches) or in the middle of a comparison chain (WGSL reads it
    twice) is a compile error; a `range` bound that calls one is read
    once, before the first pass.
- Subgroup functions (std.gpu's; the device's `SUBGROUP` feature, no
  `enable` line), each WGSL's builtin of the corresponding name. A
  subgroup is a set of a workgroup's invocations the device runs
  together; its size is the device's and the invocations active at a
  call are the driver's: pat assumes no size. The reductions, the scans
  and the ballot are over the subgroup's active invocations, those that
  reach the call.
  - `subgroup_size() -> int` (WGSL `subgroup_size`) and
    `subgroup_invocation() -> int`, the invocation's place in its
    subgroup, 0 to `subgroup_size() - 1` (`subgroup_invocation_id`): the
    entry point's builtin parameters, declared when the kernel reads
    them. In a kernel function they are compile errors naming the fix
    (pass the value as an argument): WGSL gives them to the entry point
    only.
  - `subgroup_add(x)`, `subgroup_mul(x)`, `subgroup_min(x)` and
    `subgroup_max(x)` of a number (`int`, `int32`, `uint32`, `float`,
    `float32`, `float16`); `subgroup_and(x)`, `subgroup_or(x)` and
    `subgroup_xor(x)` of an integer (`int`, `int32`, `uint32`);
    `subgroup_all(c)` and `subgroup_any(c)` of a bool: the reduction
    over the active invocations, the same value on each. An integer sum
    or product wraps; a float sum's or product's order is the device's.
  - `subgroup_exclusive_add(x)` and `subgroup_exclusive_mul(x)`: the
    sum or product over the active invocations of a lesser place (0 and
    1 on the first); `subgroup_inclusive_add(x)` and
    `subgroup_inclusive_mul(x)`: over those of a place up to this one's.
  - `subgroup_ballot(c) -> simd[uint32, 4]`: the active invocations where
    c holds, place k as bit k % 32 of lane k // 32.
  - `subgroup_broadcast_first(x)`: x of the active invocation of the
    least place; `subgroup_broadcast(x, k)`, k a literal from 0 to 127: x
    of the invocation at place k; `subgroup_shuffle(x, k)`, k read at run
    time: the same; `subgroup_shuffle_xor(x, mask)`,
    `subgroup_shuffle_up(x, delta)`, `subgroup_shuffle_down(x, delta)`: x
    of the invocation at place `p ^ mask`, `p - delta`, `p + delta`, p
    this one's. Of a number (a bool is a compile error). Where that
    invocation is not active or the place is not the subgroup's, the
    value is WGSL's indeterminate value, not a value pat defines.
  - `subgroup_barrier()`: WGSL's `subgroupBarrier()` (the device's
    `SUBGROUP_BARRIER` feature).
  - naga 29 has no `subgroupElect`, and std.gpu no `subgroup_elect()`:
    an invocation is its subgroup's elected one (the active one of the
    least place) when `subgroup_invocation() ==
    subgroup_broadcast_first(subgroup_invocation())`.
  - A subgroup function of a `uint64` is a compile error (Metal has none
    on 64-bit integers); one in a branch of a conditional expression is
    a compile error (WGSL's `select` would run it on the invocations of
    both branches). The operands of one that is its statement's value
    are bound to a `let` first. A kernel function calls the functions
    but `subgroup_size` and `subgroup_invocation`.
- `uint64` in a kernel is WGSL's `u64` (the device's `SHADER_INT64`): a
  buffer's element (8 bytes on both sides), a local, a scalar parameter
  (two parameter words), a kernel function's parameter or result, a
  module-level constant (beyond 2^63 included). Its literals are
  WGSL's (`5lu`): `uint64(k)` of an integer literal is the literal, and
  a negative one is a compile error.
  - Its arithmetic wraps at 64 bits (the kernel's rule; the CPU stops
    where an operation overflows, and examples/gpu/kernel_cases.pat
    compares on inputs where it does not). `/`, `//` and `%` are
    unsigned with WGSL's values by zero (the dividend, the dividend, 0),
    computed by a helper that divides without WGSL's `u64` `/` and `%`
    (naga 29's Metal writer emits those in a form Metal refuses);
    comparisons, `&`, `|`, `^`, `~`, `not`, `min`, `max`, `**` with a
    literal exponent from 0 to 16 and a conditional are WGSL's.
  - `Workgroup[uint64, N]` is N words of workgroup memory, zero at the
    start as every `Workgroup` is (examples/gpu/kernel_cases.pat: words
    stored, a barrier, others' words read, on Metal and Vulkan).
  - A shift's literal count is from 0 to 63 (a `uint64(3)` count is the
    literal 3); a count read at run time is
    taken mod 64, where the CPU stops (WGSL's rule, written out in the
    WGSL: Vulkan leaves a count from 64 on undefined).
  - Conversions: `uint64(x)` of an `int` or an `int32` is x's two's
    complement at 64 bits (`uint64(-1)` is 2^64 - 1, where the CPU
    stops), of a `uint32` its value, of a float its value truncated
    toward zero, 0 below 0 and 18446742974197923840 (the largest float32
    below 2^64) beyond the range, where the CPU stops. `uint32(x)`,
    `int32(x)` and `int(x)` of a uint64 are its low 32 bits (two's
    complement for the signed ones), where the CPU stops beyond the
    type. `float32(x)` and `float(x)` round once to the nearest float32,
    ties to even, as the CPU's `float32` of a uint64 or an `int` does
    (2^63 + 2^39 + 1 is 2^63 + 2^40 on both).
  - An index is an `int`, an `int32` or a `uint32`: a `uint64` index is
    a compile error naming the conversion (`buf[int(k)]`).
    `simd[uint64, 4]`, `AtomicBuffer[uint64]` and the subgroup functions
    of a uint64 are compile errors (Metal has only the max and min of
    64-bit atomics, a device limit pat does not emulate); `abs` of
    a uint64 is one on the CPU too.

### Cooperative matrices in pat (level 3)

- `CoopMat[M, N, T, Role]` — a cooperative matrix in a `@kernel` body
  only. M and N are compile-time sizes (square 8x8 or 16x16 — the shapes
  naga's WGSL spells), T is `float16` or `float32`, and Role is `A`, `B`
  or `C` (`matrix_a` / `matrix_b` / `accumulator`). A device has its
  own shapes (an Apple GPU 8 x 8 of float32 or float16, an NVIDIA card
  16 x 16 of float16): `kernel(...)` compares the kernel's matrices with
  the ones the adapter reports, and a miss is a `GpuError` naming the
  products the device has.
- `coop_mat()` — the zero matrix; its type comes from the annotation
  (`var acc: CoopMat[16, 16, float16, C] = coop_mat()`).
- `coop_load(buf, offset, stride) -> CoopMat[M, N, T, Role]` — read a
  matrix from a `GpuBuffer[T]` or a `Workgroup[T, N]` array (T
  matching): element (i, j) is `buf[offset + i * stride + j]`; M, N,
  Role from the annotation. Lowers to WGSL `coopLoad<coop_matMxN<T, R>>(&buf[offset],
  stride)`.
- `coop_load_t(buf, offset, stride) -> CoopMat[M, N, T, Role]` — the
  transpose: element (i, j) is `buf[offset + j * stride + i]` (a block
  of a matrix stored transposed, read as is). Lowers to `coopLoadT`
  (Metal: `simdgroup_load` with its transpose flag).
- `coop_mul_add(a, b, c) -> CoopMat[M, N, T, C]` — `c + a * b` on the
  tensor cores; a is `CoopMat[M, K, T, A]`, b `CoopMat[K, N, T, B]`,
  c `CoopMat[M, N, T, C]` (checked). Lowers to `coopMultiplyAdd`.
- `coop_store(buf, offset, stride, m)` — write m back to the buffer (a
  `var GpuBuffer[T]`) or the workgroup array. Fragments loaded straight
  from the buffers (`coop_load` / `coop_load_t`, no workgroup memory, no
  barrier) are the
  fast path, about 4 TFLOPS on an M2 Pro against 1.4 for tiles staged in
  workgroup memory; the staged tiles serve a matrix's edges (zeros past
  them): a neural-network library's matrix products.
  Lowers to `coopStore(m, &buf[offset], stride)`, an offset or a stride
  that is not a literal bound to a name first.
- The emitter adds `enable f16;` / `enable wgpu_cooperative_matrix;`
  when needed and sizes the workgroup to the matrix (an MxM coopmat
  runs in an MxM workgroup). On the host, f16 buffer contents are
  carried as `uint16` bit patterns (`ptr[float16]` is not supported in
  the compiled modes yet); the kernel binds the same bytes as
  `array<f16>`.

## Errors

- `trait Error: def message(self) -> str` — required for `raise`
- the builtin error types, by channel ([types.md, What `try`
  catches](types.md#what-try-catches)): the declared errors `IoError`,
  `ValueError` (raised, listed in `throws`, caught); the faults
  `RuntimeError`, `IndexError`, `KeyError`, `AssertError`, `TypeError`,
  `NameError`, `AttributeError`, `PoisonError`, `ImportError` (panics
  only)
