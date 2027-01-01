# pat style — `patfmt` and docstrings

`patfmt` is the canonical formatter: it rebuilds a file from its syntax
tree in one fixed layout. Style debates end here (gofmt attitude). It
never changes what a program does — a formatted file runs byte-identical
to its source — and nothing in `patc` or `pat run` rejects unformatted
code; run it on save or as `patfmt --check` in CI.

```
patfmt <file.pat>            # the formatted text on stdout
patfmt -w <file.pat>...      # rewrite in place
patfmt --check <file.pat>... # print the unformatted names; exit 1 if any
patfmt --check <file.md>...  # the same for the ```pat blocks of Markdown
```

A Markdown file (`.md`, `.markdown`) has its ` ```pat ` and `~~~pat`
blocks formatted as snippets: the same layout, with the docstrings
normalized where written and never added (a snippet is an excerpt, not a
module). Every byte outside those blocks is kept, and a block indented
under its fence keeps that indentation. A block that does not parse is
left as written and reported as `file.md:line:col: message`, the line
counted in the Markdown file — `patfmt --check` on a book is also a
parse check of its examples.

A file that starts with a byte order mark keeps it.

## Layout

- Indentation: 4 spaces (tabs are a lexical error).
- One blank line between top-level definitions (`def`, `class`, `enum`,
  `trait`, `extern`), and before each method in a class or enum body.
  Elsewhere the source's blank lines are kept, collapsed to one.
- Spaces around binary operators and `=`, after commas and colons, none
  inside brackets: `f(a, b)`, `{"k": v}`, `xs[i:j]`, `x = 1`,
  `f(x = 1)`.
- Parentheses the programmer wrote are kept; parentheses the grammar
  needs are added: `(a + b) * c`, `not (x and y)`, `spawn (f() + 1)`.
- Strings are double-quoted (`"..."`, `f"..."`, `r"..."`); chars are
  single-quoted (`'a'`, `'\n'`). Each escape stays as written (`"\u200b"`,
  `"\x41"`), and so does a character written as itself; in new quotes, a
  double quote becomes `\"` and a line break `\n`. A raw string that holds
  either keeps its own quotes (`r'a"b'`). Int and float literals keep their
  spelling (`0xFF`, `1_000`, `1e-9`).
