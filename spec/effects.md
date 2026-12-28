# What a function may do: `@no_alloc` and `@no_panic`

An interrupt handler, an allocator, a signal handler or a real-time loop
runs where memory cannot be asked for and where a panic has no one to
report to. Two decorators say it of a function, and the compiler refuses
the program when it is not so:

- **`@no_alloc`**: nothing the function reaches allocates or frees memory,
  or changes a value's reference count.
- **`@no_panic`**: nothing the function reaches can panic.

```pat
"""An interrupt handler that puts what it reads in a ring."""

from std.ptr import static_alloc

SIZE = 256
RING: ptr[uint32] = static_alloc(SIZE)
var head = 0
var tail = 0
var lost = 0

@no_alloc
@no_panic
export def on_interrupt(device: ptr[uint32]) -> none:
    """Acknowledge the device and keep its word.

    device: its registers.
    """
    unsafe:
        word = device.read_volatile(3)
        device.write_volatile(4, word)
        if head.wrapping_sub(tail) < SIZE:
            RING[head % SIZE] = word
            head = head.wrapping_add(1)
        else:
            lost = lost.wrapping_add(1)
```

They go on a function of a module, an exported one included, and on a
method, an operator or a static method, alone or both. They take no
argument. A function inside another, and a `@kernel`, do not take them.

## What is followed

Only the function that makes the promise is marked. The compiler follows
every call from it: functions, methods, operators and trait methods, the
functions of the standard library and of the runtime, `for` over a value,
the drops at the end of a scope. The error is at the program's line that
leads to the refused operation, and gives the way there:

```
timer.pat:38:20: error: `on_interrupt` is `@no_panic`, but `+` can overflow
(`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option):
`on_interrupt` (main.pat:12) -> `timer_next` (timer.pat:38)
```

- **A generic function** is checked for each set of types the program uses
  it with; one that nothing calls is not checked.
- **A function of an `extern "C"` block** is trusted: its declaration
  says what it does, as its call is `unsafe`. `malloc`, `calloc`,
  `realloc` and `free` allocate and free, whoever defines them.
- **A function value** (a parameter `f: fn(int) -> int`, a lambda, a
  closure) is refused where it is called: its code is not known there.
  Making a closure allocates.

The answer is the same for `patc --check`, `pat check`, the editor, the
interpreter, the JIT, every build and every target, whatever their options
(`--no-overflow-checks` included). The REPL and the notebooks, where a later
definition may replace one, take the decorators and do not check them.

## `@no_alloc`

| Refused | Accepted |
|---|---|
| making a list, a dict, a set, a text, an f-string, a closure, an instance of a class that is a box, an enum's value that is one | integers, floats, `bool`, `char`, fixed-width numbers, `simd` values, `ptr[T]`; the values of a small `@copy` class; a tuple that is unpacked, an `Option` or a `Result` that is matched |
| `print`; a `raise`, whose error is a box | the panics: what one does is outside the promise, the text it computes (`panic(f"…")`) is not |
| keeping one more reference to a box (`b = a`, a field given to a variable), a text's literal | reading and writing scalar fields of a parameter, its methods, `len(xs)`, `xs[i]` of scalars |
| `append` and what else may make a container larger; `xs[i] = v` in a list, which releases what was there | `TABLE[i]`, `len(TABLE)`, `for x in TABLE` of a constant table (spec/style.md, "Globals") |
| `alloc`, `p.resize`, `p.free` of std.ptr | `p[i]`, `p.offset(n)`, the volatile accesses, the fields of a `@c_layout` class, `ptr_of(TABLE)`, the regions of `static_alloc` |
| a module variable that holds a box | a module variable of a scalar type or a `ptr[T]` |

An allocator is `@no_alloc` alone, and may panic:

```pat
from std.ptr import static_alloc

SIZE = 1 << 20
ROOM: ptr[uint8] = static_alloc(SIZE, align = 16)
var next = 0

@no_alloc
export def malloc(n: int) -> ptr[uint8]:
    """The next bytes of the room.

    n: how many.
    returns: their address; null when there is no room.
    """
    size = (n + 15) & ~15
    if size > SIZE - next:
        return null()
    at = next
    next += size
    unsafe:
        return ROOM.offset(at)
