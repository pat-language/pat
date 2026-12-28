# pat modules

A **module** is a `.pat` file. A program is the entry file given to
`pat run` / `patc` and, transitively, the files it imports.

## Imports

```pat
import modules.geometry as geo        # a module alias
from modules.shapes.circle import Circle, area as circle_area
```

- `import a.b [as m]` loads `<root>/a/b.pat`, where `<root>` is the
  importing module's **package directory**: the entry file's directory
  for the program's own modules, the dependency's directory for a
  dependency's modules (spec/tooling.md, Projects). A dependency's
  modules import each other by their bare names (`import index`) and
  reach their own files, whatever modules the program defines. The alias
  is `m`, or the last component (`b`).
- A file is one module, whatever path imports it: a dependency's `index`
  imported as `mylib.index` by the program and as `index` by its
  sibling is one module, loaded and initialized once, its names the
  same through either path.
- A module sees its own definitions, the builtins, std and the names it
  imports itself. A name another module defines or imports is not
  passed on to that module's importers: using it is a compile error at
  the use, naming the module to import it from (`` `helper` is not
  defined in this module: it is defined in `b`, which this module must
  import itself (`from b import helper`) ``), as Python's NameError.
- `from a.b import x [as y], z` binds the names directly. A long list
  goes in parentheses, over as many lines as it needs, with an optional
  trailing comma (Python's form):

  ```pat
  from modules.shapes import (
      Circle,
      Square,
      area as shape_area,
  )
  ```
- `std.*` is the builtin standard library, never a file; its modules
  import in the same forms (`import std.math`, then `math.sqrt`;
  `from std.fs import exists as file_exists`). The module must be a std
  module, and each name `from std.X import`
  brings in must be one pat defines; otherwise the import line is a
  compile error (`` no std module `std.sys` ``, `` `std.process` has no
  name `turlututu` ``). A name that belongs to another std module is
  the same error, with the module that has it (`from std.process import
  argv`: "it is in std.args"). Each name is in the module whose
  section of spec/stdlib.md documents it, and a few in a second one as
  well: `std.task` also gives `Channel`, `set_threads`, `yield_now`
  and `spawn_blocking`; `std.future` `yield_now`; `std.io` `print` and
  `eprint`; `std.dataframe` `read_parquet` and `write_parquet`;
  `std.plot` `newick`; `std.gz` and `std.gzip` the same names. A
  module gives the names it defines and no others: a builtin of no
  module (`len`, the error types) is used without an import, and
  importing it from a std module is the same error (`from std.process
  import len`: "`len` is a builtin: use it without an import").
- A module loads once. Modules initialize in dependency order: an
  imported module's top-level statements run before the importer's, each
  exactly once; the entry's run last, then its `main`. The std modules
  a program imports initialize first, before any of the program's
  modules: a top-level statement of the program that calls into std
  (`main()` at the top level, `R = chacha8(uint64(7))`) finds std's
  module-level bindings bound. Only the entry's `main` runs: a `main` in
  an imported module is a plain function of that module (`m.main()`
  calls it). A library (`--lib`, `--pymodule`) runs the same top-level
  statements in the same order at its first exported call, and no `main`
  (spec/ownership.md §9).
- An import cycle is a compile error (`import cycle: a.pat -> b.pat ->
  a.pat`); a missing file, or a name the module does not define, is a
  compile error at the import.

## Namespaces

Each module has its own module-level names — functions, classes, enums
(and their variants), traits, top-level bindings, extern functions. Two
modules may define the same name; each module's uses reach its own
definition, and an importer reaches either through the module:

```pat
import geo.flat as flat
import geo.polar
from geo.polar import Vec2 as Polar

var a: flat.Vec2 = flat.Vec2(3.0, 4.0)   # a type through its module
var p: Polar = polar.Vec2(2.0, 0.5)
match polar.quadrant(p):
    case polar.East: ...                  # a variant through its module
    case polar.Other(t): ...
```

- `m.x` names the `x` of the module bound to `m`, in an expression, in a
  type (`m.Vec2`, `list[m.Vec2]`) and in a pattern (`m.Some`,
  `m.Big(n)`), also where a local binding named `x` is in scope
  (`var score = 1` then `score += scoring.score(n)`). `m.x` where `m`
  does not define `x` is an error. A
  module-level binding declared `private` (spec/ownership.md#5b) is
  defined for its own module only: `from m import x` and `m.x` on it are
  errors ("name `x` of module `m` is private").
- `from m import x [as y]` binds `y` (or `x`) to `m`'s `x`. Importing a
  name the module itself defines is an error (import it under another
  name).
- Within a module, its own names are reached unqualified.
- A function's body reads every module-level binding of its module,
  wherever the module writes the binding: above the function or below
  it, as Python's functions do. So do a method's body, a nested
  function's and a lambda's. The checker types the read at the
  binding's type. The read takes the binding's value when the code
  runs: the binding's statement runs in its module's initialization
  (Imports), and a function called before it (from an earlier top-level
  statement) finds the binding unbound. The program then panics with
  `NameError: undefined global `X``, naming the binding, in every mode,
  where Python raises its `NameError`. (On a target without an operating
  system a binding that is initialised data has its value from the start:
  spec/tooling.md, "Start and end".)
- Inside a function, a parameter, a `var` local, an annotated one (`x: T
  = ...`), a loop variable or a pattern's binding of the same name shadows a module-level name from
  where it is bound to the end of its block. When the module-level name
  is a definition of the function's own module (a constant, a global, a
  function, a class, an enum, a trait or a type), the shadowing is a
  warning naming the definition's line; a built-in, a std function or
  an imported name is shadowed silently (std grows without breaking a
  program). `x = ...` where `x` is a
  module-level binding assigns it: a `var` one changes, an immutable
  one is a compile error (spec/ownership.md §2). It does so wherever the
  module writes the binding, above the function or below it, and from a
  method, a nested function or a lambda alike. The module-level bindings
  of a function are its module's own and those `from m import x` names:
  a name only another module defines is the function's to take, and `x =
  ...` binds a local. Another module's
  bindings are immutable alike: `m.T.append(x)` and, after `from m
  import T`, `T[0] = x` are errors unless `m` declares `var T`.

Linking: the checker, the interpreter and the backends see one linked
program. A name defined in one module links under itself, so a program
whose names are all distinct links exactly as written. A name defined in
more than one module links, in each imported module, under its
qualified name (`geo.flat.Vec2`); the entry file's keeps its name. An
imported module's extern functions always link qualified, so a builtin
of the same name (std.fs's `open`) stays the importer's; they keep their
C symbol. A module's own definition named like a builtin or a std name
(`read_file`) links qualified too, the entry file's included: it is that
module's, and every other module's `read_file` stays std.fs's.
Diagnostics name a type by its linked name (`expected geo.polar.Vec2,
found geo.flat.Vec2`). A value shows the name as declared: `print`
writes `Vec2(r = 2.0, t = 0.5)` and `East`, whatever the module, so a
program's output does not depend on the other modules it imports.

The language server resolves each use to its own module's definition;
renaming a name that more than one module defines is refused (the
rename is by text, and would reach every module's definition).

## Files

Every file has a module docstring (the lint). `patfmt` formats files one
by one. A module-level `var` is a global of the program; an importer sees
it through its alias (`geo.origin`).