- Comments are kept: an own-line comment stays on its own line, before
  the next statement, field, variant or signature (of a trait or an
  `extern` block), at the block's indentation; a comment after code
  stays on that line, two spaces after the code. Comments directly above
  a definition (no blank line between) stay attached to it: the blank
  line that separates definitions goes above them.
  Comments above the module docstring (a file's header) stay above
  it.
- Docstrings are triple-quoted, first in the body, and completed against
  the signature (below).
- Lines are at most 100 columns where the code allows it. A binding,
  expression statement or `return` whose value is a call or a list,
  dict, set or tuple literal is written one element per line when it is
  longer, or when comments sit inside it (they stay at their elements):
  the opening bracket ends the first line, each element follows on its
  own line with a trailing comma, the closing bracket starts the last
  line. A shorter one without comments is joined on one line. A `def`
  signature longer than the width has one parameter per line. A
  `from m import` list longer than the width, or with comments among
  its names, is written in parentheses, one name per line with a
  trailing comma; a shorter one without comments is joined on one line,
  without parentheses.
- A longer one whose value is an operator chain (`and`/`or`, a
  comparison, `+ -`, `* / // %`, `|`, `&`, `^`, the shifts) is written in parentheses, one
  operand per line, each after its operator (black's layout):

  ```pat
  var total = (
      base_price * quantity
      + shipping_cost
      - discount_for_this_customer
  )
  ```

- An element of an exploded value that is still longer than the width
  is exploded in turn, one level deeper. `assert` and `raise` wrap as a
  binding does.
- The header of an `if`, `elif`, `while`, `for` or a one-item `with` wraps its condition or
  iterable the same way when longer: a call or literal one element per
  line, a chain one operand per line, `):` (or `]:`) closing the header.
- Not in v1: wrapping a long string or an operator chain inside an
  exploded element, a `with` of several items, and import ordering.

## Names

- **Lowercase:** the built-in types, those the language gives a literal
  or a syntax (`int`, `float`, `bool`, `char`, `str`, `none`, `list`,
  `dict`, `set`, `tuple`, `range`, `ptr`, `type`); values (variables,
  functions, `true`, `false`, `none`); modules.
- **CapWords:** types defined as a class, enum or trait — in the
  standard library (`Option`, `Result`, `Iterable`, `File`, `Task`,
  `Arc`, `Add`, `IoError`) or in user code — and enum variants (`Some`,
  `None`, `Ok`, `Err`), which construct values like class names do.

A built-in type and its value or constructor share their spelling:
`none` is the value and its type (`-> none`, `Result[none, IoError]`),
`list` and `range` name the type and build it.

`None` is the empty `Option`, never the type of `none`. Python writes
`-> None` for a function that returns nothing; in pat that is `-> none`,
or no return type at all, and `-> None` is a compile error saying so.
- **ALL_CAPS:** a module-level constant — an immutable binding of a
  literal at the top of the file (`SEED: uint32 = 939820`, `TAB10 =
  [...]`). This is how magic numbers get named; see "Globals" below.

## Globals

Keep module-level bindings minimal (spec/modules.md runs them once per
module, in dependency order, before the entry's `main`):

- **Constants in ALL_CAPS at the top of the file are good practice**
  (`SEED: uint32 = 939820`). An immutable binding of a literal costs
  nothing at run time: the backends fold it to the literal at each use.
  A builtin numeric conversion of a literal in the type's range is a
  literal of that type (`NEG_ZERO = uint64(0x8000000000000000)`,
  `MINUS = int32(-1)`, `HALF = float32(1.5)`, `THREE = float(3)`), and
  folds alike. A binding below a top-level call is read as a global by
  the functions that call may reach (each read tests that the binding's
  statement ran: spec/modules.md, Namespaces), and folded everywhere
  else. A global of a scalar type (int, float, bool, char, a fixed-width
  type but float16 and bfloat16) is a word in the program's data: its
  read is a load and the test of its set flag.
  A constant expression is one too: the arithmetic, bitwise and shift
  operators, the comparisons, `-`, `+`, `~` and the conversions above,
  on literals and on the constants bound above it, another module's
  included (`PAGE = 1 << 12`, `LAST = mem.PAGE - 1`). Its value is the
  one the program would compute; an operation that panics (an overflow,
  a division by zero, a shift out of range) panics when its statement
  runs.
  A table — an immutable binding of a list literal of constant
  expressions of one scalar type (`BITCNT = [4, 1, 1, 2]`,
  `T: list[uint8] = [...]`, `EDGES = [0, PAGE, PAGE * 2]`), or of one
  repeated (`[0] * 64`), up to 512 KB of elements — is constant data in
  the compiled modes: `BITCNT[i]` is a bounds-checked load from it,
  `len(BITCNT)` a constant, as fast as a local list. It stays so while
  the program only reads it: indexes it, takes its length, or passes it
  to a parameter that is not `var` or `own` of a function that does the same (the
  standard library's included: printing, comparing, slicing, `sum`,
  `sorted`, `in`, a `for` over it). Any other use (a mutating method,
  a `var` or `own` argument, an alias `u = BITCNT`, a lambda that
  returns it) leaves it an ordinary list, read through the list's code.
  Declare it `private` when only its own module should see it.
  A constant text gives a table too, of its characters or of its bytes:
  a binding to `list("…")` (`list[char]`), to `encode_utf8("…")` of
  std.crypto (`list[uint8]`), the text a string literal or a constant
  bound to one, or to `embed_bytes("path")`. The characters take 8 bytes
  each, the bytes one. A kernel's message, sent before anything is
  initialized (spec/tooling.md):

  ```pat
  BANNER = encode_utf8("booting\n")

  export def banner() -> none:
      """Send the message."""
      for c in BANNER:
          send(c)
  ```
- **No top-level calls.** Initialization that computes (reading a config
  file, building a cache) belongs in `main()` or in a function `main()`
  calls — not in statements that run at import. A module should be
  importable for its names without side effects beyond its constants.
- **`main()` for the program.** The vast majority of code lives in
  functions called from the entry's `main`; top-level statements are for
  declarations and constants only.
- **`var` globals are legal but discouraged** — they are mutable shared
  state (and the one place the language needs them is the REPL, which
  rebinds its session's globals). Prefer passing state explicitly; when
  a program genuinely has global state (a cache, a counter), declare it
  `private var` at the top and touch it from few functions.

## Docstrings

Every module, function, method, `operator`, `class`, `enum` and `trait`
has a docstring: a string literal as the first statement of its body.
A missing docstring is a compile error (`patc`, `patc --check`,
`pat run`); `patfmt` inserts a placeholder. The template ties the
docstring to the signature so that drift is caught mechanically:

```pat
def longer(a: str, b: str) -> ref str:
    """The longer of two strings.

    a, b: the candidates; on a tie, b wins.
    returns: a borrow of the longer string.
    """
    if len(a) > len(b):
        return a
    return b

def parse_port(text: str) -> int throws ValueError:
    """Parse a TCP port number.

    text: decimal digits, optionally surrounded by spaces.
    returns: the port, 1 to 65535.
    throws ValueError: text is not a number in that range.
    """
    match text.parse_int():
        case Some(p) if 1 <= p and p <= 65535:
            return p
        case _:
            raise ValueError(f"not a port: {text}")
```

- **Summary**: the first paragraph, one sentence, on one line or
  several (the lines up to a blank line). Always required.
- **Parameters**: one entry per parameter, `name: meaning`, in signature
  order (a meaning may continue on the next lines, which are kept as
  written); several names may share a line (`a, b: ...`) when they share a
  meaning. `self` is never listed. Names are never followed by types —
  the signature has them.
- **returns**: `returns: meaning`, required when the return type is not
  `none`; absent otherwise.
- **throws**: `throws Type: when`, one line per type in the `throws`
  clause, in that order.
- Free prose may follow the summary, before the structured lines.
- **Rule (b)**: a function with no parameters, no result and no declared
  errors needs only the summary (`main`, most procedures).
- **Classes and enums**: the same template over fields and variants
  (`items: the lines of the cart, in insertion order.`,
  `Circle: a circle, by radius.`); a class with no fields needs only the
  summary. Traits document only the summary.

What `patfmt` does with a docstring:

- none: the whole template is inserted with `TODO` in every slot;
- a missing parameter / `returns` / `throws` line: inserted with `TODO`,
  at its signature position;
- a line describing a name that is not in the signature: kept, marked
  `[not a parameter]` (`[not a field]`, `[not a variant]`,
  `[no result]`, `[not declared]`) — a renamed parameter shows as one
  marked line and one `TODO`, which is right: the meaning may have
  changed;
- lines put in signature order; a blank line after the summary;
- the text kept as the source spells it: escapes stay escapes (`\r\n`
  in a docstring is four characters, not a line break), and the lines
  of a summary or of a continued entry stay as they are.

What the lint reports (warnings, so a half-documented file still runs):
a `TODO` placeholder; an undescribed parameter, result or error; a line
describing something that is not in the signature; a missing summary.
The warning names the function and the slot.

## Harmonization

Beyond layout, three rules keep the code compact and uniform (decided
2026-11-07):

- **Compact first**: fewer lines doing the same thing wins. When a
  construct says it in less code (`match` where a chain of `if`s would
  do, a comprehension where a loop would do, a default where a
  conditional would do), use it.
- **`match` over repeated `if`s on one expression**: when several `if`
  (or `elif`) statements test the *same* variable against constants or
  enum variants — a box-tag dispatch, a status code, an option kind, a
  command name — write one `match` on that variable instead. Keep
  `if`/`elif` for genuine conditions (ranges, inequalities, `is_some()`).
  Note: a `case` pattern matches literals and variants, not named
  constants (`case TAG_INT:` binds a variable); write `case 0:  #
  TAG_INT`, or map the value to an enum first and match the variants.
- **Methods over free functions on a type**: an operation on a value of
  class `T` is a method of `T` (`r.matches(path)`, `spec.convert(raw)`),
  not a free function taking it (`route_match(r, path)`). Free functions
  remain for constructors (`parse_route(...)`), conversions between
  types, and helpers that are polymorphic over several types.
