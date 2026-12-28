# pat language specification

Status: Phase 0 draft. Everything here is normative unless marked *open*.

Reading order:

1. [grammar.md](grammar.md) — lexical structure and syntax (EBNF)
2. [types.md](types.md) — type system, inference, generics, traits, operator traits
3. [ownership.md](ownership.md) — ownership, borrowing, moves, drop semantics
4. [stdlib.md](stdlib.md) — core standard library API surface
5. [modules.md](modules.md) — modules, imports, the program loader
6. [style.md](style.md) — names, the formatter's layout, docstrings
7. [effects.md](effects.md) — `@no_alloc` and `@no_panic`: what they refuse, what the compiler proves
8. [tooling.md](tooling.md) — `pat`, `patc`, `patfmt`, `pat-lsp`, the environment
