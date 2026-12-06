---
name: pat
description: Write, build, test and fix programs in the pat language (.pat files, pat.toml projects, patc/pat/patfmt commands). Use whenever the task involves pat code.
---

# Writing pat

pat reads like Python and checks like Rust. Read `guide.md` (next to this
file) before writing pat: it lists what a Python or Rust programmer needs
and would get wrong. `examples/*.pat` are idiomatic programs, each with an
input (`.in`) and its output (`.out`). Checked against pat v0.7.4.

## Workflow

1. Read `guide.md`, then the example closest to the task.
2. Write the program in one `.pat` file (or, for a project, `pat new
   name` and edit `src/main.pat`).
3. Build: `patc prog.pat -o prog --release` (`patc prog.pat --check`
   only type-checks). Read every error: the checker names the line and,
   often, the fix. Fix and rebuild until it builds without warnings.
   `pat run prog.pat < input` builds and runs in one step.
4. Run it on every example the task gives, and compare byte for byte:
   `./prog < ex1.in > out1.txt; diff out1.txt ex1.out; echo "exit $?"`.
   Check the exit code too.
5. Write a few inputs of your own for the edge cases the statement names
   (empty input, errors, limits) and check the outputs by reasoning, or
   write `def test_...()` functions with `assert` and run `pat test`.
6. Format with `patfmt -w prog.pat`. In a project (`pat.toml`),
   `pat build`, `pat test`, `pat check` and `pat fmt` work on the whole
   package.

## The rules that cost the most rounds

- Every function, class, method and module needs a docstring.
- `'x'` is a `char`; strings use double quotes: `" ".join(xs)`.
- Integer `/` truncates and stays an `int`; `//` and `%` are Python's
  (floored). A float quotient is `float(a) / b`.
- A plain binding is immutable: `var x = ...` to rebind or mutate; a
  name is bound once per function.
- `d.get(k)`, `s.parse_int()`, `xs.pop()` return `Option`.
- Storing a list, dict, tuple or object moves it: `move x` or `x.clone()`.
- A float accumulator starts at `0.0`.
- Exit with a status: `exit(code)`.