```

## `@no_panic`

What may panic is refused unless the compiler proves that it does not.

| Operation | Accepted when |
|---|---|
| `+`, `-`, `*`, the negation, `+=`… | the result is proved within the type. Else: `wrapping_add`, `wrapping_sub`, `wrapping_mul`, `wrapping_neg`, or `checked_add`… and a `match` |
| `uint8(x)`, `int(u)`… of an integer | the value is proved within the type; `uint8(x & 0xff)` keeps the low bits |
| `int(x)` of a float, `**` of integers | never |
| `a // b`, `a % b`, `a / b` of integers | `b` is proved positive, or below -1 |
| `a << n`, `a >> n` | `n` is proved between 0 and the width less one |
| `TABLE[i]` | `i` is proved within the table |
| `xs[i]` of a list, `for x in xs`, `d[k]`, `s[i]` | never: the length is a value of the program's, not of the type |
| `range(a, b, step)` | `step` is proved other than zero |
| `panic(…)`, `assert`, `.unwrap()`, `.expect(…)`, `exit(…)` | the compiler proves that they are not reached |
| what allocates (it can fail), what gives up a reference to a box (its `drop` runs) | never |
| a module variable | it always has its value: see below |

`match`, `unwrap_or`, `?` and `try` are no panic. An error that is raised is
allocated, so a function that raises one is refused by both decorators.

**A module variable** may be read before its statement has run
(`NameError`, spec/modules.md). It always has its value when it is of a
scalar type or a `ptr[T]`, its first binding is a statement of the module's
top level, to a constant expression, `null()` or `static_alloc(…)`, and no
statement before it calls code that may read it. The same rule holds with
and without an operating system.

Where there is an operating system, the entry that C calls for an exported
function prepares the runtime at its first call. That is outside the
promise, which is the function's.

Outside the promise too are what a wrong address does (`p[i]`), a stack that is
too small, a loop that does not end, and what an `extern "C"` function does.
`PAT_DEBUG_PTR` (spec/tooling.md) is a debugging aid: the functions that a
`@no_panic` function reaches do not make its check of null pointers, those
that others call too included.

### What the compiler proves

Each integer has an interval, from the smallest value it may have to the
largest. The proof is a bound on that interval, and takes nothing else into
account: no relation between two variables, no divisibility.

- **A constant** has its value. **Any other value** (a parameter, what a
  call returns, a field, an element, a module variable) is anywhere in its
  type: an `int` anywhere, a `uint8` from 0 to 255.
- **An operation** has the interval its operands' give: `a + b`, `a - b`,
  `a * b`, `-a`; `x % 256` is from 0 to 255 and `x // 256`, `x >> 8` are
  that much smaller; `x & 0xff` is from 0 to 255; `x | y` and `x ^ y` of
  values that are not negative stay within as many bits;
  `a if cond else b` has both. A conversion keeps the interval. So
  `8 + head % 256` is from 8 to 263, and `uint32(x & 0xff)` fits.
- **After an operation that is checked**, its result is within its type; a
  `checked_add` gives the interval of the type.
- **A comparison** (`<`, `<=`, `>`, `>=`, `==`, `!=`) narrows both of its
  sides where it holds and where it does not: in the branches of an `if`, a
  `while`, a conditional expression, after an `if` that leaves (`return`,
  `break`, `continue`), through `and`, `or`, `not` and `a <= x < b`. It
  narrows **local variables and parameters**. A module variable, a field and
  an element are read again at each use, and something else may have written
  them: take a copy, and compare that.

  ```pat
  n = count
  if n < 4:
      return n + 1
  ```

- **`for i in range(a, b, step)`**: with a constant step, `i` is from the
  smallest `a` to the largest `b`, `b` left out.
- **A variable that a loop changes** has, in the loop and after it, the
  bounds that a comparison in the loop gives it; on a side that no
  comparison limits, its type's. `while i < 10: i += 1` is accepted.
  `n += 1` in a `for` is refused when nothing in the loop compares `n`:
  write `n = n.wrapping_add(1)`, or `n = (n + 1) % 8`.

Where the proof holds, the check is not in the program: neither the test nor
the call.
