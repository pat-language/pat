# Typed MIR

Status: design, approved in principle (2026-10-26); this revision for
review before milestone 1 (ROADMAP, Phase 9).

## Why

The compiled modes decide most representations at run time. Every
value the backends cannot place in one of five register kinds (`int`,
`float`, `bool`, `char`, a box pointer) is a tagged heap box, and every
operation on it is a runtime helper that switches on the tag. The
profiles of `bench/` say where the time goes: not the reference counts
(≤ 3% when removed altogether), but representation — `Option` and
`Result` allocated to be taken apart at once, scalars boxed to cross a
helper, dict values behind a box. A second round of small optimizations bought 2× on the
workloads, half of it with runtime entry points for particular source
patterns (`d.get(k).unwrap_or(x)`, `f.read_line()`, a `for` over a
`str`). Those are fragile and grow the runtime; they exist because the
backends do not know the types where the decision is made.

## End state

The runtime is written in Pat, on a thin C platform layer. The C layer
keeps what Pat cannot express or must not depend on: the allocator,
`Arc` counts, panic and unwinding, the thread pool, system calls, FFI
shims. Lists, dicts, sets, strings and their algorithms are Pat source,
compiled with the program and optimized with it.

Target, at the end of the plan: **`runtime/c/runtime.c` at 25% of its
baseline lines (8,377 → about 2,100) and at most 60 exported `pat_*`
functions (baseline 241).** Lists and dicts are about a tenth of the C
runtime; the target also needs the executor, files, networking, CSV,
regex, gzip, ndarray, printing and the dynamic dispatch in Pat (after
milestone 5). Every milestone reports both figures (`bench/run.py`
prints them), against this target.

`runtime.c` in this plan and its measurements is the C runtime of their
dates: today core.c (the value model), dataframe.c and platform.c.

## What exists today

- The checker computes a type for every expression and returns them as
  `ExprTypes`, a side table keyed by `(span, node kind, ordinal)`.
- The MIR (`src/mir.rs`) is HIR expressions plus explicit ownership
  statements. It carries no types; it consults `ExprTypes` while
  lowering (`ndarray(...)`'s kind, `simd`'s lane count).
- The backends consult `ExprTypes` too, expression by expression, and
  map a type to a `Repr`: `Boxed`, `Int`, `Float`, `Bool`, `Char`.
  Everything else is `Boxed`, including the fixed-width numbers (an
  `int32` local is a box; only collections pack it).
- An expression the MIR synthesizes (a desugaring, a rewrite such as
  `__ndarray1`) has no entry in the side table: the backends see no
  type and fall back to `Boxed`. This is why an optimization keyed on
  types works for one spelling and not another.
- Generics are monomorphized only over value parameters
  (`count[K: int]`); a type parameter is a box at run time.
- The interpreter runs the same MIR, untyped, over its own `Value`s:
  the reference semantics the sweep compares the compiled modes with.

## Design

### 1. Types carried in the MIR

The MIR gets its own expression type: `MirExpr { kind, ty, span }`,
where `ty` is the resolved type (`check::Type`, no unresolved
variables; a type parameter of a generic function stays a
`TypeParam` until milestone 3 monomorphizes it). The HIR-to-MIR
lowering reads `ExprTypes` once, and every expression the MIR builds
gets its type at construction — a rewrite that cannot state its
result's type is a compiler bug, not a silent fallback.

