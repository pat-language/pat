mimalloc 2.1.7 (https://github.com/microsoft/mimalloc, tag v2.1.7), MIT license:
its `include/`, `src/` and `LICENSE`, unchanged. Linked into native
executables on Linux in place of the C library's malloc (src/codegen/mod.rs,
mimalloc_object).
