# Lower IR

Status: done (2026-11-01). clif.rs and llvmir.rs are the two backends'
entry points (70 and 12 lines); the lowering is src/lir/lower.rs, the
translators src/lir/to_clif.rs and src/lir/to_llvm.rs.

## Why

The typed MIR is lowered twice: src/codegen/clif.rs (Cranelift: `pat
run`'s JIT and debug builds, 7,600 lines) and src/codegen/llvmir.rs (LLVM
IR text: release builds, 7,200 lines). The two are the same lowering
written against two instruction APIs — `lower_counted_for` is the same
fifty lines in both, `builder.ins().iadd(a, b)` on one side and
`emit("{} = add i64 {}, {}")` on the other. Every feature is written
twice (`trailing_zeros`, the fixed-width fields, the borrowed field
reads), and a fix made in one is a bug left in the other.

## The cut

One lowering, MIR → **LIR**, written once (src/lir/lower.rs), and two
translators, LIR → Cranelift IR and LIR → LLVM IR text, each a
mechanical walk with no knowledge of Pat.

The LIR is Cranelift's level, which both backends already think in:

- **Types:** `I8`, `I16`, `I32`, `I64`, `F32`, `F64`, and vectors
  `I8X16` .. `F64X2` (128 bits). A pointer is an `I64`.
- **Values:** SSA, each defined once by one instruction or a block
  parameter.
- **Variables:** `declare_var(ty)`, `def_var`, `use_var` — a mutable
  local the translators resolve (Cranelift's SSA construction; LLVM an
  `alloca`, which mem2reg promotes). The lowering never builds a phi.
- **Blocks:** created, switched to, ended by exactly one terminator
  (`jump`, `brif`, `return`, `trap`); a block may take parameters.
- **Stack slots:** sized and aligned, addressed by `stack_addr` (an
  enum's aggregate, a `var` argument's cell, a tuple in registers).
- **Instructions:** the integer, float, comparison, conversion, select,
  load/store (with an access width and a `readonly`/`aligned` flag),
  call (direct by symbol, indirect by address), and the intrinsics both
  sides have: `popcnt`, `ctz`, `clz`, `prefetch`, saturating vector
  arithmetic, `umax`/`umin` on lanes, lane shifts, `extractlane`,
  `insertlane`, `splat`, vector compare-all.
- **Overflow:** `sadd_overflow` .. `smul_overflow` return the result and
  a flag, as Cranelift's; LLVM's `llvm.sadd.with.overflow` behind them.
- **Module:** functions (exported or local), declared external
  functions with their signatures (the runtime's `pat_*`, C's), data
  objects (string literals, tables), and the address of a function or a
  data object as a value. A signature marks the parameters that are
  pointers at the C ABI (`Ext::Ptr`): the LLVM translator spells them
  `ptr`, which wasm32 needs (its pointers are 32 bits); natively a
  pointer is the `I64` it always was.
- **Vectors:** lane-wise arithmetic, saturating add and subtract, min
  and max, a lane shift, a splat, lane extraction (a constant or a
  run-time index), a reduction to a scalar, an all-lanes equality, and a
  lane-wise float comparison with a bit select. Cranelift lacks some of
  these (reductions, a dynamic lane): its translator spells them out.

Each translator chooses its own way for what the other lacks: a vector
operation Cranelift does not have becomes a short scalar loop or a
runtime call in to_clif.rs; an LLVM-only hint (`noalias`, a branch
weight) is a flag the Cranelift translator ignores.

## What stays per backend

- Module emission and linking: LLVM text through `cc` (the runtime's
  object, mimalloc, LTO), Cranelift's JIT module and object module.
- The ABI details each tool wants spelled: an `i8` argument `zeroext`
  in LLVM, `.uext()` in Cranelift (the LIR's signature carries the
  extension once).
- Nothing else: no `Repr`, no MIR, no runtime names in the translators.

## Migration

Each step leaves the four-mode sweep, ASan, wasm and the tests passing
on macOS and Linux, and keeps release speed (a genomics aligner's 1M reads within
3%, `bench/` within noise).

1. The LIR, its builder, both translators, and tests that build LIR by
   hand (a loop, a call to the runtime, a vector op, an overflow check)
   and compare what the two backends compute.
2. The Cranelift backend on the LIR: clif.rs's lowering moved to
   src/lir/lower.rs against the LIR builder (its API is Cranelift's, so
   the move is close to textual); clif.rs keeps only the module and
   the JIT.
3. The LLVM backend on the same lowering: llvmir.rs's lowering
   retired, the translator taking its place; what llvmir.rs does that
   clif.rs does not (native vector operations on `simd`, the aggregate
   layout of `simd` values) moves into the shared lowering first.
4. The wasm target (llvmir.rs today) follows the LLVM translator.

Done when clif.rs and llvmir.rs contain no lowering of MIR, and the
measures above hold.