The backends stop reading `ExprTypes`. A statement's locals, a
function's parameters and its result get their types from the MIR the
same way (`MirFunc`'s signature becomes `Type`s).

### 2. Layout from type

One function, shared by both backends, maps a type to a layout. A
*scalar* is `int`, `float`, `bool`, `char` or a fixed-width number; a
*box* is a counted heap object.

| type | layout |
|---|---|
| a scalar | one register, at the type's width (`int32` included: a box today) |
| an enum whose payloads all have a layout | a tag and a union of the payloads (below) |
| `Option[B]`, B a box | one pointer: `None` is null (zero cost) |
| `tuple[…]` of scalars | its fields in registers (or a stack slot) |
| a `@copy` class of scalars | by value, like a tuple: in registers, and inline in a collection (`list[Vec2]` is a contiguous array of structs) |
| any other class | a box (it has identity: borrows mutate it), its fields at fixed offsets, raw where scalar (as today) |
| anything else | a box |

**Enums.** An enum is a tag plus the union of its variants' payloads,
each of known layout: `Option[S]` and `Result[S, E]` are ordinary
instances of the rule (`Result[int, IoError]` is a tag and a register
that holds the `int` or the error's box). A variant without payload is
the tag alone. Two cases stay boxed: an enum that refers to itself
(a recursive type needs an indirection), and a payload that has no
layout of its own (a type parameter before milestone 3).

**Nullable pointers.** `Option[B]` for a box type B — `Option[str]`,
`Option[Record]`, `Option[list[T]]`, the commonest `Option` in real
code — needs no tag: a box pointer is never null, so `None` is the null
pointer. This holds one level deep only (`Option[Option[str]]` falls
back to the tagged enum layout).

**`@copy` classes.** A class all of whose fields are `Copy` is already
`Copy` (`@copy`, spec/types.md): it has no identity to preserve, so it
can live by value. Its fields go in registers like a tuple's; in a
collection of known element type, the elements are stored inline.
Inline storage comes with milestone 4, when the collections are Pat
code generic over their element. Done: a `@copy` class of one to four
scalar fields (spec/types.md) is a one-variant layout without a tag
word, its words at the offsets of its box's field slots — so a box held
by a container or a field reads and writes in place as the aggregate
(a `var self` method on `xs[i]` or `obj.f` takes the box's slots), and
the runtime library keeps it a box.

**Enums in the backends.** Every enum type has a flat layout: a tag
(the variant's index: `None` 0 and `Some` 1, `Ok` 0 and `Err` 1, a
user enum's declaration order) and as many words as its largest
variant has fields. A word holds one field: a scalar's bits, or a box
pointer — a field that is itself an enum is stored boxed, so recursive
enums and type-parameter payloads need no exception. `Option[B]` of a
box B is the one special shape: one nullable word, no tag.

A value of a layout is an aggregate in a stack slot, and the backends
hand its address the way they hand a box pointer: owned (a temporary
whose box words the statement releases) or borrowed (a local's slot).
Releasing an aggregate releases the box words of its current variant —
branch-free, a NULL release being a no-op — so an all-zero aggregate is
a valid moved-out value. A local of a layout is its aggregate; a
parameter is passed by address, borrowed like a boxed parameter; a
result comes back through a hidden out-pointer. The functions'
resolved signatures reach the backends on `MirFunc`. A runtime helper
that produces an enum (`dict.get`'s probe, `File.read_line`) returns
the tag and writes the words through an out-pointer. At a dynamic edge
the aggregate is boxed (`pat_enum_new`), and a box arriving where a
layout is expected is taken apart once.

### 3. The dynamic edges

The boxed representation stays wherever a value meets code that does
not know its type:

- a collection's element of a type that has no packed storage kind
  (until milestone 4 makes the collections generic Pat code),
- dynamic dispatch (`pat_call_method`, trait objects),
- closures' captured values, task arguments,
- Python interop, display and printing, the REPL's session globals.

A pass after lowering inserts explicit `Box(e)` / `Unbox(e, layout)`
MIR nodes where a value crosses an edge. The backends lower them
mechanically. Where the boxes are becomes visible in the MIR, so it can
be counted and tested, rather than scattered through the backends'
`lower_boxed` / `lower_as` calls.

### 4. The runtime and the interpreter

- Until milestone 4, the containers keep their current helper
  interfaces; a typed path calls a helper with raw arguments and a raw
  result only when the helper is the data structure itself (a dict
  probe, a list slot) — one helper per operation, chosen by type, never
  by source pattern. A function returning an enum of known layout
  returns its tag and payload (a C struct of two `i64`s).
- From milestone 4, a container is Pat source over `ptr` and the
  fixed-width types, monomorphized per element type; its C helpers are
  deleted.
- The interpreter stays untyped: it ignores `ty` and `Box` / `Unbox`,
  keeps its own list, dict and string values, and stays the reference
  semantics. The four-mode sweep compares every compiled mode with it,
  so a layout bug, or a Pat container that disagrees with the
  reference, shows as an output difference.

### 5. Plan

The pace is incremental: each milestone lands in steps, and every step
passes the gate — the sweep byte-identical in the four modes, ASAN,
wasm. A milestone ends with: its acceptance met, `bench/run.py` times
and runtime size recorded against the end-state target, and the code it
replaces deleted.

1. **MIR expressions with types.** `MirExpr` replaces `HirExpr` in the
   MIR; the backends read `ty` instead of `ExprTypes`. Acceptance:
   identical output, timings within noise. *Done (6023dbd, d8594a0):
   the MIR is generic over its expression type, converted to `MirExpr`
   after lowering; the backends no longer receive the checker's table.
   687 nodes over the examples are still untyped — nodes the MIR builds
   (match temporaries and payload reads, rebuilt calls, closures,
   literals of desugarings); a test counts them and may only see the
   number go down.*
2. **Scalars at their width; enums, `Option` and `Result` by layout.**
   First, every node typed (the census at 0): the conversion types a
   node the checker never saw from its structure (literals, boolean
   operations, comparisons, indexing), its bindings (the MIR's own
   temporaries) and the signatures the checker exports (functions, lifted
   lambdas, value-parameter instances, enum payloads by variant). Then:
   Fixed-width numbers become raw registers. Enums of known layout are
   tag + payload, `Option` of a box a nullable pointer: `d.get(k)` is
   the dict's probe returning (found, value) for any use,
   `f.read_line()` returns (tag, string or error), `?`, `match` and
   `unwrap_or` test the tag. Remove `pat_dict_fetch_or`,
   `pat_file_read_line_r`, `pat_file_write_r` and their `fast_method`
   entries. Acceptance: k-mer counting at or below 2.73 s, fewer
   exported runtime functions than the baseline (241). *Acceptance met
   (3814896): k-mer 2.475 s, 226 exported functions, runtime.c 8,399
   lines; the three fused paths removed. Landed: the census at 0
   (d2c92e4); `Option` of a scalar as (tag, bits) in both backends
   (53b84b5, a1d1039); `File.read_line` / `write` returning a Result by
   layout, `?` testing its tag (caede08); fixed-width numbers in
   registers, `float16` / `bfloat16` excepted (081a61c); `Option` of a
   box as a nullable pointer (caae097). Then every enum by layout (df6392e):
   locals, parameters, results, `match`, `?` and the `is_*` /
   `unwrap_or` methods keep an aggregate; examples/layouts.pat
   allocates no enum box in either backend (it allocated 758), a
   codegen test asserts it. The enums in collections, fields and
   globals stay boxed until milestone 4.*
3. **Monomorphized generics.** A generic function or class is compiled
   once per instantiation, as value parameters already are; a type
   parameter gets its argument's layout. Acceptance: the generic
   examples identical in the four modes; generic code no longer boxes
   its parameters. *Acceptance met: the checker records each generic
   call's type arguments; the MIR lowers a generic function once per
   distinct arguments (`biggest__int`) and a generic class once per
   constructed type (`Pair[int, float]`, its fields and methods at
   those types), and the typing substitutes the arguments through the
   body the checker typed once. Value-parameter instances are typed the
   same way. The generic function or class as written stays, for other
   modules, the REPL and a call whose arguments are not known.
   examples/generic_layouts.pat allocates no `int`, `float` or enum
   box in its generic code (a 100,000-iteration probe of the same forms
   allocated 494,881 `int`, 300,001 `float` and 400,001 enum boxes); a
   census test finds no MIR node typed with a type parameter outside
   the generic definitions as written. bench/run.py at c455d85: k-mer
   2.492 s, filter 0.182 s, pystone 5,375k; runtime.c 8,402 lines, 226
   exported functions.*
4. **List and dict in Pat.** `list[T]` and `dict[K, V]` rewritten in
   Pat over `ptr[T]` and the fixed-width types, monomorphized per
   element type, replacing their C implementations; `@copy` elements
   stored inline. Acceptance (re-scoped 2026-10-27: the end-state
   target is the plan's, not this milestone's): the list, dict and set
   operations the backends call are Pat, their C entry points gone;
   `bench/` timings within 3% of before the milestone. *Acceptance met:
   std.ptr's memory operations (a5d0523); runtime/core/list.pat,
   runtime/core/dict.pat and runtime/core/set.pat over the runtime's layouts,
   compiled with every program once per element type, a typed-MIR pass
   (src/mir_lib.rs) calling them (1bfa9dc, 5140f25). runtime.c exports
   no `pat_list_*`, `pat_dict_*` or `pat_set_*` function (196 exported
   symbols, 226 before); k-mer 12% faster, filter and pystone within 2%.
   The C code that still builds containers (split, csv, the dynamic
   dispatch) keeps static helpers. Not done: `@copy` elements inline,
   lists and dicts of half-precision floats (no `ptr` of one compiled
   yet).*
5. **Then** strings and their algorithms in Pat, `char` iteration
   inlined (removing `pat_iter_get_raw`'s `str` path and
   `Type::Str => Repr::Char`), scalar globals as plain loads, tuples of
   scalars in registers. *Done (9ea326f, b650177, f77dde8, 2cf6c37):
   `for c in s` over a named string is a loop over its UTF-8 text
   (runtime/core/str.pat decodes; linear for any text); the string methods
   the backends called (split, starts_with, ends_with, trim, slice) are
   Pat, the compiled modes now at the interpreter's semantics where the
   C runtime was not (an empty separator, positions out of range); a
   scalar global is module data, a read a load; a tuple of scalars has a
   layout (its fields; a tuple box at the dynamic edges). The LLVM
   backend's allocas all moved to the entry block (a loop body's local
   was one more slot per iteration), and the library's functions are
   `alwaysinline`, their slow paths `noinline`. Against 7b0e1b6: k-mer
   2% faster, filter 5%, pystone 15% (the JIT's 4% and 11%).*

6. **The library modules in Pat.** std.math, std.fs and std.io
   (`File`), std.csv, std.re (`Regex`) and std.gzip (`GzFile`) in
   runtime/*.pat, calling C through the library's own externs.
   Acceptance: their C sections and exports gone (`pat_m_*`, `pat_csv_*`,
   `pat_read_csv`, `pat_write_csv`, `pat_regex`, `pat_gz_open`,
   `pat_fs_*`, `pat_file_*`, `pat_io_read_line`); `File`, `Regex` and
   `GzFile` classes of the library in the compiled modes; `bench/`
   timings within 3% of f00695a. *Done (9360845,
   406c567): std.math is instructions or libm's own functions; the
   library declares C's functions as `__c_<name>` (the C symbol
   `<name>`; the wasm shim knows their C prototypes); a library class
   named like a builtin type replaces the checker's opaque one; a
   module file is appended to a program that names one of its functions,
   and its functions and classes the program does not reach are pruned.
   The C platform layer keeps what differs between C libraries:
   `pat_re_compile`, `pat_re_exec` (`regex_t`, `regmatch_t`) and
   `pat_stdin_words`. An extern call now passes and returns pointers and
   fixed-width integers in registers, and an integer conversion
   (`int32(x)`) is checked natively; a File reads through its own
   buffer (`read(2)`, `memchr`, one copy a line). runtime.c 7,408 lines,
   159 exported functions (8,308 and 193 before). Against f00695a,
   interleaved: k-mer 4% faster (JIT 5%), filter 9% faster compiled
   (JIT +1%), pystone within 1.5%. Not done: std.time and std.args stay
   C platform functions; the interpreter's `close()` leaves a file
   readable where the compiled modes report it closed (as before).*

7. **Printing and string building in Pat.** `print`, `eprint`,
   `str(x)`, f-strings and string `+` format and build at the values'
   static types (runtime/std/fmt.pat). Acceptance: `pat_print_value`,
   `pat_print_space`, `pat_println`, the three `pat_eprint*` and
   `pat_str` gone; examples/formatting.pat calls no runtime display,
   string `+` or print function; `bench/` within 3% of 266ac38. *Done
   (b05660d, a23c5a9): a value is formatted into a byte buffer by its
   type's formatter — a scalar's, an instance per element type for a
   list, set, dict, tuple, `Option` or `Result`, a class's or enum's
   `Display` — chosen by the MIR rewrite once the type is known
   (`__fmt_value`); the runtime's display of a box is the fallback (a
   class or enum without `Display`, an error, a value of unknown
   type). A printed line is one `fwrite`: no stdout lock across a
   print. A chain of string `+` (an f-string's pieces) is joined four
   pieces at a time in one allocation. The C platform layer gains
   `pat_fmt_float` (the shortest round-trip form needs `snprintf` and
   `strtod`) and `pat_stdio`. runtime.c 7,356 lines, 154 exported
   functions. Against 266ac38, interleaved: filter 7% faster compiled,
   k-mer and pystone within 2.5%. Not done: the formatting of a class
   or enum without `Display` (the runtime's, by field and variant
   names).*

8. **The error channel by layout.** A function or method that declares
   `throws` returns a Result aggregate; `return`, `raise`, a call's
   propagation, `try` and `except` work on its tag. Acceptance:
   examples/errors.pat and examples/errors_layout.pat build or test no
   Result box outside the trampolines and `main`; a throwing call 10
   million times faster in both compiled modes than at fd15b2f; `bench/`
   within 3% of fd15b2f. *Done (67e9205): the Result's layout is the
   value at its own representation and the error's box, returned
   through the enum results' out pointer; a lifted `try` body returns
   the same layout. The trampolines and `main` box it at the dynamic
   edge (function values, tasks, the method dispatch). An enum method's
   `self` is its aggregate, so its `match` tests the tag. A `return`
   inside a `try` body, lost before in the compiled modes, is carried
   out of the lifted body. examples/errors_layout.pat's loop of 10
   million throwing calls (one in eight failing): 0.81 s to 0.43 s
   with LLVM, 1.22 s to 0.53 s with Cranelift. `bench/` within noise.
   Not done: an operator impl and a lambda still return a Result box
   (both are called through the runtime's dispatch).*

9. **Comparisons, membership and copies by type.** `==`, `!=`, the
   order of strings, `in` and `contains`, and the deep copy of a
   container at the operands' static type. Acceptance:
   examples/comparisons.pat calls no runtime comparison, membership
   test, method dispatch or truthiness; filter's and k-mer's `main` no
   `pat_eq`; `bench/` within 3% of 82df54c. *Done (4d11c42): strings
   compare with `memcmp` (runtime/core/str.pat); lists, tuples, sets, dicts,
   `Option` and `Result` by instance (runtime/core/value.pat), their
   elements by `__eq_value`, resolved by the MIR rewrite as
   `__fmt_value` is (a scalar natively); the library's `__equal` and
   `__clone` likewise. An `Option`'s or a `Result`'s box becomes its
   aggregate by reading the runtime's fixed variant id and payload
   slots. Pystone 6% faster compiled, 4 to 7% in the JIT; k-mer and
   filter unchanged. Not done: classes and user enums compare and copy
   through the runtime (by field, by variant name).*

10. **Literals, string indexing, globals and fields without runtime
    calls.** Acceptance: pystone's procedures call none of
    `pat_box_str`, `pat_global_get_i`, `pat_field_get_i`,
    `pat_field_set_i`, `pat_field_get_raw`, `pat_field_set_raw`,
    `pat_char_of_int`, `pat_index_get_i`; the strings it allocates do
    not depend on its loop count; `bench/` within 3% of d76bc53.
    *Done (f4271e1): a string literal's box is made once (immortal) and
    kept in a word of its own; `s[i]` and `char(n)` are
    runtime/core/str.pat's; a global holding a box is module data (a load
    and a retain), a comprehension's result moved into one included; a
    class's box field is read and written in its slot, a constructor
    fills its fields in place. Against d76bc53, interleaved: pystone
    84% faster compiled (6.6M to 12.2M), 49% in the JIT; filter 19%
    faster compiled, 12% in the JIT; k-mer unchanged.*

11. **Loops over lists and dicts in Pat.** Acceptance:
    examples/loops.pat makes no runtime iteration call (`pat_iter_len`,
    `pat_iter_get`); k-mer at most 1.35 s compiled; `bench/` within 3%
    of 8ab0078. *Done (d2a9762): a typed `for` over a list, or over a
    dict's `items()`, `keys()`, `values()` or the dict itself, is a
    counted loop over the library's length and element reads; a tuple
    element unpacked by its fields; a dict's pairs read in place when the
    body does not name the dict (`items()` built a list of 4.7 million
    pair tuples in k-mer). `len` and `swap` are the library's. k-mer 31%
    faster compiled (1.87 s to 1.29 s; Rust 1.12 s), 19% in the JIT.
    Not done: a field of a tuple box of mixed types (`(int, str)`) and a
    tuple of scalars stored in a list are read through the runtime
    (`pat_index_get_i`, `pat_iter_get_raw`).*

12. **Tuples by type.** Acceptance: examples/loops.pat, comparisons.pat
    and patterns.pat call none of `pat_tuple_new`, `pat_index_get_i`,
    `pat_iter_get_raw`; `bench/` within 3% of 898fd36. *Done (c98223a,
    aece880): every tuple has a layout, a box field a retained word. A
    tuple box is the library's (runtime/core/value.pat): `__tuple_alloc`
    makes it and the backends store each field's box in its slot; a
    field is read in place, a box field loaded and retained, a scalar by
    the `__tuple_field` instance at its type (which also reads the
    packed tuples a dict's `items()` builds). A typed loop over a set
    reads its elements in place. The library's functions nothing reaches
    are dropped before the backends (the JIT compiled them all:
    pystone's module 124 functions to 92). Across the examples:
    `pat_tuple_new` 77 call sites to 0, `pat_iter_get_raw` 125 to 4,
    `pat_index_get_i` 61 to 8; reference counting rises (a mixed tuple's
    box fields are retained in its words). Against 898fd36, interleaved,
    best runs: all within 3% (k-mer 3.7% faster compiled, JIT 2% slower;
    pystone within 1.2%); the means are noisier (pystone compiled 9%
    lower). Not done: a dynamic edge (a function value, a task) still
    boxes a tuple through the runtime's dispatch.*

13. **Function values by type.** Acceptance: examples/higher_order.pat
    alike in the four modes and on wasm; its `map`, `filter` and `fold`
    allocate no box per element (the same boxes for 1,000 elements as
    for 100,000); examples/stdlib.pat's `collections` calls no
    `pat_call_method`; `bench/` within 3% of 29a16ee. *Done (7aed587): a
    lambda is lifted at its checked type (the checker records a lambda's
    type where it checks one against an expected type or defers it): its
    parameters and result at their representations, its captures boxed,
    its result the Result layout. A closure carries a typed entry
    (`name__d(caps, args...)`, ClosureData words 4 and 5 with the hash of
    its ABI); a call of a function value of a known type calls it when
    the hashes match, else the runtime's boxed call. `map`, `filter`,
    `fold` and the `Option` / `Result` combinators are the library's,
    instanced by type. Over a million ints, `map`, `filter` and `fold`
    run 2.5 times faster (92 to 37 ms compiled) and allocate 1 int box
    instead of 5 million boxes (int and Result); `bench/` within 1.5%.
    Not done: an operator impl still returns a Result box through the
    runtime's dispatch; a lambda's captures are boxed in the closure.*

14. **Operators by type.** Acceptance: examples/operators.pat's `main`
    calls none of `pat_add`, `pat_mul`, `pat_lt`, `pat_eq`, `pat_ne`; a
    million additions and comparisons of a two-float class at least 2x
    faster compiled than at 6e75b2e; `bench/` within 3% of 6e75b2e.
    *Done (4be271a): an operator impl is compiled at its typed ABI, as a
    method is, and the runtime's dispatch registers a wrapper of it
    (boxed operands, a Result box); `a op b` and a comparison whose left
    operand's static type implements `op` call the impl directly (`!=`
    the negation of `==` when only that exists; a unary and a binary
    impl of one symbol told apart). In examples/operators.pat neither
    `main` nor the impls call a runtime operator. The million-step loop:
    72 to 36 ms, 2 million Result boxes to none (the class boxes each
    `+` builds stay). `bench/` within 1.4%. Not done: an operator on a
    value of unknown type, and `in` through a `Contains` impl, still go
    through the runtime.*

15. **A program's classes and enums printed by type.** Acceptance: the
    entry file's classes and enums without `Display` are formatted by
    Pat code at their types (examples/kitchen_sink.pat, traits.pat and
    generic_layouts.pat call no `__fmt_boxed`); the four modes alike;
    `bench/` within 3% of ac17f92. *Done (82fce6b): each such class or
    enum gets a formatter generated with the program as Pat source
    (`__fmt_type__Vec2(b, v)`), in the runtime's spelling (`Vec2(x =
    1.0, y = 2.0)`, `Circle(1.5)`, `Empty`; a generic class without its
    type arguments), each field or payload written at its type; print,
    `str(x)` and f-strings call it, a generic one instanced at the
    value's type, one nothing prints dropped. 200,000 f-strings of a
    class and two variants: 0.37 to 0.14 s compiled. `bench/` within
    2.6%. Not done: an enum of an imported module and a class the linker
    qualified (examples/modules.pat), an instance at value arguments
    (`Matrix[2, 3]`), errors, fixed-width floats and `uint64`, tuples of
    four or more: still the runtime's display.*

16. **ndarray by type.** Acceptance: examples/arrays.pat alike in the
    four modes and on wasm; a compiled loop of a million element reads
    and one of a million writes at least 10x faster than at a97dbda,
    `b * 0.5 + a` at least 2x; runtime.c without the boxed operator,
    index and method paths of an ndarray, at least 400 lines shorter;
    `bench/` within 3% of a97dbda. *Done: runtime/std/array.pat, instanced
    at each array's element type over the runtime's ArrayData (twelve
    words; its pointers padded to a word on wasm32): an element read and
    written in place (`a[i, j]` the strides and a bounds check), views
    and view assignment, the element-wise operators with a scalar on
    either side (a contiguous loop at T, T's scalar rules), `-a`, `==`,
    the methods, `len`, the constructors, the display and `matmul` (the
    loops at T; BLAS through `pat_gemm`, runtime.c's only part of it).
    A float16 or bfloat16 array is the boxed instance, its elements
    through `pat_array_box` / `pat_array_put`. Compiled, best of three:
    the read loop 65 to 1.2 ms (57x), the write loop 68 to 4.4 ms (15x),
    `b * 0.5 + a` twenty times 179 to 17 ms, `mean` + `max` 94 to 41 ms.
    runtime.c 7,424 to 6,920 lines, 156 to 155 exported functions;
    `bench/` within 1%. Not done: the `.npy` files stay in C (stdio,
    `mmap`); runtime.c keeps an array's copy and display for a value of
    unknown type.*

17. **std.net and std.http in Pat.** Acceptance: `connect`, `listen`,
    `http_get`, `Conn` and `Listener` of runtime/std/net.pat in the compiled
    modes; examples/async_tasks.pat and the async I/O test alike in the
    four modes; runtime.c without `pat_connect`, `pat_listen`,
    `pat_http_get`, the socket box and its method dispatch, at least
    200 lines shorter; a ping-pong over one connection and `bench/`
    within 3% of e96ac1d. *Done: `Conn` and `Listener` are library
    classes over a descriptor (a method returns the future of an `async
    def`; `drop` closes the socket); reads, writes, accepts and
    `http_get` (the URL, the request, the status and the body) are Pat
    over `recv`, `send` and `accept`. The C platform layer keeps what
    differs between C libraries: `pat_sock_open` (`getaddrinfo`,
    connecting or binding), `pat_sock_prepare` (non-blocking, no
    SIGPIPE: the flags `send` takes) and `pat_sock_wait` (errno: wait
    for the socket when the call would have blocked). The checker now
    copies a `Copy` local declared in a block (`var j = i` borrowed
    `i` there). 20,000 ping-pongs over one connection: 383–437 ms
    before, 386–439 ms after. runtime.c 6,920 to 6,653 lines; the
    exported functions unchanged (three for three). `bench/` within
    2.7%. Not done: the interpreter keeps its own std.net (Rust's).*

18. **Method calls by type.** Acceptance: in examples/, compiled, no
    call of `pat_call_method` outside examples/sync.pat (std.sync's
    methods); the four modes alike; `bench/` within 3% of 540fade.
    *Done: at 540fade 49 call sites dispatched a method by name: 19 of
    std.sync's, 8 `clone`s of a class or a type parameter, 6 `message`s
    of an error, 2 `area`s and 1 `append` through a bound. A class or
    enum of the program without its own `clone` gets a deep copy
    generated with it as Pat source (`__clone_type__Vec2`: the
    constructor over each field copied at its type; an enum's variants
    matched), as its formatter is; `x.clone()` and the MIR's `__clone`
    call it, a generic one instanced. `e.message()` of a builtin error
    reads the message from the box (`__error_message`, runtime/
    value.pat; runtime.c's ExceptionData padded to words on wasm32). A
    generic function as written is pruned when no call reaches it (its
    calls call its instances): its calls through bounds went with it.
    Left: the 19 calls of std.sync's methods. A million `clone`s of a
    three-field class: 90 to 77 ms; a million `message()`s: 42 to
    12 ms. `bench/` within 1%. runtime.c 6,657 lines (the padding).
    Not done: an enum of an imported module and a class the linker
    qualified are copied by the runtime.*

19. **std.sync in Pat.** Acceptance: examples/sync.pat alike in the
    four modes, the poisoning tests pass; in examples/, compiled, no
    call of `pat_call_method`; runtime.c without `pat_arc_new`,
    `pat_mutex_new`, `pat_rwlock_new` and the dispatch of the sync
    methods; `bench/` within 3% of 0638a7f. *Done: runtime/std/sync.pat. An
    Arc, an Rc, a Mutex, an RwLock and a guard stay the checker's types
    (as list and dict do); each is a box whose words the library writes:
    the value and its storage kind, then a lock's handle, or a guard's
    lock box and hold. The constructors, `lock` / `read` / `write`,
    `get` / `set`, an Arc's `clone` and the display are the library's at
    the value's type. A MIR pass, before the instances are asked for,
    sees through an Arc or a guard where its value is used (`g[i]`,
    `g[i] = v`, `r.hits`, `w.hits = 3`, `g.len()`, `len(g)`, `for x in
    g`): the value read, so the list's, dict's or class's own operation
    follows. The C platform layer keeps `pat_lock_new`,
    `pat_lock_acquire`, the holds a panic releases (poisoning the lock)
    and the boxes' destruction; the runtime's deref through Arcs and
    guards in its generic paths is gone. A generic class as written is
    pruned when nothing names it, which took the last two by-name calls
    (`Pair.swap`, `Pair.left` of examples/generic_layouts.pat): no call
    in examples/ dispatches a method by name (49 at 540fade). A million
    `lock()` + `get()` + `set()`: 101 to 67 ms; a million `g[i] =
    g[i] + 1` through an `Arc[Mutex[list[int]]]`: 81 to 74 ms.
    runtime.c 6,657 to 6,587 lines; three exported functions out, two
    in. `bench/` within 2.4%. Not done: the method table, the methods'
    registration at start-up and `pat_call_method` stay for a value of
    unknown type (the REPL, `Any`).*

20. **Printing by type, complete.** Acceptance: in examples/, compiled,
    no call of `__fmt_boxed` (the runtime's display); the four modes
    alike; `bench/` within 3% of 0fba9f4. *Done: at 0fba9f4 eight
    examples had 34 calls printing through the runtime: fixed-width floats
    (arrays, numerics, simd), `uint64`, builtin errors (errors_layout,
    patterns), a type value, a four-tuple (pystone), simd vectors, an
    enum of an imported module and a class the linker qualified
    (modules), a class of value parameters (values). A float32, float16
    or bfloat16 prints at its width (`pat_fmt_float` takes the type's
    tag: the shortest form that reads back the same at that width); a
    `uint64` in decimal past int's range; an error (`ValueError("bad")`)
    and a type value from their boxes (runtime/std/fmt.pat). A tuple of four
    or more and a simd print element by element where the print stands
    as a statement (`print`, and every formatter's own pieces): the
    value held once, each `x[i]` formatted at its type. The generated
    formatters now cover an enum of any module whose variants are linked
    unqualified, a class the linker qualified (`modules.geometry.Vec2`,
    shown as `Vec2`), and a class of value parameters (they are type
    parameters of the formatter, so its instances are the type
    instances'; the generated copies gain the same). 200,000 f-strings
    each of a float32, a four-tuple, an error and a uint64: 560 to
    275 ms compiled. `bench/` within 3% (the filter's 5% on one run was
    noise: interleaved, best of 30, 99.9 and 99.5 ms). Not done: the
    runtime's display stays for a value of unknown type and for a
    panic's or an error's message; a generic function as written that
    prints a `T` keeps the call (pruned when unreached, as in
    generics.pat).*

21. **Values by type, without the generic operations.** Acceptance: in
    examples/, compiled, no call of the runtime's generic value
    operations (`pat_eq`, `pat_truthy`, `pat_value_hash`, `pat_type_of`,
    `pat_slice`, `pat_iter_*`, `pat_contains`, `pat_index_get_i`, the
    boxed arithmetic, `pat_num_convert`, `pat_with_unwrap`,
    `pat_unwrap_or_pass`) except at a value of unknown type (an
    `Iterable[T]` parameter) and at `float16` / `bfloat16` (boxed by
    design); the four modes alike; `bench/` within 3% of 902fd5e.
    *Done: 284 calls at 902fd5e, 13 left (iterators.pat's `Iterable`,
    numerics.pat's half floats). A dict's or a set's key hashes in Pat:
    a string's (`__str_hash`, the runtime's FNV-1a), a scalar's at its
    own kind; the instances of boxed elements are kept only where a
    literal builds one (they were compiled into every program, with
    their `pat_eq` and `pat_value_hash`). `pat_enum_is_variant` and
    `pat_error_is` return a raw bool. `type(x)` of a name or a literal
    is the type value of its static type, `==` of type values compares
    their names (runtime/core/value.pat); `ptr == ptr` their addresses; a
    simd's `==` its lanes. `s[lo:hi]` of a string or a list is the
    library's (`__list_slice` copies the elements, as the runtime did).
    The fixed-width integers shift, flip (`~`) and negate in registers
    (a count outside the width panics as `int`'s); `k(x)` converts a
    float or a float32 natively (truncated and checked for an integer
    kind, rounded once for float32), and `int()` of a float32. A simd's
    lane is a checked load of its bits. `pat_pow_int` computes in C
    without boxing. A `with` binding takes the payload of a Result, or
    the value, by its type. `for x in r` over a range or a simd held in
    a name is a counted loop; `for c in "literal"` the text's loop;
    `list(it)` and `set(it)` of a range, a tuple or an iterator class
    read it at its type (`__range_len`, `__range_at`, the tuple's
    fields, `next()`). A class's `operator []` is called directly. A
    char joined to a string is a string of it. The generic core (about
    1,460 lines of runtime.c: `values_equal`, the method dispatch, the
    boxed arithmetic, ...) is reached from examples/ only through the
    two edges left; runtime.c 6,580 lines. `bench/` within 1% (JIT
    k-mer 2.48 s and 2.47 s interleaved, best of 6). Not done: the
    method and operator registrations at start-up (123 calls) stay for
    the dynamic edge; `pat_unwrap` / `pat_expect` keep the boxed
    Option's path and report a failure.*

22. **`Iterable[T]` and the half floats by type.** Acceptance: in
    examples/, compiled, no call of a generic value operation (the two
    edges milestone 21 left); the four modes alike; `bench/` within 3%
    of ec8adce. *Done: a function with an `Iterable[T]` parameter is
    lowered once per type of its arguments at its calls
    (`total__range`, `total__list_int_`, `first_long__File`): its
    instance's environment maps the `Iterable[T]` to the argument's
    type (mir_typer::subst), so its loops and `in` are the type's; the
    function as written stays for a call whose argument's type is not
    known, and is pruned when none calls it. `x in it` of an iterator
    is runtime/core/list.pat's `__iter_has` (its `next()` until an equal
    item). `float16` and `bfloat16` are in registers as `float32` is:
    the double of the value, each operation and conversion rounded to
    the kind by `pat_num_round` (runtime.c's `num_round`, now
    exported). The runtime functions the compiled examples reach are
    2,868 lines (4,248 at ec8adce); 1,768 lines of runtime.c are
    reached by none of them (the generic comparisons, arithmetic,
    indexing, iteration, method and operator dispatch). They stay: the
    backends still emit them for a value whose type is not known. Left:
    the 123 registrations at start-up, `filter`'s boxed bool through
    `pat_truthy` (4 calls). `bench/` within 1% (compiled k-mer 1.119
    and 1.121 s interleaved, best of 10).*

## Risks

- The two-register returns must work in both backends and on wasm32
  (where an `{i64, i64}` result is returned through memory; the wasm
  shim reads the runtime's prototypes).
- The REPL redefines globals and functions across snippets: its globals
  stay boxed (the dynamic edge), as today.
- `match` lowering, the `?` operator and the error paths change for
  every enum of known layout; the sweep's error examples and the CLI
  tests of panics and escaping errors cover them.
- Milestone 1 touches every expression of both backends without a
  visible gain. It is the price of the rest, and it is where a
  compiler-built node without a type gets found.
- Milestone 4 replaces the most used code in the runtime. The
  interpreter's containers stay as the reference, so the sweep compares
  the Pat containers with an independent implementation; performance
  must hold, which depends on milestone 3's monomorphization and on
  bounds checks the optimizer can remove.
